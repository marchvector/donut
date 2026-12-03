//! Fleet: the agents of every saved host in one view, with one combined Needs-you section on top
//! and the rest grouped by host (issue #6).
//!
//! Sans IO like the rest of the crate: the app connects to its hosts in parallel (each host has
//! its own hc connection) and hands over whatever each one has right now. A host that is still
//! connecting or can't be reached is a section with its state and problem, never a reason to
//! wait: the view is built from the hosts that answered, and rebuilt as the others do.

use donut_hc::HcTerminal;

use crate::eval::{evaluate, matches, Context, Item};
use crate::spec::{printable, GroupBy, LayoutSpec};

/// Most hosts one fleet view carries; the rest are counted in `dropped`.
pub const MAX_HOSTS: usize = 64;
/// Most cards one host section carries (after sorting); `truncated` is set past it.
pub const MAX_HOST_ITEMS: usize = 200;
/// Most cards the combined Needs-you section carries; `needs_you_total` keeps the full count.
pub const MAX_NEEDS_YOU: usize = 500;
const MAX_LABEL: usize = 64;
const MAX_PROBLEM: usize = 200;
const MAX_ID: usize = 64;

/// Where the app's connection to a host stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostState {
    /// Not answered yet (connecting, or waiting for hc's first snapshot).
    Connecting,
    Live,
    /// Couldn't connect, no hc on the host, or the host key needs confirming.
    Unreachable,
}

/// One saved host as the app sees it now.
#[derive(Debug, Clone, Copy)]
pub struct HostInput<'a> {
    /// The app's id for the host (a UUID): `[A-Za-z0-9_-]`, 1-64.
    pub id: &'a str,
    /// The name the user gave the host.
    pub label: &'a str,
    pub state: HostState,
    /// Why it is unreachable, or a live hub's connection trouble (it keeps retrying).
    pub problem: Option<&'a str>,
    /// The host's hc table; ignored unless `state` is `Live`.
    pub terminals: &'a [HcTerminal],
}

/// A card: an agent and the host it runs on.
#[derive(Debug, Clone, PartialEq)]
pub struct FleetItem {
    pub host_id: String,
    pub host_label: String,
    pub item: Item,
}

/// One host's section: its agents that don't need you (those are in [`Fleet::needs_you`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FleetHost {
    pub id: String,
    pub label: String,
    pub state: HostState,
    pub problem: Option<String>,
    /// Agents on this host that need you.
    pub needs_you: usize,
    /// Agents that don't need you, blocked-first order (so: most recent first), at most
    /// [`MAX_HOST_ITEMS`].
    pub items: Vec<FleetItem>,
    /// Agents on this host that don't need you (before the cap).
    pub total: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fleet {
    /// Blocked agents of every live host, most recently blocked first.
    pub needs_you: Vec<FleetItem>,
    /// The combined Needs-you count across every live host.
    pub needs_you_total: usize,
    /// One section per host, in the order the app gave them.
    pub hosts: Vec<FleetHost>,
    pub live: usize,
    pub connecting: usize,
    pub unreachable: usize,
    /// Hosts left out: a bad or repeated id, or past [`MAX_HOSTS`].
    pub dropped: usize,
}

/// An app host id: 1-64 of `A-Z a-z 0-9 - _` (UUIDs pass).
pub fn is_host_id(s: &str) -> bool {
    (1..=MAX_ID).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The agents filter and blocked-first sort of the built-in `agents` layout, ungrouped.
fn agents_spec() -> LayoutSpec {
    let mut spec = crate::builtins().iter().find(|s| s.id == "agents").expect("agents built-in").clone();
    spec.group_by = GroupBy::None;
    spec
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|&c| printable(c)).take(max).collect::<String>().trim().to_owned()
}

