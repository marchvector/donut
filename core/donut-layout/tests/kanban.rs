//! The Kanban board (#3) against recorded hc fixtures: four lanes, blocked first, and cards that
//! move between lanes as hc events arrive.

use donut_hc::{Applied, Message, Table};
use donut_layout::*;
use serde_json::{json, Value};

const HC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures");

fn kanban() -> &'static LayoutSpec {
    builtins().iter().find(|s| s.id == "kanban").unwrap()
}

fn titles(v: &View) -> Vec<&str> {
    v.groups.iter().map(|g| g.title.as_str()).collect()
}

/// The lane title an address sits in.
fn lane(v: &View, address: &str) -> Option<String> {
    v.groups.iter().find(|g| g.items.iter().any(|i| i.address == address)).map(|g| g.title.clone())
}

fn board(table: &Table) -> View {
    evaluate_table(kanban(), table, &Context::default())
}

#[test]
fn four_lanes_blocked_first_and_marked() {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(format!("{HC}/list.json")).unwrap()).unwrap();
    let mut table = Table::default();
    table.snapshot(1, v["result"]["terminals"].as_array().unwrap());
    let view = board(&table);
    assert_eq!(titles(&view), ["Blocked", "Working", "Idle / Done", "Error"]);
    assert_eq!((view.style, view.card, view.tail_lines), (Style::Board, Card::Tail, 1), "name + last screen line");
    let blocked = &view.groups[0];
    assert_eq!(blocked.key, "lane:blocked");
    assert!(blocked.attention, "the blocked lane is set apart");
    assert!(view.groups[1..].iter().all(|g| !g.attention));
    assert!(blocked.items.iter().any(|i| i.address == "lab-box/t9" && i.blocked));
    assert!(view.groups[3].items.is_empty(), "empty lanes stay as columns");
    assert!(view.groups.iter().flat_map(|g| &g.items).all(|i| i.is_agent), "agents only: the shell t3 isn't on the board");
}

#[test]
fn cards_move_between_lanes_as_events_arrive() {
    let text = std::fs::read_to_string(format!("{HC}/hc-events.jsonl")).unwrap();
    let mut it = text.lines().filter(|l| !l.trim().is_empty());
    let mut table = Table::default();
    assert_eq!(table.apply(&donut_hc::parse_line(it.next().unwrap()).unwrap()), Applied::Changed, "snapshot first");
    let mut history: Vec<(u64, Option<String>)> = vec![(table.seq, lane(&board(&table), "t2"))];
    for line in it {
        let m = donut_hc::parse_line(line).unwrap();
        if table.apply(&m) == Applied::Changed {
            if let Message::Event { terminal, .. } = &m {
                if terminal == "t2" {
                    history.push((table.seq, lane(&board(&table), "t2")));
                }
            }
        }
    }
    let mut moves: Vec<&str> = history.iter().filter_map(|(_, l)| l.as_deref()).collect();
    moves.dedup();
    assert_eq!(moves, ["Idle / Done", "Working", "Idle / Done"], "t2 starts done, works (seq 3494), finishes (3503): {history:?}");

    // A permission prompt moves it to Blocked; an error moves it on; a lost terminal leaves.
    let seq = table.seq;
    let ev = |seq: u64, state: &str| Message::Event {
        seq,
        terminal: "t2".into(),
        kind: "status".into(),
        data: json!({"status": {"app": "claude-code", "state": state, "kind": "permission"}}),
    };
    assert_eq!(table.apply(&ev(seq + 1, "blocked")), Applied::Changed);
    let v = board(&table);
    assert_eq!(lane(&v, "t2").as_deref(), Some("Blocked"));
    assert_eq!(v.groups[0].items.iter().find(|i| i.address == "t2").unwrap().blocked_kind.as_deref(), Some("permission"));
    table.apply(&ev(seq + 2, "error"));
    assert_eq!(lane(&board(&table), "t2").as_deref(), Some("Error"));
    table.apply(&Message::Event { seq: seq + 3, terminal: "t2".into(), kind: "lost".into(), data: json!({}) });
    assert_eq!(lane(&board(&table), "t2"), None, "boards show live terminals only");
}

#[test]
fn user_boards_can_group_by_lane() {
    let spec = parse_spec(&json!({"id": "b", "name": "B", "style": "board", "group_by": "lane"}), "t").unwrap();
    assert_eq!(spec.group_by, GroupBy::Lane);
    assert_eq!(spec.group_by.as_wire(), "lane");
    let mut table = Table::default();
    table.snapshot(1, &[
        json!({"address": "a", "state": "live", "status": {"app": "x", "state": "compacting"}}),
        json!({"address": "b", "state": "live", "status": {"app": "x", "state": "done"}}),
        json!({"address": "c", "state": "live"}),
    ]);
    let v = evaluate_table(&spec, &table, &Context::default());
    assert_eq!(titles(&v), ["Idle / Done", "Other"], "without empty_groups only lanes with cards; unknown words last");
    assert_eq!(v.groups[0].items.len(), 2, "a shell with no status is idle");
    assert!(!v.groups[1].attention);
}
