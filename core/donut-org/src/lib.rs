//! herdr-teams org model: companies → departments → teams → members, joined to live hc terminals.
//! Port of the read-only queries of herdr-teams `teams-core.js` / `teams-rollup.js`, following
//! herdr-mobile's OrgKit and checked against the same golden answers (`tests/golden.rs`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use donut_hc::HcTerminal;
use serde_json::{Map, Value};

mod spend;
pub use spend::{day_key, short_tokens, MemberTokens, SpendDoc, Tokens, Window, DAY_MS, MAX_SPEND_BYTES};

pub const LABEL_MEMBER: &str = "team.member";
pub const SOURCE_MARK: &str = "@source";

/// JS default sort (UTF-16 code units), so names sort as herdr-teams sorts them.
fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Member {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub team: Option<String>,
    pub state: String,
    pub space: Option<String>,
    pub hc_name: Option<String>,
    pub terminal: Option<String>,
    pub machine: Option<String>,
    pub role: Option<String>,
}

impl Member {
    pub fn is_agent(&self) -> bool {
        self.kind == "agent"
    }
    /// Not laid off.
    pub fn is_live(&self) -> bool {
        self.state != "laid_off"
    }
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Team {
    pub id: String,
    pub parent: Option<String>,
    pub lead: Option<String>,
    pub deputy: Option<String>,
    pub about: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct CompanyRecord {
    name: Option<String>,
    root: Option<String>,
    partners: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Company {
    pub id: String,
    pub name: String,
    pub root: String,
    pub partners: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveLead {
    pub member: String,
    pub space: Option<String>,
    pub implicit: bool,
    pub acting: bool,
}

/// A parsed `teams.json`. Members and teams keep file order (herdr-teams lists them that way).
#[derive(Debug, Default)]
pub struct TeamsDoc {
    pub members: Vec<Member>,
    pub teams: Vec<Team>,
    companies: Vec<(String, CompanyRecord)>,
    /// Lookups built once by `parse`: a hostile host's 20 000-team org must not cost a scan of
    /// every team per lookup (that made the org and spend views O(n^3)).
    index: Index,
}

#[derive(Debug, Default)]
struct Index {
    /// (teams, members) counts when built: a doc changed since falls back to scanning.
    built_for: (usize, usize),
    teams: HashMap<String, usize>,
    members: HashMap<String, usize>,
    /// Child team positions, sorted as `children` sorts them.
    children: HashMap<String, Vec<usize>>,
    /// Member positions by their `team`, in file order.
    team_members: HashMap<String, Vec<usize>>,
}

fn s(o: &Map<String, Value>, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(str::to_owned)
}

impl TeamsDoc {
    /// Parse strictly: a document that isn't the expected shape yields `None` rather than a
    /// partly-bound org (the same fail-closed stance as herdr-mobile's gate).
    pub fn parse(text: &str) -> Option<TeamsDoc> {
        let v: Value = serde_json::from_str(text).ok()?;
        let o = v.as_object()?;
        let mut doc = TeamsDoc::default();
        for (id, m) in o.get("members")?.as_object()? {
            let m = m.as_object()?;
            for k in ["kind", "name", "team", "state", "space", "tab", "hcName", "cwd", "machine", "terminal"] {
                if m.get(k).is_some_and(|v| !v.is_string() && !v.is_null()) {
                    return None;
                }
            }
            doc.members.push(Member {
                id: id.clone(),
                kind: s(m, "kind").unwrap_or_else(|| "agent".into()),
                name: s(m, "name"),
                team: s(m, "team"),
                state: s(m, "state").unwrap_or_else(|| "active".into()),
                space: s(m, "space"),
                hc_name: s(m, "hcName"),
                terminal: s(m, "terminal"),
                machine: s(m, "machine"),
                role: m.get("role").and_then(|r| r.get("ref")).and_then(Value::as_str).map(str::to_owned),
            });
        }
        for (id, t) in o.get("teams").and_then(Value::as_object).into_iter().flatten() {
            let t = t.as_object()?;
            doc.teams.push(Team { id: id.clone(), parent: s(t, "parent"), lead: s(t, "lead"), deputy: s(t, "deputy"), about: s(t, "about") });
        }
        for (id, c) in o.get("companies").and_then(Value::as_object).into_iter().flatten() {
            let Some(c) = c.as_object() else { continue };
            doc.companies.push((
                id.clone(),
                CompanyRecord {
                    name: s(c, "name"),
                    root: s(c, "root"),
                    partners: c.get("partners").and_then(Value::as_array).map(|a| a.iter().filter_map(|p| p.as_str().map(str::to_owned)).collect()),
                },
            ));
        }
        doc.reindex();
        Some(doc)
    }

    fn reindex(&mut self) {
        let mut ix = Index { built_for: (self.teams.len(), self.members.len()), ..Default::default() };
        for (i, t) in self.teams.iter().enumerate() {
            ix.teams.insert(t.id.clone(), i);
        }
        for (i, m) in self.members.iter().enumerate() {
            ix.members.insert(m.id.clone(), i);
            if let Some(t) = &m.team {
                ix.team_members.entry(t.clone()).or_default().push(i);
            }
        }
        for (i, t) in self.teams.iter().enumerate() {
            if let Some(p) = &t.parent {
                ix.children.entry(p.clone()).or_default().push(i);
            }
        }
        for kids in ix.children.values_mut() {
            kids.sort_by(|a, b| js_cmp(&self.teams[*a].id, &self.teams[*b].id));
        }
        self.index = ix;
    }

    fn indexed(&self) -> bool {
        self.index.built_for == (self.teams.len(), self.members.len())
    }

    pub fn member(&self, id: &str) -> Option<&Member> {
        if self.indexed() {
            return self.index.members.get(id).and_then(|&i| self.members.get(i)).filter(|m| m.id == id);
        }
        self.members.iter().find(|m| m.id == id)
    }
    pub fn team(&self, id: &str) -> Option<&Team> {
        if self.indexed() {
            return self.index.teams.get(id).and_then(|&i| self.teams.get(i)).filter(|t| t.id == id);
        }
        self.teams.iter().find(|t| t.id == id)
    }
    fn has_team(&self, id: Option<&str>) -> bool {
        id.is_some_and(|i| self.team(i).is_some())
    }

    /// A member id, or the member bound to a space id.
    pub fn member_of(&self, id: &str) -> Option<&str> {
        if id.is_empty() {
            return None;
        }
        if self.member(id).is_some() {
            return Some(self.member(id).unwrap().id.as_str());
        }
        self.members.iter().find(|m| m.space.as_deref() == Some(id)).map(|m| m.id.as_str())
    }

    pub fn team_of(&self, id: &str) -> Option<&str> {
        let m = self.member(self.member_of(id)?)?;
        (m.is_live() && self.has_team(m.team.as_deref())).then(|| m.team.as_deref().unwrap())
    }

    /// Direct live members in file order, optionally only `agent` or `station`.
    pub fn members_of(&self, team: &str, kind: Option<&str>) -> Vec<&str> {
        if self.team(team).is_none() {
            return vec![];
        }
        let keep = |m: &&Member| m.is_live() && m.team.as_deref() == Some(team) && kind.is_none_or(|k| m.kind == k);
        if self.indexed() {
            let at = self.index.team_members.get(team).map(Vec::as_slice).unwrap_or_default();
            return at.iter().filter_map(|&i| self.members.get(i)).filter(keep).map(|m| m.id.as_str()).collect();
        }
        self.members.iter().filter(keep).map(|m| m.id.as_str()).collect()
    }

    pub fn children(&self, team: &str) -> Vec<&str> {
        if self.indexed() {
            let at = self.index.children.get(team).map(Vec::as_slice).unwrap_or_default();
            return at.iter().filter_map(|&i| self.teams.get(i)).map(|t| t.id.as_str()).collect();
        }
        let mut v: Vec<&str> = self.teams.iter().filter(|t| t.parent.as_deref() == Some(team)).map(|t| t.id.as_str()).collect();
        v.sort_by(|a, b| js_cmp(a, b));
        v
    }

    pub fn ancestors(&self, team: &str) -> Vec<&str> {
        let mut out = vec![];
        let mut seen: HashSet<&str> = HashSet::from([team]);
        let mut cur = self.team(team).and_then(|t| t.parent.as_deref());
        while let Some(c) = cur {
            if self.team(c).is_none() || seen.contains(c) {
                break;
            }
            out.push(self.team(c).unwrap().id.as_str());
            seen.insert(c);
            cur = self.team(c).and_then(|t| t.parent.as_deref());
        }
        out
    }

    /// The team and all descendants, pre-order, siblings sorted. Iterative, so a hostile
    /// thousand-deep teams.json can't overflow the stack.
    pub fn subtree_of(&self, team: &str) -> Vec<&str> {
        let mut out: Vec<&str> = vec![];
        let Some(t) = self.team(team) else { return out };
        let mut stack = vec![t.id.as_str()];
        let mut seen = HashSet::new();
        while let Some(t) = stack.pop() {
            if !seen.insert(t) {
                continue;
            }
            out.push(t);
            let kids = self.children(t);
            stack.extend(kids.into_iter().rev());
        }
        out
    }

    /// `subtree_of(top)` with each team's parent position in the result (None for `top`), so
    /// views get depth and subtree totals in one pass instead of one walk per team.
    pub fn walk(&self, top: &str) -> Vec<(&str, Option<usize>)> {
        let mut out: Vec<(&str, Option<usize>)> = vec![];
        let Some(t) = self.team(top) else { return out };
        let mut stack: Vec<(&str, Option<usize>)> = vec![(t.id.as_str(), None)];
        let mut seen = HashSet::new();
        while let Some((t, parent)) = stack.pop() {
            if !seen.insert(t) {
                continue;
            }
            out.push((t, parent));
            let at = out.len() - 1;
            stack.extend(self.children(t).into_iter().rev().map(|c| (c, Some(at))));
        }
        out
    }

    pub fn roots(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .teams
            .iter()
            .filter(|t| t.parent.is_none() || !self.has_team(t.parent.as_deref()))
            .map(|t| t.id.as_str())
            .collect();
        v.sort_by(|a, b| match (*a == "default", *b == "default") {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => js_cmp(a, b),
        });
        v
    }

    pub fn top_of<'a>(&'a self, team: &'a str) -> Option<&'a str> {
        self.team(team)?;
        Some(self.ancestors(team).last().copied().unwrap_or(self.team(team).unwrap().id.as_str()))
    }

    fn active_agent_of(&self, id: &str, team: &str) -> bool {
        self.member(id).is_some_and(|m| m.is_live() && m.is_agent() && m.team.as_deref() == Some(team) && m.state == "active")
    }

    /// Lead if active; else deputy (acting); else the only active agent (implicit).
    pub fn effective_lead(&self, team: &str) -> Option<EffectiveLead> {
        let t = self.team(team)?;
        let pick = |id: &str, acting: bool, implicit: bool| EffectiveLead {
            member: id.into(),
            space: self.member(id).and_then(|m| m.space.clone()),
            implicit,
            acting,
        };
        if let Some(l) = t.lead.as_deref().filter(|l| self.active_agent_of(l, team)) {
            return Some(pick(l, false, false));
        }
        if let Some(d) = t.deputy.as_deref().filter(|d| self.active_agent_of(d, team)) {
            return Some(pick(d, true, false));
        }
        let act: Vec<&str> = self.members_of(team, Some("agent")).into_iter().filter(|m| self.member(m).unwrap().state == "active").collect();
        (act.len() == 1).then(|| pick(act[0], false, true))
    }

    fn live_companies(&self) -> Vec<(&str, &CompanyRecord)> {
        let mut ids: Vec<&(String, CompanyRecord)> = self.companies.iter().collect();
        ids.sort_by(|a, b| js_cmp(&a.0, &b.0));
        let mut taken: HashSet<&str> = HashSet::new();
        let mut out = vec![];
        for (id, c) in ids {
            let Some(root) = c.root.as_deref() else { continue };
            let Some(t) = self.team(root) else { continue };
            if taken.contains(root) || self.has_team(t.parent.as_deref()) {
                continue;
            }
            taken.insert(root);
            out.push((id.as_str(), c));
        }
        out
    }

    pub fn companies(&self) -> Vec<Company> {
        let mut v: Vec<Company> = self
            .live_companies()
            .into_iter()
            .map(|(id, c)| Company {
                id: id.into(),
                name: c.name.clone().unwrap_or_else(|| id.into()),
                root: c.root.clone().unwrap(),
                partners: self.partners_of(id),
            })
            .collect();
        v.sort_by(|a, b| js_cmp(&a.name, &b.name));
        v
    }

    pub fn company_of_team(&self, team: &str) -> Option<String> {
        let top = self.top_of(team)?;
        self.live_companies().into_iter().find(|(_, c)| c.root.as_deref() == Some(top)).map(|(id, _)| id.to_owned())
    }

    pub fn company_of_member(&self, id: &str) -> Option<String> {
        if id == "human" {
            return None;
        }
        self.company_of_team(self.team_of(id)?)
    }

    pub fn unassigned(&self) -> Vec<&str> {
        let held: HashSet<String> = self.live_companies().iter().filter_map(|(_, c)| c.root.clone()).collect();
        self.roots().into_iter().filter(|r| !held.contains(*r)).collect()
    }

    fn company_root(&self, company: &str) -> Option<&str> {
        self.live_companies().into_iter().find(|(id, _)| *id == company).and_then(|(_, c)| c.root.as_deref())
    }

    pub fn ceo_of(&self, company: &str) -> Option<&str> {
        let root = self.company_root(company)?;
        let lead = self.team(root)?.lead.as_deref()?;
        let m = self.member(lead)?;
        (m.is_live() && m.is_agent() && m.team.as_deref() == Some(root) && m.state != "starting" && m.state != "failed")
            .then_some(m.id.as_str())
    }

    pub fn departments_of(&self, company: &str) -> Vec<&str> {
        self.company_root(company).map(|r| self.children(r)).unwrap_or_default()
    }

    pub fn department_of_team<'a>(&'a self, team: &'a str) -> Option<&'a str> {
        let cid = self.company_of_team(team)?;
        let root = self.company_root(&cid)?;
        if team == root {
            return None;
        }
        std::iter::once(team).chain(self.ancestors(team)).find(|t| self.team(t).and_then(|x| x.parent.as_deref()) == Some(root))
    }

    pub fn partners_of(&self, company: &str) -> Vec<String> {
        let all = self.live_companies();
        let Some((_, c)) = all.iter().find(|(id, _)| *id == company) else { return vec![] };
        let mut v: Vec<String> = c
            .partners
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p != company && all.iter().any(|(id, r)| id == p && r.partners.as_ref().is_some_and(|ps| ps.iter().any(|x| x == company))))
            .collect();
        v.sort_by(|a, b| js_cmp(a, b));
        v
    }
}

// ------------------------------------------------------------------ terminals + rollup

pub fn split_id(s: &str) -> (Option<&str>, &str) {
    match s.find('/') {
        Some(i) if i > 0 => (Some(&s[..i]), &s[i + 1..]),
        _ => (None, s),
    }
}

fn valid_machine(v: &str) -> bool {
    let ok_chars = !v.is_empty()
        && v.len() <= 64
        && v.chars().next().unwrap().is_ascii_alphanumeric()
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    let is_tid = v.starts_with('t') && v.len() > 1 && v[1..].chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase());
    ok_chars && !is_tid
}

pub fn machine_of(m: &Member) -> Option<String> {
    if let Some(x) = m.machine.as_deref().filter(|x| valid_machine(x) || *x == SOURCE_MARK) {
        return Some(x.into());
    }
    for k in [m.space.as_deref(), m.terminal.as_deref()].into_iter().flatten() {
        if let (Some(mach), _) = split_id(k) {
            if valid_machine(mach) || mach == SOURCE_MARK {
                return Some(mach.into());
            }
        }
    }
    None
}

impl TeamsDoc {
    pub fn is_remote(&self, id: &str) -> bool {
        match self.member_of(id).and_then(|m| self.member(m)) {
            Some(m) => machine_of(m).is_some(),
            None => id.contains('/'),
        }
    }

    /// The live terminal a member sits in: labelled with its id, else its recorded terminal or
    /// hc name, else a terminal in its space.
    pub fn member_terminal<'a>(&self, id: &str, terms: &'a [HcTerminal]) -> Option<&'a HcTerminal> {
        let m = self.member(self.member_of(id)?)?;
        let machine = machine_of(m);
        let live: Vec<&HcTerminal> = terms
            .iter()
            .filter(|t| t.state == "live" && split_id(&t.address).0.map(str::to_owned) == machine)
            .collect();
        if let Some(t) = live.iter().find(|t| t.labels.get(LABEL_MEMBER).map(String::as_str) == Some(m.id.as_str())) {
            return Some(t);
        }
        if let Some(r) = m.terminal.as_deref().or(m.hc_name.as_deref()) {
            let local = split_id(r).1;
            if let Some(t) = live.iter().find(|t| split_id(&t.address).1 == local || t.name.as_deref() == Some(local)) {
                return Some(t);
            }
        }
        let space = split_id(m.space.as_deref()?).1;
        live.into_iter().find(|t| t.labels.get("herdr.space").map(String::as_str) == Some(space))
    }