/// Build the fleet view from what each host has now.
pub fn fleet(hosts: &[HostInput<'_>]) -> Fleet {
    let spec = agents_spec();
    let mut out = Fleet { needs_you: vec![], needs_you_total: 0, hosts: vec![], live: 0, connecting: 0, unreachable: 0, dropped: 0 };
    // (status_ms, host index, item) so the combined section sorts across hosts deterministically.
    let mut blocked: Vec<(Option<u64>, usize, FleetItem)> = Vec::new();
    for h in hosts {
        if out.hosts.len() >= MAX_HOSTS || !is_host_id(h.id) || out.hosts.iter().any(|s| s.id == h.id) {
            out.dropped += 1;
            continue;
        }
        let label = match clean(h.label, MAX_LABEL) {
            l if l.is_empty() => h.id.to_owned(),
            l => l,
        };
        let problem = h.problem.map(|p| clean(p, MAX_PROBLEM)).filter(|p| !p.is_empty());
        let mut section =
            FleetHost { id: h.id.to_owned(), label, state: h.state, problem, needs_you: 0, items: vec![], total: 0, truncated: false };
        match h.state {
            HostState::Connecting => out.connecting += 1,
            HostState::Unreachable => out.unreachable += 1,
            HostState::Live => {
                out.live += 1;
                // hc addresses are untrusted: anything that isn't shell-safe never becomes a card.
                let terms = h.terminals.iter().filter(|t| donut_hc::is_address(&t.address));
                section.needs_you = terms.clone().filter(|t| t.is_blocked() && matches(&spec.filter, t)).count();
                section.total = terms.clone().filter(|t| !t.is_blocked() && matches(&spec.filter, t)).count();
                out.needs_you_total += section.needs_you;
                let host_index = out.hosts.len();
                let view = evaluate(&spec, terms, &Context::default());
                let card = |item: Item| FleetItem { host_id: section.id.clone(), host_label: section.label.clone(), item };
                let mut rest = Vec::new();
                for item in view.groups.into_iter().flat_map(|g| g.items) {
                    if item.blocked {
                        blocked.push((item.status_ms, host_index, card(item)));
                    } else if rest.len() < MAX_HOST_ITEMS {
                        rest.push(card(item));
                    }
                }
                section.truncated = section.total > rest.len();
                section.items = rest;
            }
        }
        out.hosts.push(section);
    }
    // Most recently blocked first; ties by host order, then address.
    blocked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then_with(|| a.2.item.address.cmp(&b.2.item.address)));
    out.needs_you = blocked.into_iter().take(MAX_NEEDS_YOU).map(|(_, _, i)| i).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn term(address: &str, state: &str, ms: u64) -> HcTerminal {
        HcTerminal::from_value(&json!({
            "address": address, "state": "live", "status_ms": ms, "turn": 1,
            "status": {"state": state, "app": "claude", "kind": if state == "blocked" { "permission" } else { "" }},
            "foreground": {"argv": ["claude"]}
        }))
        .unwrap()
    }

    fn host<'a>(id: &'a str, label: &'a str, terminals: &'a [HcTerminal]) -> HostInput<'a> {
        HostInput { id, label, state: HostState::Live, problem: None, terminals }
    }

    #[test]
    fn needs_you_merges_across_hosts_most_recent_first() {
        let a = [term("t1", "blocked", 100), term("t2", "working", 50), term("t3", "blocked", 300)];
        let b = [term("t1", "blocked", 200), term("t4", "idle", 10)];
        let f = fleet(&[host("a", "Mac", &a), host("b", "Lab", &b)]);
        assert_eq!(f.needs_you_total, 3);
        let order: Vec<_> = f.needs_you.iter().map(|c| (c.host_label.as_str(), c.item.address.as_str())).collect();
        assert_eq!(order, [("Mac", "t3"), ("Lab", "t1"), ("Mac", "t1")], "same address on two hosts stays two cards");
        assert_eq!((f.hosts[0].needs_you, f.hosts[1].needs_you), (2, 1));
        assert_eq!(f.hosts[0].items.iter().map(|c| c.item.address.as_str()).collect::<Vec<_>>(), ["t2"]);
        assert!(f.hosts.iter().all(|h| h.items.iter().all(|c| c.host_id == h.id && c.host_label == h.label && !c.item.blocked)));
    }

    #[test]
    fn unreachable_and_connecting_hosts_dont_block_the_view() {
        let a = [term("t1", "blocked", 1)];
        let ignored = [term("t9", "blocked", 9)];
        let f = fleet(&[
            HostInput { id: "down", label: "Down", state: HostState::Unreachable, problem: Some("connection refused"), terminals: &ignored },
            HostInput { id: "slow", label: "Slow", state: HostState::Connecting, problem: None, terminals: &[] },
            host("up", "Up", &a),
        ]);
        assert_eq!((f.live, f.connecting, f.unreachable, f.dropped), (1, 1, 1, 0));
        assert_eq!(f.needs_you_total, 1, "a host that isn't live contributes nothing, even with stale terminals");
        assert_eq!(f.hosts.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["Down", "Slow", "Up"], "the app's order");
        assert_eq!(f.hosts[0].problem.as_deref(), Some("connection refused"));
        assert!(f.hosts[0].items.is_empty() && f.hosts[1].items.is_empty());
    }

    #[test]
    fn hostile_input_is_bounded() {
        let mut evil = term("t1; rm -rf ~", "blocked", 5);
        evil.name = Some("x".into());
        let terms = [evil, term("t2", "working", 1)];
        let f = fleet(&[
            HostInput { id: "a", label: "\u{202E}Mac\u{0007}", state: HostState::Live, problem: Some(&"p".repeat(5000)), terminals: &terms },
            host("a", "dup", &[]),
            host("../x", "bad id", &[]),
            host("b", "   ", &[]),
        ]);
        assert_eq!(f.dropped, 2, "a repeated id and a bad id");
        assert_eq!(f.hosts[0].label, "Mac");
        assert_eq!(f.hosts[0].problem.as_ref().map(String::len), Some(MAX_PROBLEM));
        assert_eq!(f.hosts[1].label, "b", "an empty label falls back to the id");
        assert_eq!(f.needs_you_total, 0, "a non-address terminal never becomes a card");
        assert_eq!(f.hosts[0].items.len(), 1);
        assert!(is_host_id("3F2504E0-4F89-11D3-9A0C-0305E82C3301"));
        assert!(!is_host_id("") && !is_host_id("a b") && !is_host_id(&"a".repeat(65)));
    }

    #[test]
    fn caps() {
        let many: Vec<HcTerminal> = (0..MAX_HOST_ITEMS + 5).map(|i| term(&format!("t{i}"), "working", i as u64)).collect();
        let blocked: Vec<HcTerminal> = (0..MAX_NEEDS_YOU + 3).map(|i| term(&format!("t{i}"), "blocked", i as u64)).collect();
        let ids: Vec<String> = (0..MAX_HOSTS + 2).map(|i| format!("h{i}")).collect();
        let mut hosts: Vec<HostInput> = vec![host("busy", "Busy", &many), host("stuck", "Stuck", &blocked)];
        hosts.extend(ids.iter().map(|id| host(id, id, &[])));
        let f = fleet(&hosts);
        assert_eq!(f.hosts.len(), MAX_HOSTS);
        assert_eq!(f.dropped, 4);
        let busy = &f.hosts[0];
        assert_eq!((busy.items.len(), busy.total, busy.truncated), (MAX_HOST_ITEMS, MAX_HOST_ITEMS + 5, true));
        assert_eq!(busy.items[0].item.address, format!("t{}", MAX_HOST_ITEMS + 4), "most recent kept");
        assert_eq!((f.needs_you.len(), f.needs_you_total), (MAX_NEEDS_YOU, MAX_NEEDS_YOU + 3));
    }
}
