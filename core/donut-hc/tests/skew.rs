//! hc version skew, restarts and scale (#22), sans IO: what the table makes of a newer hc's
//! unknown fields and event types, a core that restarts and numbers events from 1 again,
//! terminals that are removed or finish, and a 1,000-terminal table under event churn.

use std::time::Duration;

use donut_hc::{parse_line, Applied, HcTerminal, Message, Table};
use serde_json::{json, Value};

/// CPU time this thread has used: the work done, not time spent waiting for a busy machine's
/// cores, so the budgets below hold on a loaded CI box.
fn cpu() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime only writes the timespec it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

fn event(seq: u64, terminal: &str, kind: &str, data: Value) -> Message {
    parse_line(&json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": seq, "terminal": terminal, "type": kind, "data": data}}).to_string())
        .unwrap()
}

fn agent(address: &str, name: &str, state: &str) -> Value {
    json!({"address": address, "name": name, "state": "live", "status": {"state": state, "app": "claude"}, "turn": 1,
           "foreground": {"argv": ["claude"]}})
}

#[test]
fn unknown_event_types_take_their_seq_and_change_nothing() {
    let mut t = Table::default();
    t.snapshot(10, &[agent("t1", "a", "working")]);
    // A newer hc's event, for a terminal we know and for one we don't (or none at all).
    assert_eq!(t.apply(&event(11, "t1", "progress", json!({"percent": 10}))), Applied::Unchanged);
    assert_eq!(t.apply(&event(12, "t99", "attention", json!({}))), Applied::Unchanged);
    assert_eq!(t.apply(&event(13, "", "machine.joined", json!({"name": "x"}))), Applied::Unchanged);
    assert_eq!(t.seq, 13, "the unknown events' seqs were taken, so no gap is seen later");
    // The next known event is in order and lands.
    assert_eq!(t.apply(&event(14, "t1", "status", json!({"status": {"state": "blocked", "app": "claude", "kind": "question"}}))), Applied::Changed);
    assert!(t.terminals["t1"].is_blocked());
    // A real gap is still a gap.
    assert_eq!(t.apply(&event(16, "t1", "turn", json!({"turn": 2}))), Applied::NeedsSnapshot);
}

#[test]
fn unknown_fields_and_words_parse_without_losing_the_terminal() {
    let weird = json!({
        "address": "t1", "name": "navigator", "state": "live", "gpu": "A100", "children": [{"address": "t1.1"}],
        "status": {"state": "dreaming", "app": "claude", "confidence": 0.9, "phase": {"step": 3}, "kind": "consent"},
        "turn": "seven", "status_ms": "yesterday", "labels": {"ok": "yes", "n": 5, "deep": {"x": 1}},
        "foreground": {"pid": 1, "argv": ["/opt/claude/bin/claude", "--resume"], "sandbox": true}
    });
    let t = HcTerminal::from_value(&weird).expect("a terminal with unknown fields still parses");
    assert_eq!(t.status.as_ref().map(|s| s.state.as_str()), Some("dreaming"));
    assert_eq!((t.turn, t.status_ms), (0, None), "mis-typed known fields fall back, not fail");
    assert_eq!(t.labels.len(), 1, "only string labels are kept");
    assert!(t.is_agent() && !t.is_blocked());
    // An unknown terminal state is not live: kept in the table, left off the agent list.
    let mut table = Table::default();
    let sleeper = json!({"address": "t5", "state": "hibernating", "status": {"state": "idle", "app": "claude"}});
    table.snapshot(1, &[weird.clone(), sleeper, json!({"name": "no address"}), json!("not an object"), json!(42)]);
    assert_eq!(table.terminals.len(), 2, "malformed entries are skipped, the rest kept");
    assert_eq!(table.agents().iter().map(|a| a.address.as_str()).collect::<Vec<_>>(), ["t1"]);
    // Extra keys in event data are ignored.
    let ev = event(2, "t1", "status", json!({"status": {"state": "working", "app": "claude", "mood": "awake"}, "why": "woke up"}));
    assert_eq!(table.apply(&ev), Applied::Changed);
    assert_eq!(table.terminals["t1"].status.as_ref().unwrap().state, "working");
}

#[test]
fn unknown_notifications_are_not_messages() {
    for line in [
        r#"{"jsonrpc":"2.0","method":"omens","params":{"seq":999999,"terminals":"not a list"}}"#,
        r#"{"jsonrpc":"2.0","method":"heartbeat"}"#,
        r#"[1,2,3]"#,
    ] {
        match parse_line(line) {
            Err(_) => {}
            Ok(m) => {
                // Whatever it is, it must not move the table.
                let mut t = Table::default();
                t.snapshot(5, &[agent("t1", "a", "working")]);
                assert_ne!(t.apply(&m), Applied::Changed, "{line}");
                assert_eq!(t.seq, 5, "{line}");
            }
        }
    }
    // An event without a seq is never applied (it can't be ordered).
    let mut t = Table::default();
    t.snapshot(5, &[agent("t1", "a", "working")]);
    let no_seq = parse_line(r#"{"jsonrpc":"2.0","method":"event","params":{"type":"status","terminal":"t1","data":{"status":{"state":"blocked"}}}}"#).unwrap();
    assert_eq!(t.apply(&no_seq), Applied::Unchanged);
    assert!(!t.terminals["t1"].is_blocked());
}

#[test]
fn a_restarted_core_numbers_from_one_and_its_snapshot_wins() {
    let mut t = Table::default();
    t.snapshot(500, &[agent("t1", "builder", "working"), json!({"address": "t3", "state": "live"})]);
    assert_eq!(t.apply(&event(501, "t3", "lost", json!({"reason": "stopped_by_restart"}))), Applied::Changed);
    assert_eq!(t.terminals["t3"].state, "lost");
    // The old subscription is over; the new core's events start at 1. Until the client has the
    // new core's snapshot they are stale-looking (seq <= 501), never applied over the old table.
    assert_eq!(t.apply(&event(1, "t1", "status", json!({"status": {"state": "blocked", "app": "claude"}}))), Applied::Unchanged);
    // Resubscribed: the new snapshot (seq 0) replaces the table and its seq.
    t.snapshot(0, &[agent("t1", "builder", "working"), json!({"address": "t3", "state": "lost"})]);
    assert_eq!(t.apply(&event(1, "t3", "restarted", json!({"pid": 2001}))), Applied::Changed);
    assert_eq!(t.terminals["t3"].state, "live");
    assert_eq!(t.apply(&event(2, "t1", "status", json!({"status": {"state": "blocked", "app": "claude", "kind": "question"}}))), Applied::Changed);
    assert_eq!(t.agents()[0].address, "t1");
    assert!(t.agents()[0].is_blocked());
}

#[test]
fn removed_and_finished_terminals_leave_the_agent_list() {
    let mut t = Table::default();
    t.snapshot(70, &[agent("t1", "doomed", "working"), agent("t2", "survivor", "blocked"), agent("t6", "wrapped-up", "working")]);
    assert_eq!(t.apply(&event(71, "t1", "removed", json!({}))), Applied::Changed);
    assert!(!t.terminals.contains_key("t1"));
    // Events for it after removal: hc never sends them, but if one comes it asks for a snapshot
    // instead of resurrecting it.
    assert_eq!(t.apply(&event(72, "t1", "status", json!({"status": {"state": "working"}}))), Applied::NeedsSnapshot);
    t.snapshot(72, &[agent("t2", "survivor", "blocked"), agent("t6", "wrapped-up", "working")]);
    assert_eq!(t.apply(&event(73, "t6", "finished", json!({"exit_code": 0}))), Applied::Changed);
    assert_eq!(t.terminals["t6"].state, "finished");
    assert_eq!(t.terminals["t6"].status, None);
    assert_eq!(t.agents().iter().map(|a| a.address.as_str()).collect::<Vec<_>>(), ["t2"]);
    // Removing a terminal that's already gone is harmless.
    assert_eq!(t.apply(&event(74, "t1", "removed", json!({}))), Applied::Changed);
    assert_eq!(t.terminals.len(), 2);
}

/// A 1,000-terminal / 200-agent table: one snapshot line, then 10,000 status events. The table
/// is the dashboard's hot path (every event redraws the agent list), so it has a time budget.
#[test]
fn scale_snapshot_and_churn_stay_within_budget() {
    let terminals: Vec<Value> = (1..=1000u64)
        .map(|i| {
            if i <= 200 {
                let state = if i <= 20 { "blocked" } else { "working" };
                json!({"address": format!("t{i}"), "name": format!("agent-{i:04}"), "state": "live", "cwd": format!("/home/fake/p{}", i % 25),
                       "status": {"state": state, "app": "claude", "kind": "question"}, "status_ms": 1_763_800_000_000u64 + i,
                       "labels": {"fleet.index": i.to_string()}, "foreground": {"argv": ["claude"]}})
            } else {
                json!({"address": format!("t{i}"), "state": "live", "cwd": "/home/fake", "argv": ["zsh"]})
            }
        })
        .collect();
    let line = json!({"jsonrpc": "2.0", "id": 2, "result": {"seq": 1000, "channel": null, "terminals": terminals}}).to_string();
    assert!(line.len() < 4 << 20, "the snapshot fits the hub's line cap: {} bytes", line.len());
    let started = cpu();
    let Message::Response { result, .. } = parse_line(&line).unwrap() else { panic!("not a response") };
    let mut t = Table::default();
    t.snapshot(result["seq"].as_u64().unwrap(), result["terminals"].as_array().unwrap());
    assert_eq!((t.terminals.len(), t.agents().len()), (1000, 200));
    assert_eq!(t.agents().iter().filter(|a| a.is_blocked()).count(), 20);
    let snapshot_time = cpu() - started;

    let lines: Vec<String> = (0..10_000u64)
        .map(|k| {
            let state = ["working", "idle", "blocked"][(k % 3) as usize];
            json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": 1001 + k, "terminal": format!("t{}", 1 + (k * 7) % 200),
                   "type": "status", "data": {"status": {"state": state, "app": "claude"}}}})
            .to_string()
        })
        .collect();
    let started = cpu();
    let mut times = Vec::with_capacity(lines.len());
    for l in &lines {
        let one = cpu();
        assert_eq!(t.apply(&parse_line(l).unwrap()), Applied::Changed);
        // What the dashboard does on every change: the sorted agent list.
        assert_eq!(t.agents().len(), 200);
        times.push(cpu() - one);
    }
    let churn_time = cpu() - started;
    assert_eq!(t.seq, 11_000);
    // Debug build CPU budgets: a frame is 16 ms.
    assert!(snapshot_time < Duration::from_millis(500), "snapshot took {snapshot_time:?}");
    assert!(churn_time < Duration::from_secs(10), "10k events took {churn_time:?}");
    // The 99th percentile, so one page fault or allocator hiccup is not a failure.
    times.sort();
    let p99 = times[times.len() * 99 / 100];
    assert!(p99 < Duration::from_millis(16), "one event + agent list took {p99:?} (p99), over a frame");
}