    /// member → status word of its live terminal, for every live agent.
    pub fn status_map(&self, terms: &[HcTerminal]) -> BTreeMap<String, String> {
        self.members
            .iter()
            .filter(|m| m.is_agent() && m.is_live())
            .filter_map(|m| Some((m.id.clone(), self.member_terminal(&m.id, terms)?.status.as_ref()?.state.clone())))
            .collect()
    }

    /// The member whose terminal this is (label first, then binding).
    pub fn member_of_terminal(&self, address: &str, terms: &[HcTerminal]) -> Option<&str> {
        if let Some(l) = terms.iter().find(|t| t.address == address).and_then(|t| t.labels.get(LABEL_MEMBER)) {
            if let Some(m) = self.member(l) {
                return Some(m.id.as_str());
            }
        }
        self.members.iter().find(|m| self.member_terminal(&m.id, terms).is_some_and(|t| t.address == address)).map(|m| m.id.as_str())
    }
}

/// State buckets a rollup counts, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bucket {
    Working,
    Blocked,
    Idle,
    Leave,
    Starting,
    Offline,
    Failed,
    Staged,
}

impl Bucket {
    pub const ALL: [Bucket; 8] = [Bucket::Working, Bucket::Blocked, Bucket::Idle, Bucket::Leave, Bucket::Starting, Bucket::Offline, Bucket::Failed, Bucket::Staged];
    pub fn name(self) -> &'static str {
        ["working", "blocked", "idle", "leave", "starting", "offline", "failed", "staged"][self as usize]
    }
}

