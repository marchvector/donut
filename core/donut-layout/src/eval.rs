//! Evaluating a spec against the hc terminal table: filter → sort → group.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use donut_hc::{HcTerminal, Table};

use crate::board::{lane_of, Lane};
use crate::spec::{printable, Card, Filter, GroupBy, LayoutSpec, Sort, Style};

/// Most items one view carries; the rest are dropped (after sorting) and `truncated` is set.
pub const MAX_ITEMS: usize = 500;
/// Most groups one view carries; items past it land in one "Other" group.
pub const MAX_GROUPS: usize = 100;
const MAX_TEXT: usize = 200;

/// Facts the table alone doesn't have. All maps are optional: missing entries group as
/// "Other" (repo) / "No team".
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// cwd → root of the git repository containing it. Only consulted for terminals on this
    /// host: a remote terminal's cwd is a path on another machine.
    pub repos: BTreeMap<String, String>,
    /// cwd → the branch checked out there (or a short hash when detached). This host only, like
    /// `repos`; shown on every card whose cwd has one, whatever the grouping.
    pub branches: BTreeMap<String, String>,
    /// terminal address → team name.
    pub teams: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub address: String,
    pub name: String,
    /// Status word: idle, working, done, blocked, error … or the hc state (finished, lost) for a
    /// terminal that isn't live.
    pub state: String,
    /// live, finished, lost …
    pub terminal_state: String,
    pub blocked: bool,
    pub blocked_kind: Option<String>,
    pub message: Option<String>,
    pub cwd: Option<String>,
    /// The git branch of the cwd, when the caller resolved one (`Context::branches`).
    pub branch: Option<String>,
    /// The hc machine for a remote terminal (`lab-box` of `lab-box/t9`); None on this host.
    pub machine: Option<String>,
    pub turn: u64,
    pub status_ms: Option<u64>,
    pub is_agent: bool,
    pub has_transcript: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// Stable id for diffing (`status:blocked`, `repo:/src/app`, `none`).
    pub key: String,
    pub title: String,
    pub items: Vec<Item>,
    /// Needs the user (the blocked status group or lane): renderers set it apart.
    pub attention: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub id: String,
    pub name: String,
    pub style: Style,
    pub card: Card,
    pub tail_lines: u32,
    pub groups: Vec<Group>,
    /// Terminals that matched the filter (before the item cap).
    pub total: usize,
    pub truncated: bool,
}

/// The status word a terminal is filtered and grouped by.
pub fn status_word(t: &HcTerminal) -> String {
    if t.state != "live" {
        return t.state.clone();
    }
    match &t.status {
        Some(s) if !s.state.is_empty() => s.state.clone(),
        _ => "idle".into(),
    }
}

/// `lab-box` for `lab-box/t9`; None for a terminal on this host.
pub fn machine_of(address: &str) -> Option<&str> {
    address.split_once('/').map(|(m, _)| m)
}

/// Does a terminal pass the filter?
pub fn matches(f: &Filter, t: &HcTerminal) -> bool {
    let states_ok = if f.states.is_empty() { t.state == "live" } else { f.states.contains(&t.state) };
    states_ok
        && f.agents.is_none_or(|a| t.is_agent() == a)
        && (f.status.is_empty() || f.status.contains(&status_word(t)))
        && f.labels.iter().all(|(k, v)| t.labels.get(k) == Some(v))
        && f.has_labels.iter().all(|k| t.labels.contains_key(k))
        && f.cwd_prefix.as_deref().is_none_or(|p| t.cwd.as_deref().is_some_and(|c| under(c, p)))
        && f.machine.as_deref().is_none_or(|m| machine_of(&t.address).unwrap_or("local") == m)
}

/// `c` is `p` or inside it (component-wise, so `/src/app2` is not under `/src/app`).
fn under(c: &str, p: &str) -> bool {
    p == "/" || c == p || c.strip_prefix(p).is_some_and(|rest| rest.starts_with('/'))
}

