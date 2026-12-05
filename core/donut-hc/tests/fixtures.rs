//! Replays herdr-mobile's recorded (sanitized) hc sessions through the codec and table.

use donut_hc::{parse_line, Applied, HcTerminal, Message, Table};

fn lines(name: &str) -> Vec<String> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect()
}

#[test]
fn every_recorded_line_parses() {
    for f in ["hc-events.jsonl", "connect-events.jsonl", "connect-requests.jsonl", "missed.jsonl"] {
        for l in lines(f) {
            // Client→hc requests have method+id and are not hc messages; skip them.
            if l.contains("\"method\"") && l.contains("\"id\"") && !l.contains("\"result\"") {
                continue;
            }
            parse_line(&l).unwrap_or_else(|e| panic!("{f}: {e}"));
        }
    }
}

#[test]
fn event_stream_keeps_table_current() {
    let ls = lines("hc-events.jsonl");
    let mut table = Table::default();
    for l in &ls {
        let applied = table.apply(&parse_line(l).unwrap());
        assert_ne!(applied, Applied::NeedsSnapshot, "recorded stream has no gaps: {l}");
    }
    assert!(table.seq > 3493);
    let agents = table.agents();
    assert!(!agents.is_empty());
    assert!(agents.iter().all(|a| a.is_agent()));
    // t2's last recorded status is the one the table holds.
    let last_t2 = ls.iter().rev().find(|l| l.contains("\"terminal\":\"t2\"") && l.contains("\"status\"")).unwrap();
    let want = if last_t2.contains("\"state\":\"working\"") { "working" } else { "done" };
    assert_eq!(table.terminals["t2"].status.as_ref().unwrap().state, want);
}

#[test]
fn missed_resnapshots_and_gaps_are_detected() {
    let ls = lines("missed.jsonl");
    let mut table = Table::default();
    let mut saw_missed = false;
    for l in &ls {
        let Ok(m) = parse_line(l) else { continue };
        match &m {
            Message::Response { result, .. } if result.get("terminals").is_some() => {
                let seq = result["seq"].as_u64().unwrap();
                table.snapshot(seq, result["terminals"].as_array().unwrap());
            }
            Message::Missed { .. } => {
                saw_missed = true;
                assert_eq!(table.apply(&m), Applied::Changed);
            }
            _ => {
                table.apply(&m);
            }
        }
    }
    assert!(saw_missed);
    assert_eq!(table.seq, 111);
    // An out-of-order jump must ask for a snapshot rather than guess.
    let gap = parse_line(r#"{"jsonrpc":"2.0","method":"event","params":{"data":{"turn":1},"seq":999,"terminal":"t2","type":"turn"}}"#).unwrap();
    assert_eq!(table.apply(&gap), Applied::NeedsSnapshot);
}

#[test]
fn list_fixture_models_agents_and_blocked() {
    let v: serde_json::Value = serde_json::from_str(&lines("list.json").join("")).unwrap();
    let ts: Vec<HcTerminal> = v["result"]["terminals"].as_array().unwrap().iter().filter_map(HcTerminal::from_value).collect();
    let by = |a: &str| ts.iter().find(|t| t.address == a).unwrap();
    assert!(by("t1").is_agent() && !by("t1").is_blocked());
    assert!(!by("t3").is_agent(), "plain zsh is not an agent");
    let rory = by("lab-box/t9");
    assert!(rory.is_blocked());
    assert_eq!(rory.status.as_ref().unwrap().kind.as_deref(), Some("permission"));
    assert_eq!(by("t5").state, "finished");
    let mut table = Table::default();
    table.snapshot(1, v["result"]["terminals"].as_array().unwrap());
    assert_eq!(table.agents()[0].address, "lab-box/t9", "blocked agents sort first");
}