/// A member's bucket: its store state, refined by the terminal status hc observed.
pub fn bucket_of(m: Option<&Member>, status: Option<&str>) -> Bucket {
    let s = m.map(|m| m.state.as_str());
    match s {
        Some("staged") => Bucket::Staged,
        Some("on_leave" | "leaving") => Bucket::Leave,
        _ if s == Some("needs_you") || status == Some("blocked") => Bucket::Blocked,
        Some("pending" | "starting" | "returning") => Bucket::Starting,
        Some("offline") => Bucket::Offline,
        Some("failed") => Bucket::Failed,
        _ if status == Some("working") => Bucket::Working,
        _ => Bucket::Idle,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rollup {
    pub teams: Vec<String>,
    /// Agent seats.
    pub seats: u32,
    pub stations: u32,
    pub counts: BTreeMap<Bucket, u32>,
    pub members: Vec<String>,
}

impl Rollup {
    pub fn count(&self, b: Bucket) -> u32 {
        self.counts.get(&b).copied().unwrap_or(0)
    }
}

impl TeamsDoc {
    /// Seats and state counts over a set of teams.
    pub fn rollup(&self, teams: &[&str], status: &BTreeMap<String, String>) -> Rollup {
        let mut r = Rollup { teams: teams.iter().map(|t| t.to_string()).collect(), ..Default::default() };
        for t in teams {
            for id in self.members_of(t, None) {
                let m = self.member(id).unwrap();
                if m.is_agent() {
                    r.seats += 1;
                    r.members.push(id.into());
                    *r.counts.entry(bucket_of(Some(m), status.get(id).map(String::as_str))).or_default() += 1;
                } else {
                    r.stations += 1;
                }
            }
        }
        r
    }
}