/// The distinct cwds of terminals a spec shows on this host: what a caller resolves into
/// `Context::repos` / `Context::branches` (remote terminals' cwds are on other machines).
pub fn cwds<'a>(spec: &LayoutSpec, terminals: impl IntoIterator<Item = &'a HcTerminal>) -> Vec<String> {
    let mut v: Vec<String> = terminals
        .into_iter()
        .filter(|t| machine_of(&t.address).is_none() && matches(&spec.filter, t))
        .filter_map(|t| t.cwd.clone())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Evaluate against a live table.
pub fn evaluate_table(spec: &LayoutSpec, table: &Table, ctx: &Context) -> View {
    evaluate(spec, table.terminals.values(), ctx)
}

/// Filter, sort and group `terminals` as `spec` says.
pub fn evaluate<'a>(spec: &LayoutSpec, terminals: impl IntoIterator<Item = &'a HcTerminal>, ctx: &Context) -> View {
    let mut hits: Vec<&HcTerminal> = terminals.into_iter().filter(|t| matches(&spec.filter, t)).collect();
    hits.sort_by(|a, b| order(spec.sort, a, b));
    let total = hits.len();
    hits.truncate(MAX_ITEMS);

    let mut groups: Vec<Group> = Vec::new();
    if spec.empty_groups && spec.group_by == GroupBy::Status {
        for s in CANONICAL {
            groups.push(Group { key: format!("status:{s}"), title: title_case(s), items: vec![], attention: s == "blocked" });
        }
    }
    if spec.empty_groups && spec.group_by == GroupBy::Lane {
        for l in Lane::COLUMNS {
            groups.push(Group { key: l.key().into(), title: l.title().into(), items: vec![], attention: l == Lane::Blocked });
        }
    }
    for t in hits {
        let (key, title) = group_of(&spec.group_by, t, ctx);
        let i = match groups.iter().position(|g| g.key == key) {
            Some(i) => i,
            None if groups.len() + 1 < MAX_GROUPS => {
                let attention = key == "status:blocked" || key == Lane::Blocked.key();
                groups.push(Group { key, title, items: vec![], attention });
                groups.len() - 1
            }
            None => match groups.iter().position(|g| g.key == OTHER) {
                Some(i) => i,
                None => {
                    groups.push(Group { key: OTHER.into(), title: "Other".into(), items: vec![], attention: false });
                    groups.len() - 1
                }
            },
        };
        groups[i].items.push(item(t, ctx));
    }
    let by = &spec.group_by;
    groups.sort_by(|a, b| group_rank(by, a).cmp(&group_rank(by, b)).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    View {
        id: spec.id.clone(),
        name: spec.name.clone(),
        style: spec.style,
        card: spec.card,
        tail_lines: spec.tail_lines,
        groups,
        total,
        truncated: total > MAX_ITEMS,
    }
}

const OTHER: &str = "other";
const CANONICAL: [&str; 5] = ["blocked", "working", "idle", "done", "error"];

fn order(sort: Sort, a: &HcTerminal, b: &HcTerminal) -> Ordering {
    let by = match sort {
        Sort::Status => b.is_blocked().cmp(&a.is_blocked()).then(b.status_ms.cmp(&a.status_ms)),
        Sort::Recent => b.status_ms.cmp(&a.status_ms),
        Sort::Name => a.display_name().to_lowercase().cmp(&b.display_name().to_lowercase()),
        Sort::Address => Ordering::Equal,
    };
    by.then_with(|| a.address.cmp(&b.address))
}

fn group_of(by: &GroupBy, t: &HcTerminal, ctx: &Context) -> (String, String) {
    match by {
        GroupBy::None => ("none".into(), "All".into()),
        GroupBy::Status => {
            let s = status_word(t);
            (format!("status:{s}"), title_case(&clean(&s)))
        }
        GroupBy::Lane => {
            let l = lane_of(t);
            (l.key().into(), l.title().into())
        }
        GroupBy::Label(k) => match t.labels.get(k) {
            Some(v) => (format!("label:{v}"), clean(v)),
            None => ("label:".into(), format!("No {}", clean(k))),
        },
        GroupBy::Machine => match machine_of(&t.address) {
            Some(m) => (format!("machine:{m}"), clean(m)),
            None => ("machine:".into(), "This host".into()),
        },
        GroupBy::Team => match ctx.teams.get(&t.address) {
            Some(team) => (format!("team:{team}"), clean(team)),
            None => ("team:".into(), "No team".into()),
        },
        // Not in a repo (or remote, or unresolved) shares the overflow group: one "Other".
        GroupBy::Repo => match local_fact(t, &ctx.repos) {
            Some(root) => {
                let name = root.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(root);
                (format!("repo:{root}"), clean(name))
            }
            None => (OTHER.into(), "Other".into()),
        },
    }
}

/// A per-cwd fact for a terminal on this host.
fn local_fact<'a>(t: &HcTerminal, map: &'a BTreeMap<String, String>) -> Option<&'a String> {
    if machine_of(&t.address).is_some() {
        return None;
    }
    map.get(t.cwd.as_ref()?)
}

/// Groups sort by rank, then title: status groups in workflow order, and the catch-all
/// ("This host" excepted) groups last.
fn group_rank(by: &GroupBy, g: &Group) -> u8 {
    if g.key == OTHER {
        return 250;
    }
    match by {
        GroupBy::Status => {
            let s = g.key.trim_start_matches("status:");
            match CANONICAL.iter().position(|c| *c == s) {
                Some(i) => i as u8,
                None if s == "finished" || s == "lost" => 20,
                None => 10,
            }
        }
        GroupBy::Lane => Lane::from_key(&g.key).map_or(10, |l| l as u8),
        GroupBy::Machine if g.key == "machine:" => 0, // this host first
        _ if g.key.ends_with(':') => 200,            // No <label>, No team
        _ => 100,
    }
}

fn item(t: &HcTerminal, ctx: &Context) -> Item {
    let st = t.status.clone().unwrap_or_default();
    Item {
        address: t.address.clone(),
        name: clean(&t.display_name()),
        state: status_word(t),
        terminal_state: t.state.clone(),
        blocked: t.is_blocked(),
        blocked_kind: st.kind.map(|k| clean(&k)),
        message: st.msg.map(|m| clean(&m)).filter(|m| !m.is_empty()),
        cwd: t.cwd.clone(),
        branch: local_fact(t, &ctx.branches).map(|b| clean(b)).filter(|b| !b.is_empty()),
        machine: machine_of(&t.address).map(str::to_owned),
        turn: t.turn,
        status_ms: t.status_ms,
        is_agent: t.is_agent(),
        has_transcript: t.labels.contains_key("claude.session"),
    }
}

/// hc text for display: printable characters only, bounded.
fn clean(s: &str) -> String {
    s.chars().filter(|&c| printable(c)).take(MAX_TEXT).collect()
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
