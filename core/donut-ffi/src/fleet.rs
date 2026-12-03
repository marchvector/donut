//! Fleet over FFI (issue #6): every saved host's agents in one view, one combined Needs-you
//! section on top, the rest grouped by host.
//!
//! The app keeps one `HcHub` per host and connects them in parallel; `fleet_view` only reads
//! whatever each hub has now (no IO, never waits), so a host that is still connecting or can't be
//! reached shows as a section with its state while the others render. The app calls it again on
//! any hub's `on_agents_changed` and whenever a host's connection state changes.

use std::sync::Arc;

use donut_layout::{HostInput, HostState};

use crate::hub::HcHub;
use crate::layouts::LayoutItem;

#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq, Debug)]
pub enum FleetHostState {
    Connecting,
    Live,
    /// Couldn't connect, no hc, or the host key needs confirming (`problem` says which).
    Unreachable,
}

/// One saved host, as the app's connection to it stands now.
#[derive(uniffi::Record, Clone)]
pub struct FleetHostInput {
    /// The app's id for the host (its UUID).
    pub id: String,
    /// The host's name in the app.
    pub label: String,
    pub state: FleetHostState,
    pub problem: Option<String>,
    /// The host's hub once it is live (a `Live` host without one counts as connecting).
    pub hub: Option<Arc<HcHub>>,
}

/// An agent card, labelled with the host it runs on.
#[derive(uniffi::Record, Clone, Debug)]
pub struct FleetCard {
    pub host_id: String,
    pub host_label: String,
    pub item: LayoutItem,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct FleetHostSection {
    pub id: String,
    pub label: String,
    pub state: FleetHostState,
    pub problem: Option<String>,
    /// This host's share of the combined Needs-you count.
    pub needs_you: u32,
    /// Agents that don't need you (those are in `FleetView.needs_you`), at most 200.
    pub cards: Vec<FleetCard>,
    pub total: u32,
    pub truncated: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct FleetView {
    /// Blocked agents of every live host, most recently blocked first (at most 500).
    pub needs_you: Vec<FleetCard>,
    pub needs_you_total: u32,
    /// One section per host, in the order given.
    pub hosts: Vec<FleetHostSection>,
    pub live: u32,
    pub connecting: u32,
    pub unreachable: u32,
    /// Hosts left out (a bad or repeated id, or more than 64).
    pub dropped: u32,
}

fn state(s: FleetHostState) -> HostState {
    match s {
        FleetHostState::Connecting => HostState::Connecting,
        FleetHostState::Live => HostState::Live,
        FleetHostState::Unreachable => HostState::Unreachable,
    }
}

fn state_record(s: HostState) -> FleetHostState {
    match s {
        HostState::Connecting => FleetHostState::Connecting,
        HostState::Live => FleetHostState::Live,
        HostState::Unreachable => FleetHostState::Unreachable,
    }
}

fn item(i: donut_layout::Item) -> LayoutItem {
    LayoutItem {
        address: i.address,
        name: i.name,
        state: i.state,
        terminal_state: i.terminal_state,
        blocked: i.blocked,
        blocked_kind: i.blocked_kind,
        message: i.message,
        cwd: i.cwd,
        branch: i.branch,
        machine: i.machine,
        turn: i.turn,
        status_ms: i.status_ms,
        is_agent: i.is_agent,
        has_transcript: i.has_transcript,
    }
}

fn card(c: donut_layout::FleetItem) -> FleetCard {
    FleetCard { host_id: c.host_id, host_label: c.host_label, item: item(c.item) }
}

/// Hosts with a snapshot of their table: what the core evaluates. Split from `fleet_view` so it
/// is testable without a live hub.
pub(crate) fn fleet_record(hosts: &[(FleetHostInput, Vec<donut_hc::HcTerminal>)]) -> FleetView {
    let inputs: Vec<HostInput> = hosts
        .iter()
        .map(|(h, terms)| HostInput {
            id: &h.id,
            label: &h.label,
            state: state(h.state),
            problem: h.problem.as_deref(),
            terminals: terms,
        })
        .collect();
    let f = donut_layout::fleet(&inputs);
    FleetView {
        needs_you: f.needs_you.into_iter().map(card).collect(),
        needs_you_total: f.needs_you_total as u32,
        hosts: f
            .hosts
            .into_iter()
            .map(|s| FleetHostSection {
                id: s.id,
                label: s.label,
                state: state_record(s.state),
                problem: s.problem,
                needs_you: s.needs_you as u32,
                cards: s.items.into_iter().map(card).collect(),
                total: s.total as u32,
                truncated: s.truncated,
            })
            .collect(),
        live: f.live as u32,
        connecting: f.connecting as u32,
        unreachable: f.unreachable as u32,
        dropped: f.dropped as u32,
    }
}

/// The fleet view from every host's connection as it stands. Never blocks on a host: it reads
/// each live hub's current table (one at a time, under its lock) and nothing else.
#[uniffi::export]
pub fn fleet_view(hosts: Vec<FleetHostInput>) -> FleetView {
    let snapshots: Vec<(FleetHostInput, Vec<donut_hc::HcTerminal>)> = hosts
        .into_iter()
        .take(donut_layout::fleet::MAX_HOSTS * 4) // bound the copying; the core drops the rest
        .map(|mut h| {
            let terms = match (&h.state, &h.hub) {
                (FleetHostState::Live, Some(hub)) => hub.table.lock().unwrap().terminals.values().cloned().collect(),
                (FleetHostState::Live, None) => {
                    h.state = FleetHostState::Connecting;
                    vec![]
                }
                _ => vec![],
            };
            (h, terms)
        })
        .collect();
    fleet_record(&snapshots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list_terms() -> Vec<donut_hc::HcTerminal> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures/list.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        v["result"]["terminals"].as_array().unwrap().iter().filter_map(donut_hc::HcTerminal::from_value).collect()
    }

    fn input(id: &str, state: FleetHostState, problem: Option<&str>) -> FleetHostInput {
        FleetHostInput { id: id.into(), label: id.to_uppercase(), state, problem: problem.map(Into::into), hub: None }
    }

    #[test]
    fn records_carry_host_labels_and_counts() {
        let v = fleet_record(&[
            (input("mac", FleetHostState::Live, None), list_terms()),
            (input("nas", FleetHostState::Unreachable, Some("Network unreachable")), vec![]),
            (input("lab", FleetHostState::Live, None), list_terms()),
        ]);
        assert_eq!((v.needs_you_total, v.live, v.unreachable, v.connecting), (2, 2, 1, 0));
        assert!(v.needs_you.iter().all(|c| c.item.blocked && c.item.address == "lab-box/t9"));
        assert_eq!(v.needs_you.iter().map(|c| c.host_label.as_str()).collect::<Vec<_>>(), ["MAC", "LAB"], "same address, two hosts");
        assert_eq!(v.hosts[1].state, FleetHostState::Unreachable);
        assert_eq!(v.hosts[1].problem.as_deref(), Some("Network unreachable"));
        assert_eq!(v.hosts[0].cards.iter().map(|c| (c.host_id.as_str(), c.item.address.as_str())).collect::<Vec<_>>(), [("mac", "t1")]);
    }

    #[test]
    fn live_without_a_hub_counts_as_connecting() {
        let v = fleet_view(vec![input("mac", FleetHostState::Live, None), input("pi", FleetHostState::Connecting, None)]);
        assert_eq!((v.live, v.connecting), (0, 2));
        assert_eq!(v.hosts[0].state, FleetHostState::Connecting);
        assert_eq!(v.needs_you_total, 0);
    }
}
