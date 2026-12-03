//! The fleet view over recorded hc fixtures: two real-shaped hosts, one down, one connecting.

use donut_hc::{HcTerminal, Message, Table};
use donut_layout::{fleet, HostInput, HostState};
use serde_json::Value;

const HC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures");

/// testsshd's dashboard fixture: t1 working, t3 a shell, lab-box/t9 blocked, t5 finished.
fn list_terms() -> Vec<HcTerminal> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(format!("{HC}/list.json")).unwrap()).unwrap();
    let mut t = Table::default();
    t.snapshot(1, v["result"]["terminals"].as_array().unwrap());
    t.terminals.into_values().collect()
}

/// The recorded `hc connect` session's table (no one blocked).
fn recorded_terms() -> Vec<HcTerminal> {
    let mut t = Table::default();
    for line in std::fs::read_to_string(format!("{HC}/connect-requests.jsonl")).unwrap().lines() {
        match donut_hc::parse_line(line) {
            Ok(Message::Response { id: 5, result }) => t.snapshot(result["seq"].as_u64().unwrap(), result["terminals"].as_array().unwrap()),
            Ok(m) if t.seq > 0 => {
                t.apply(&m);
            }
            _ => {}
        }
    }
    t.terminals.into_values().collect()
}

#[test]
fn fleet_over_fixtures() {
    let (mac, studio) = (list_terms(), recorded_terms());
    let agents_on_studio = studio.iter().filter(|t| t.state == "live" && t.is_agent()).count();
    let f = fleet(&[
        HostInput { id: "mac", label: "Mac mini", state: HostState::Live, problem: None, terminals: &mac },
        HostInput { id: "nas", label: "NAS", state: HostState::Unreachable, problem: Some("connection timed out"), terminals: &[] },
        HostInput { id: "studio", label: "Studio", state: HostState::Live, problem: Some("hc event gap; resubscribing"), terminals: &studio },
        HostInput { id: "pi", label: "Pi", state: HostState::Connecting, problem: None, terminals: &[] },
    ]);
    assert_eq!((f.live, f.unreachable, f.connecting), (2, 1, 1));
    assert_eq!(f.needs_you_total, 1);
    let rory = &f.needs_you[0];
    assert_eq!((rory.host_label.as_str(), rory.item.address.as_str(), rory.item.machine.as_deref()), ("Mac mini", "lab-box/t9", Some("lab-box")));
    let mac_s = &f.hosts[0];
    assert_eq!(mac_s.items.iter().map(|c| c.item.address.as_str()).collect::<Vec<_>>(), ["t1"], "the shell and the finished terminal are not agents");
    assert_eq!(mac_s.needs_you, 1);
    let studio_s = &f.hosts[2];
    assert_eq!((studio_s.items.len(), studio_s.needs_you), (agents_on_studio, 0));
    assert_eq!(studio_s.problem.as_deref(), Some("hc event gap; resubscribing"), "a live hub's trouble is shown, its cards still are");
    assert!(f.hosts.iter().flat_map(|h| &h.items).all(|c| f.hosts.iter().any(|h| h.id == c.host_id && h.label == c.host_label)));
}
