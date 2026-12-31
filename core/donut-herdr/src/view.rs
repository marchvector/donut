//! The phone's picture of a herdr host: herdr-app's spaces, tabs and panes from the doc(s),
//! joined to hc's live terminals, and the agents list with helpers and status roll-up. A port of
//! nest-side's `spaces.js` / `agents.js` / `nest.js` and sheet-tabs / sheet-pane, minus anything
//! that changes the layout.
//!
//! Joins: a pane's leaf names its terminal; a terminal no leaf names yet is placed by its
//! `herdr.space` / `herdr.tab` labels (that machine's own ids: `lab/t5` labelled `sp1` is in space
//! `lab/sp1`). A label naming a tab the doc doesn't have yet (a tab just started from the phone,
//! before herdr-app adopts it) shows as a pending tab in its space.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use donut_hc::HcTerminal;

use crate::doc::{bare, is_id, machine_of, on, Doc, Space, MAX_NAME};
use crate::git::{normal_dir, tail, GitInfo};
use crate::nest::NestFile;
use crate::prefs::Prefs;

/// The label herdr-app joins a terminal to its space by.
pub const SPACE_LABEL: &str = "herdr.space";
/// The label herdr-app joins a terminal to its tab by.
pub const TAB_LABEL: &str = "herdr.tab";
/// Pinned on any herdr client (`terminal.pin`); a label, not layout structure.
pub const PINNED_LABEL: &str = "herdr.pinned";
/// nest-side's manual nesting of one agent under another: `<parent>@<parent's created_ms>`.
pub const NEST_LABEL: &str = "nest.parent";
/// Helpers listed under one agent (deeper families are cut).
pub const MAX_HELPERS: usize = 200;

/// herdr-app's status words, least urgent first (so `max` is the most urgent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    Idle,
    Working,
    /// Finished while nobody looked.
    Done,
    /// Needs you (hc's `error` reads as this too).
    Blocked,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Done => "done",
            Status::Blocked => "blocked",
        }
    }

    /// A helper's done is idle for its agent's roll-up (nest-side).
    fn settled(self) -> Status {
        if self == Status::Done {
            Status::Idle
        } else {
            self
        }
    }
}

/// A live terminal's status: its program's word, or idle for an agent that never said one.
/// None for a terminal that isn't live or isn't an agent with nothing to say.
pub fn terminal_status(t: &HcTerminal) -> Option<Status> {
    if t.state != "live" {
        return None;
    }
    match t.status.as_ref().map(|s| s.state.as_str()) {
        Some("blocked" | "error") => Some(Status::Blocked),
        Some("done") => Some(Status::Done),
        Some("working") => Some(Status::Working),
        Some(_) => Some(Status::Idle),
        None => t.is_agent().then_some(Status::Idle),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabsMode {
    /// A space's tab count opens and closes its list.
    Click,
    /// Every space with several tabs lists them.
    Always,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Needs you, done, working, idle; then the most recent change.
    Priority,
    /// Grouped by space, in the layout's order.
    Space,
}

/// The modules' settings that shape the view (docs/MODULES.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub tabs: TabsMode,
    pub split_panes: bool,
    pub sort: Sort,
    pub helpers_folded: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { tabs: TabsMode::Click, split_panes: true, sort: Sort::Priority, helpers_folded: false }
    }
}

impl Settings {
    /// From the modules' stored values (`space_tabs`, `split_panes`, `sort`, `helpers`); anything
    /// unknown is the default.
    pub fn from_values(space_tabs: &str, split_panes: &str, sort: &str, helpers: &str) -> Settings {
        Settings {
            tabs: match space_tabs {
                "always" => TabsMode::Always,
                "off" => TabsMode::Off,
                _ => TabsMode::Click,
            },
            split_panes: split_panes != "false",
            sort: if sort == "space" { Sort::Space } else { Sort::Priority },
            helpers_folded: helpers == "folded",
        }
    }
}

/// What the view is built from.
pub struct World<'a> {
    /// The host's doc first, then other machines' (by name).
    pub docs: &'a [Doc],
    /// hc's terminal table, by address.
    pub terminals: &'a BTreeMap<String, HcTerminal>,
    /// (machine, or "" for the host; folder) → its git info.
    pub git: &'a BTreeMap<(String, String), GitInfo>,
    /// machine (or "") → its ~/.herdr-nest.json.
    pub nest: &'a BTreeMap<String, NestFile>,
    /// The host's hc core id (`=core:<id>/t3` labels name it).
    pub core_id: &'a str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneRow {
    pub id: String,
    pub terminal: Option<String>,
    pub label: String,
    pub status: Option<Status>,
    pub cwd: Option<String>,
    /// The cwd's last folder.
    pub folder: Option<String>,
    pub is_agent: bool,
    /// A mod pane's mod.
    pub module: Option<String>,
    /// The selected pane of its tab.
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabRow {
    pub id: String,
    /// Its position in the space, from 1.
    pub index: u32,
    pub label: String,
    pub named: bool,
    /// The most urgent status in it.
    pub status: Option<Status>,
    pub panes: Vec<PaneRow>,
    /// List its panes under it (split and `split_panes` on).
    pub panes_listed: bool,
    pub active: bool,
    /// Started (labelled) but not in herdr-app's doc yet.
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpaceRow {
    pub id: String,
    pub name: String,
    /// The mark: the name's first letter (or leading emoji).
    pub letter: String,
    pub color: Option<String>,
    pub folder: Option<String>,
    pub machine: Option<String>,
    /// Nesting depth (~/.herdr-nest.json).
    pub depth: u32,
    /// Spaces nested under it (all levels).
    pub kids: u32,
    /// Its nested spaces are folded away.
    pub folded: bool,
    pub status: Option<Status>,
    pub git: Option<GitInfo>,
    /// What the row says after the name ("repo · branch"), only where unusual.
    pub git_tail: Option<String>,
    pub tabs: Vec<TabRow>,
    /// Its tabs are listed under it (`space_tabs`).
    pub tabs_listed: bool,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Agent,
    /// An agent nested under another (nest.parent label).
    Nested,
    /// A terminal an agent started (hc's `parent`).
    Helper,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentEntry {
    pub address: String,
    pub kind: EntryKind,
    pub depth: u32,
    pub title: String,
    pub detail: Option<String>,
    /// The hc machine of a remote agent.
    pub machine: Option<String>,
    pub space_id: Option<String>,
    pub space_name: Option<String>,
    pub tab_id: Option<String>,
    pub pane_id: Option<String>,
    /// Its own status.
    pub status: Status,
    /// What its row shows: with its helpers and nested agents rolled up.
    pub shown: Status,
    /// When its status last changed (ms since the epoch).
    pub since_ms: Option<u64>,
    pub pinned: bool,
    /// Helpers and nested agents under it.
    pub helper_count: u32,
    /// The most urgent of them.
    pub helper_status: Option<Status>,
    /// They are folded away.
    pub folded: bool,
    /// They can't be folded: one needs you.
    pub forced: bool,
    pub is_agent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentGroup {
    /// `pinned`, `status:blocked`…, or `space:<id>`.
    pub id: String,
    pub title: String,
    pub state: Option<Status>,
    pub entries: Vec<AgentEntry>,
    /// Agents at the top of the group (not counting helpers).
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct AgentsView {
    pub groups: Vec<AgentGroup>,
    /// Agents listed at the top level.
    pub agents: u32,
    /// Of those, the ones that need you (rolled up).
    pub need_you: u32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    /// Spaces in order, nested ones under their parent; folded-away ones left out.
    pub spaces: Vec<SpaceRow>,
    pub agents: AgentsView,
    pub active_space: Option<String>,
    pub active_tab: Option<String>,
    pub active_pane: Option<String>,
    /// The active space's tabs (the tab strip).
    pub strip: Vec<TabRow>,
    /// The active tab's panes (the pane switcher).
    pub panes: Vec<PaneRow>,
    pub zoomed: bool,
    /// The focused terminal (phone-local), for Files, Changes and Account: the agent the person
    /// picked while it is there, else the selected pane's terminal once anything was picked.
    pub focused: Option<String>,
    /// Doc entries that couldn't be used.
    pub skipped: u32,
}

/// Where a terminal is: space index, tab index (None: a pending tab), pane index.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    space: usize,
    tab: Option<usize>,
    pending: Option<String>,
    pane: Option<usize>,
}

/// A label's id on the terminal's machine.
fn labelled(t: &HcTerminal, key: &str) -> Option<String> {
    let v = t.labels.get(key).filter(|v| is_id(v))?;
    Some(on(machine_of(&t.address), v))
}

/// Host text that starts with a status glyph or decoration: from its first letter, digit or
/// opening bracket on (as nest-side's `clean`).
fn clean_title(s: &str) -> String {
    let s = donut_hc::shown(s, MAX_NAME);
    let s = s.trim_start_matches(|c: char| !(c.is_alphanumeric() || "([{\"'“‘~/".contains(c)));
    s.strip_prefix("[ ! ] ").or_else(|| s.strip_prefix("[ . ] ")).unwrap_or(s).trim().to_owned()
}

/// A title that says something: not the address, a path or user@host.
fn telling(title: &str, t: &HcTerminal) -> bool {
    !title.is_empty() && title != t.address && title != bare(&t.address) && !title.starts_with(['/', '~']) && !title.contains('@')
}

/// What a terminal is called: its name, a telling title, its folder, or its address.
pub fn terminal_label(t: &HcTerminal) -> String {
    if let Some(n) = t.name.as_deref().map(|n| donut_hc::shown(n, MAX_NAME)).filter(|n| !n.trim().is_empty()) {
        return n.trim().to_owned();
    }
    if let Some(title) = t.title.as_deref().map(clean_title).filter(|x| telling(x, t)) {
        return title;
    }
    t.display_name()
}

fn leaf(path: &str) -> Option<String> {
    let l = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let l = donut_hc::shown(l, MAX_NAME);
    (!l.is_empty()).then_some(l)
}

/// The first letter (or leading emoji) of a name, for the space's mark.
fn letter(name: &str) -> String {
    name.chars().find(|c| !c.is_whitespace()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// `ms` as an age: `<1m`, `5m`, `3h`, `2d` (nest-side's).
pub fn age(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => "<1m".into(),
        1..=59 => format!("{minutes}m"),
        _ if minutes / 60 < 24 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 60 / 24),
    }
}

/// A fresh tab id for a tab started from the phone (`tb` and 32 hex digits, like herdr-app's).
pub fn new_tab_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut out = String::from("tb");
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(N.fetch_add(1, Ordering::Relaxed));
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// Manual agent nesting: child address → parent address, for live terminals whose label still
/// names a live parent (and its created_ms, when both say one), without loops (nest.js).
pub fn agent_parents(terminals: &BTreeMap<String, HcTerminal>, core_id: &str) -> BTreeMap<String, String> {
    let live: BTreeMap<&str, &HcTerminal> = terminals.values().filter(|t| t.state == "live").map(|t| (t.address.as_str(), t)).collect();
    let mut out = BTreeMap::new();
    for t in live.values() {
        let Some(value) = t.labels.get(NEST_LABEL).filter(|v| !v.is_empty() && v.len() <= 256) else { continue };
        let (who, created) = match value.rfind('@') {
            Some(at) if at > 0 => (&value[..at], value[at + 1..].parse::<u64>().ok()),
            _ => (value.as_str(), None),
        };
        let address = if let Some(rest) = who.strip_prefix("=core:") {
            // This core's id names the host; another core's can't be mapped to a machine here.
            match rest.split_once('/') {
                Some((id, a)) if !core_id.is_empty() && id == core_id => a.to_owned(),
                _ => continue,
            }
        } else if let Some(a) = who.strip_prefix('=') {
            a.to_owned()
        } else {
            on(machine_of(&t.address), who)
        };
        if address == t.address || !donut_hc::is_address(&address) {
            continue;
        }
        let Some(parent) = live.get(address.as_str()) else { continue };
        if let (Some(want), Some(have)) = (created, parent.created_ms) {
            if want != have {
                continue;
            }
        }
        out.insert(t.address.clone(), address);
    }
    let loops: Vec<String> = out
        .keys()
        .filter(|id| {
            let mut seen = HashSet::from([id.as_str()]);
            let mut at = out.get(id.as_str());
            while let Some(p) = at {
                if !seen.insert(p.as_str()) {
                    return true;
                }
                at = out.get(p.as_str());
            }
            false
        })
        .cloned()
        .collect();
    for id in loops {
        out.remove(&id);
    }
    out
}

/// A helper's parent as an address on the helper's machine (hc names it bare: `t3`).
fn parent_of(t: &HcTerminal) -> Option<String> {
    let p = t.parent.as_deref()?;
    Some(if p.contains('/') { p.to_owned() } else { on(machine_of(&t.address), p) })
}

/// Every folder the view wants git info for, by machine ("" for the host): each space's location.
pub fn git_locations(w: &World) -> BTreeMap<String, Vec<String>> {
    let spaces: Vec<&Space> = w.docs.iter().flat_map(|d| &d.spaces).collect();
    let places = place_terminals(&spaces, w.terminals);
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, s) in spaces.iter().enumerate() {
        if let Some(dir) = location(i, s, &places, w) {
            let v = out.entry(s.machine.clone().unwrap_or_default()).or_default();
            if !v.contains(&dir) {
                v.push(dir);
            }
        }
    }
    out
}

fn place_terminals(spaces: &[&Space], terminals: &BTreeMap<String, HcTerminal>) -> HashMap<String, Place> {
    let mut places = HashMap::new();
    for (si, s) in spaces.iter().enumerate() {
        for (ti, tab) in s.tabs.iter().enumerate() {
            for (pi, p) in tab.root.panes().into_iter().enumerate() {
                if let Some(t) = &p.terminal {
                    places.entry(t.clone()).or_insert(Place { space: si, tab: Some(ti), pending: None, pane: Some(pi) });
                }
            }
        }
    }
    let index: HashMap<&str, usize> = spaces.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let unplaced: Vec<&HcTerminal> = terminals.values().filter(|t| t.state == "live" && !places.contains_key(&t.address)).collect();
    for t in unplaced {
        let Some(si) = labelled(t, SPACE_LABEL).and_then(|s| index.get(s.as_str()).copied()) else { continue };
        let tab = labelled(t, TAB_LABEL);
        let ti = tab.as_ref().and_then(|id| spaces[si].tabs.iter().position(|x| &x.id == id));
        let pending = if ti.is_none() { tab } else { None };
        places.insert(t.address.clone(), Place { space: si, tab: ti, pending, pane: None });
    }
    places
}

/// A space's folder for git: its chosen tab's first terminal's cwd (~/.herdr-nest.json's
/// `represent`), else its first terminal's, else its own folder.
fn location(si: usize, s: &Space, places: &HashMap<String, Place>, w: &World) -> Option<String> {
    let machine = s.machine.clone().unwrap_or_default();
    let rep = w.nest.get(&machine).and_then(|n| n.represent.get(bare(&s.id))).map(|t| on(s.machine.as_deref(), t));
    let cwd_in = |tab: Option<&String>| -> Option<String> {
        s.tabs
            .iter()
            .filter(|t| tab.is_none_or(|id| &t.id == id))
            .flat_map(|t| t.root.panes())
            .filter_map(|p| p.terminal.as_ref())
            .filter_map(|a| w.terminals.get(a))
            .filter(|t| t.state == "live")
            .find_map(|t| t.cwd.as_deref().and_then(normal_dir))
    };
    rep.as_ref()
        .and_then(|r| cwd_in(Some(r)))
        .or_else(|| cwd_in(None))
        .or_else(|| {
            // Terminals placed by label only (a pending tab) count too.
            w.terminals.values().filter(|t| places.get(&t.address).is_some_and(|p| p.space == si)).find_map(|t| t.cwd.as_deref().and_then(normal_dir))
        })
        .or_else(|| s.folder.as_deref().and_then(normal_dir))
}

fn pane_row(id: String, terminal: Option<&String>, module: Option<&String>, w: &World) -> PaneRow {
    let t = terminal.and_then(|a| w.terminals.get(a));
    PaneRow {
        id,
        terminal: terminal.cloned(),
        label: match (t, module) {
            (Some(t), _) => terminal_label(t),
            (None, Some(m)) => m.clone(),
            (None, None) => terminal.map(|a| bare(a).to_owned()).unwrap_or_else(|| "pane".into()),
        },
        status: t.and_then(terminal_status),
        cwd: t.and_then(|t| t.cwd.as_deref()).map(|c| donut_hc::shown(c, 1024)),
        folder: t.and_then(|t| t.cwd.as_deref()).and_then(leaf),
        is_agent: t.is_some_and(|t| t.is_agent() && t.state == "live"),
        module: module.cloned(),
        active: false,
    }
}

/// A tab's label (sheet-tabs): the name someone gave it, else its lead terminal's telling title or
/// program, else "Terminal".
fn tab_label(name: Option<&String>, panes: &[PaneRow], w: &World) -> String {
    if let Some(n) = name {
        return n.clone();
    }
    let lead = panes.iter().find(|p| p.is_agent).or_else(|| panes.iter().find(|p| p.terminal.is_some()));
    let Some(t) = lead.and_then(|p| p.terminal.as_ref()).and_then(|a| w.terminals.get(a)) else {
        return lead.map(|p| p.label.clone()).unwrap_or_else(|| "Terminal".into());
    };
    if let Some(title) = t.title.as_deref().map(clean_title).filter(|x| telling(x, t)) {
        return title;
    }
    t.name.as_deref().map(|n| donut_hc::shown(n, MAX_NAME)).filter(|n| !n.is_empty())
        .or_else(|| t.foreground.as_deref().map(|f| donut_hc::shown(f, MAX_NAME)))
        .unwrap_or_else(|| "Terminal".into())
}

/// Build the view. Colours are given to new spaces in `prefs` (and the gone ones forgotten when
/// `complete`: every doc read and the table loaded), so the caller saves `prefs` when this
/// returns true.
pub fn build(w: &World, settings: Settings, prefs: &mut Prefs, complete: bool) -> (View, bool) {
    let spaces: Vec<&Space> = w.docs.iter().flat_map(|d| &d.spaces).collect();
    let places = place_terminals(&spaces, w.terminals);

    // Pending tabs: labelled terminals whose tab the doc doesn't have yet, by space.
    let mut pending: BTreeMap<usize, Vec<(String, Vec<String>)>> = BTreeMap::new();
    for (a, p) in places.iter().filter(|(_, p)| p.pending.is_some()) {
        let list = pending.entry(p.space).or_default();
        let id = p.pending.clone().unwrap();
        match list.iter_mut().find(|(t, _)| *t == id) {
            Some((_, v)) => v.push(a.clone()),
            None => list.push((id, vec![a.clone()])),
        }
    }
    for list in pending.values_mut() {
        list.sort();
        list.iter_mut().for_each(|(_, v)| v.sort());
    }

    let mut changed = false;
    let ids: Vec<String> = spaces.iter().map(|s| s.id.clone()).collect();
    if prefs.assign_colors(&ids, complete) {
        changed = true;
    }
    if complete {
        let space_ids: BTreeSet<String> = ids.iter().cloned().collect();
        let live: BTreeSet<String> = w.terminals.values().filter(|t| t.state == "live").map(|t| t.address.clone()).collect();
        if !w.terminals.is_empty() && prefs.prune(&space_ids, &live) {
            changed = true;
        }
    }

    // Selection (phone-local): the chosen space, its chosen tab and that tab's chosen pane, else
    // the first of each. A chosen space folded away under another is shown by the outermost
    // folded space above it, so Tabs and Panes never point at a space the list doesn't draw.
    let parents = nest_parents(&spaces, w);
    let active_space = prefs
        .space
        .as_ref()
        .and_then(|s| ids.iter().position(|x| x == s))
        .map(|i| {
            let mut shown = i;
            let mut at = i;
            while let Some(&p) = parents.get(&at) {
                if prefs.space_folds.contains(&ids[p]) {
                    shown = p;
                }
                at = p;
            }
            ids[shown].clone()
        })
        .or_else(|| ids.first().cloned());

    let mut rows: Vec<SpaceRow> = Vec::new();
    for (si, s) in spaces.iter().enumerate() {
        let mut tabs: Vec<TabRow> = s
            .tabs
            .iter()
            .enumerate()
            .map(|(ti, t)| {
                let panes: Vec<PaneRow> = t.root.panes().into_iter().map(|p| pane_row(p.id.clone(), p.terminal.as_ref(), p.module.as_ref(), w)).collect();
                TabRow {
                    id: t.id.clone(),
                    index: ti as u32 + 1,
                    label: tab_label(t.name.as_ref(), &panes, w),
                    named: t.name.is_some(),
                    status: panes.iter().filter_map(|p| p.status).max(),
                    panes_listed: settings.split_panes && panes.len() > 1,
                    panes,
                    active: false,
                    pending: false,
                }
            })
            .collect();
        for (id, addresses) in pending.get(&si).map(Vec::as_slice).unwrap_or_default() {
            let panes: Vec<PaneRow> = addresses.iter().map(|a| pane_row(format!("pending-{}", bare(a)), Some(a), None, w)).collect();
            tabs.push(TabRow {
                id: id.clone(),
                index: tabs.len() as u32 + 1,
                label: tab_label(None, &panes, w),
                named: false,
                status: panes.iter().filter_map(|p| p.status).max(),
                panes_listed: settings.split_panes && panes.len() > 1,
                panes,
                active: false,
                pending: true,
            });
        }
        let is_active = active_space.as_deref() == Some(s.id.as_str());
        if is_active {
            let tab = prefs.tab.get(&s.id).filter(|t| tabs.iter().any(|x| &x.id == *t)).cloned().or_else(|| tabs.first().map(|t| t.id.clone()));
            for t in &mut tabs {
                t.active = tab.as_deref() == Some(t.id.as_str());
            }
        }
        for t in &mut tabs {
            if !t.active {
                continue;
            }
            let pane = prefs
                .pane
                .get(&t.id)
                .filter(|p| t.panes.iter().any(|x| &x.id == *p))
                .cloned()
                .or_else(|| t.panes.iter().find(|p| p.terminal.is_some()).or(t.panes.first()).map(|p| p.id.clone()));
            for p in &mut t.panes {
                p.active = pane.as_deref() == Some(p.id.as_str());
            }
        }
        let loc = location(si, s, &places, w);
        let git = loc.and_then(|d| w.git.get(&(s.machine.clone().unwrap_or_default(), d)).cloned());
        let name = s
            .name
            .clone()
            .or_else(|| git.as_ref().map(|g| g.repo.clone()))
            .or_else(|| s.folder.as_deref().filter(|f| f.trim_end_matches('/') == "~").map(|_| "~".to_owned()))
            .or_else(|| s.folder.as_deref().and_then(leaf))
            .unwrap_or_else(|| format!("Space {}", si + 1));
        let tabs_listed = match settings.tabs {
            TabsMode::Always => tabs.len() > 1,
            TabsMode::Click => prefs.tabs_open.contains(&s.id),
            TabsMode::Off => false,
        };
        rows.push(SpaceRow {
            id: s.id.clone(),
            letter: letter(&name),
            git_tail: git.as_ref().and_then(|g| tail(g, &name)),
            name,
            color: prefs.colors.get(&s.id).cloned(),
            folder: s.folder.clone(),
            machine: s.machine.clone(),
            depth: 0,
            kids: 0,
            folded: false,
            status: tabs.iter().filter_map(|t| t.status).max(),
            git,
            tabs,
            tabs_listed,
            active: is_active,
        });
    }

    let (strip, panes, active_tab, active_pane) = match rows.iter().find(|r| r.active) {
        Some(r) => {
            let tab = r.tabs.iter().find(|t| t.active);
            let panes = tab.map(|t| t.panes.clone()).unwrap_or_default();
            let pane = panes.iter().find(|p| p.active).map(|p| p.id.clone());
            (r.tabs.clone(), panes, tab.map(|t| t.id.clone()), pane)
        }
        None => (vec![], vec![], None, None),
    };

    let focused = prefs.focus.clone().filter(|a| w.terminals.contains_key(a)).or_else(|| {
        if prefs.follow {
            panes.iter().find(|p| p.active).and_then(|p| p.terminal.clone())
        } else {
            None
        }
    });
    let agents = agents_view(w, &rows, &places, settings, prefs);
    let ordered = nest_spaces(rows, &parents, prefs);
    let view = View {
        spaces: ordered,
        agents,
        active_space,
        active_tab,
        active_pane,
        strip,
        panes,
        zoomed: prefs.zoomed,
        focused,
        skipped: w.docs.iter().map(|d| d.skipped as u32).sum(),
    };
    (view, changed)
}

/// Space nesting from ~/.herdr-nest.json: child index → parent index (same machine only, links in
/// loops dropped).
fn nest_parents(spaces: &[&Space], w: &World) -> HashMap<usize, usize> {
    let index: HashMap<&str, usize> = spaces.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let mut parent: HashMap<usize, usize> = HashMap::new();
    for (i, s) in spaces.iter().enumerate() {
        let machine = s.machine.clone().unwrap_or_default();
        let Some(p) = w.nest.get(&machine).and_then(|n| n.spaces.get(bare(&s.id))) else { continue };
        let pid = on(s.machine.as_deref(), p);
        if let Some(&pi) = index.get(pid.as_str()) {
            if pi != i && spaces[pi].machine == s.machine {
                parent.insert(i, pi);
            }
        }
    }
    // Drop links in loops.
    let looped: Vec<usize> = parent
        .keys()
        .copied()
        .filter(|&i| {
            let mut seen = HashSet::from([i]);
            let mut at = parent.get(&i);
            while let Some(&p) = at {
                if !seen.insert(p) {
                    return true;
                }
                at = parent.get(&p);
            }
            false
        })
        .collect();
    for i in looped {
        parent.remove(&i);
    }
    parent
}

/// Spaces nested under their parent ([`nest_parents`]), in the layout's order; the descendants of
/// a folded space left out.
fn nest_spaces(rows: Vec<SpaceRow>, parent: &HashMap<usize, usize>, prefs: &Prefs) -> Vec<SpaceRow> {
    let mut children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (&c, &p) in parent {
        children.entry(p).or_default().push(c);
    }
    children.values_mut().for_each(|v| v.sort());
    fn count(i: usize, children: &BTreeMap<usize, Vec<usize>>) -> u32 {
        children.get(&i).map_or(0, |v| v.iter().map(|&c| 1 + count(c, children)).sum())
    }
    let mut slots: Vec<Option<SpaceRow>> = rows.into_iter().map(Some).collect();
    let mut out = Vec::new();
    fn visit(i: usize, depth: u32, slots: &mut [Option<SpaceRow>], children: &BTreeMap<usize, Vec<usize>>, prefs: &Prefs, out: &mut Vec<SpaceRow>) {
        let Some(mut r) = slots[i].take() else { return };
        r.depth = depth;
        r.kids = count(i, children);
        r.folded = r.kids > 0 && prefs.space_folds.contains(&r.id);
        let folded = r.folded;
        out.push(r);
        for &c in children.get(&i).map(Vec::as_slice).unwrap_or_default() {
            if folded {
                // Taken so it isn't drawn at the top level either.
                fn drop(i: usize, slots: &mut [Option<SpaceRow>], children: &BTreeMap<usize, Vec<usize>>) {
                    slots[i] = None;
                    for &c in children.get(&i).map(Vec::as_slice).unwrap_or_default() {
                        drop(c, slots, children);
                    }
                }
                drop(c, slots, children);
            } else {
                visit(c, depth + 1, slots, children, prefs, out);
            }
        }
    }
    for i in 0..slots.len() {
        if !parent.contains_key(&i) {
            visit(i, 0, &mut slots, &children, prefs, &mut out);
        }
    }
    out
}

struct Agent<'a> {
    t: &'a HcTerminal,
    status: Status,
    since: Option<u64>,
    pinned: bool,
    order: (usize, usize, usize),
}

struct Helper<'a> {
    t: &'a HcTerminal,
    status: Status,
    depth: u32,
}

fn agents_view(w: &World, rows: &[SpaceRow], places: &HashMap<String, Place>, settings: Settings, prefs: &Prefs) -> AgentsView {
    let mut list: Vec<Agent> = w
        .terminals
        .values()
        .filter(|t| t.state == "live" && t.is_agent())
        .map(|t| {
            let p = places.get(&t.address);
            Agent {
                t,
                status: terminal_status(t).unwrap_or(Status::Idle),
                since: t.status_ms.or(t.created_ms),
                pinned: t.labels.get(PINNED_LABEL).is_some_and(|v| !v.is_empty()),
                order: p.map_or((usize::MAX, 0, 0), |p| (p.space, p.tab.unwrap_or(usize::MAX - 1), p.pane.unwrap_or(usize::MAX))),
            }
        })
        .collect();
    // herdr-app's order: space, tab, pane; agents in no space last.
    list.sort_by(|a, b| a.order.cmp(&b.order).then(a.t.address.cmp(&b.t.address)));
    let by_address: HashMap<&str, usize> = list.iter().enumerate().map(|(i, a)| (a.t.address.as_str(), i)).collect();

    // Manual nesting, only between agents listed here.
    let manual: BTreeMap<String, String> =
        agent_parents(w.terminals, w.core_id).into_iter().filter(|(c, p)| by_address.contains_key(c.as_str()) && by_address.contains_key(p.as_str())).collect();
    let mut manual_kids: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, a) in list.iter().enumerate() {
        if let Some(p) = manual.get(&a.t.address) {
            manual_kids.entry(p.as_str()).or_default().push(i);
        }
    }

    // Helpers: hc's `parent`; one nested by hand elsewhere shows there instead.
    let mut families: HashMap<String, Vec<&HcTerminal>> = HashMap::new();
    for t in w.terminals.values().filter(|t| t.state == "live" && !manual.contains_key(&t.address)) {
        if let Some(p) = parent_of(t) {
            if p != t.address {
                families.entry(p).or_default().push(t);
            }
        }
    }
    let listed: HashMap<&str, Status> = list.iter().map(|a| (a.t.address.as_str(), a.status)).collect();
    fn tree<'a>(parent: &str, depth: u32, families: &HashMap<String, Vec<&'a HcTerminal>>, listed: &HashMap<&str, Status>, seen: &mut HashSet<String>, out: &mut Vec<Helper<'a>>) {
        for k in families.get(parent).map(Vec::as_slice).unwrap_or_default() {
            if out.len() >= MAX_HELPERS || !seen.insert(k.address.clone()) {
                continue;
            }
            let status = listed.get(k.address.as_str()).copied().unwrap_or_else(|| terminal_status(k).map_or(Status::Idle, Status::settled));
            out.push(Helper { t: k, status, depth });
            tree(&k.address, depth + 1, families, listed, seen, out);
        }
    }
    let helpers: Vec<Vec<Helper>> = list
        .iter()
        .map(|a| {
            let mut out = Vec::new();
            let mut seen = HashSet::from([a.t.address.clone()]);
            tree(&a.t.address, 0, &families, &listed, &mut seen, &mut out);
            out
        })
        .collect();
    let mut nested: HashSet<&str> = helpers.iter().flatten().map(|h| h.t.address.as_str()).collect();
    nested.extend(manual.keys().map(String::as_str));

    // Roll-up: an agent's own state, its helpers' and its nested agents' (the most urgent).
    fn rollup(i: usize, list: &[Agent], helpers: &[Vec<Helper>], kids: &HashMap<&str, Vec<usize>>, memo: &mut HashMap<usize, Status>, seen: &mut HashSet<usize>) -> Status {
        if let Some(s) = memo.get(&i) {
            return *s;
        }
        seen.insert(i);
        let mut top = list[i].status;
        for h in &helpers[i] {
            top = top.max(h.status.settled());
        }
        for &c in kids.get(list[i].t.address.as_str()).map(Vec::as_slice).unwrap_or_default() {
            if !seen.contains(&c) {
                top = top.max(rollup(c, list, helpers, kids, memo, seen));
            }
        }
        memo.insert(i, top);
        top
    }
    let mut memo = HashMap::new();
    let states: Vec<Status> = (0..list.len()).map(|i| rollup(i, &list, &helpers, &manual_kids, &mut memo, &mut HashSet::new())).collect();

    let mut top: Vec<usize> = (0..list.len()).filter(|&i| list[i].pinned || !nested.contains(list[i].t.address.as_str())).collect();
    if settings.sort == Sort::Priority {
        top.sort_by(|&a, &b| states[b].cmp(&states[a]).then(list[b].since.cmp(&list[a].since)).then(list[a].t.address.cmp(&list[b].t.address)));
    }
    let (pinned, rest): (Vec<usize>, Vec<usize>) = top.iter().partition(|&&i| list[i].pinned);

    let space_name = |i: usize| -> Option<&SpaceRow> { places.get(&list[i].t.address).and_then(|p| rows.get(p.space)) };
    let tab_of = |i: usize| -> Option<&TabRow> {
        let p = places.get(&list[i].t.address)?;
        let r = rows.get(p.space)?;
        match (&p.tab, &p.pending) {
            (Some(ti), _) => r.tabs.get(*ti),
            (None, Some(id)) => r.tabs.iter().find(|t| &t.id == id),
            _ => None,
        }
    };

    let entry = |i: usize, kind: EntryKind, depth: u32| -> AgentEntry {
        let a = &list[i];
        let row = space_name(i);
        let tab = tab_of(i);
        let label = terminal_label(a.t);
        let tab_label = tab.map(|t| t.label.clone());
        let (title, detail) = match (row, settings.sort) {
            // Grouped by space: the header names the space; the row says which tab.
            (Some(_), Sort::Space) => (tab_label.clone().unwrap_or(label.clone()), None),
            (Some(r), Sort::Priority) => (r.name.clone(), tab_label.filter(|l| *l != r.name)),
            (None, _) => (label, None),
        };
        let pane_id = places.get(&a.t.address).and_then(|p| Some((p, tab?))).and_then(|(p, t)| p.pane.and_then(|pi| t.panes.get(pi)).map(|x| x.id.clone()));
        AgentEntry {
            address: a.t.address.clone(),
            kind,
            depth,
            title,
            detail,
            machine: machine_of(&a.t.address).map(str::to_owned),
            space_id: row.map(|r| r.id.clone()),
            space_name: row.map(|r| r.name.clone()),
            tab_id: tab.map(|t| t.id.clone()),
            pane_id,
            status: a.status,
            shown: states[i],
            since_ms: a.since,
            pinned: a.pinned,
            helper_count: 0,
            helper_status: None,
            folded: false,
            forced: false,
            is_agent: true,
        }
    };

    #[allow(clippy::too_many_arguments)]
    fn draw(
        i: usize,
        depth: u32,
        kind: EntryKind,
        seen: &HashSet<usize>,
        list: &[Agent],
        helpers: &[Vec<Helper>],
        kids: &HashMap<&str, Vec<usize>>,
        states: &[Status],
        settings: Settings,
        prefs: &Prefs,
        entry: &dyn Fn(usize, EntryKind, u32) -> AgentEntry,
        out: &mut Vec<AgentEntry>,
    ) {
        let mut seen = seen.clone();
        seen.insert(i);
        let hs = &helpers[i];
        let nested_kids: Vec<usize> = kids.get(list[i].t.address.as_str()).map(Vec::as_slice).unwrap_or_default().iter().copied().filter(|c| !seen.contains(c)).collect();
        let forced = hs.iter().any(|h| h.status == Status::Blocked) || nested_kids.iter().any(|&c| states[c] == Status::Blocked);
        let count = hs.len() + nested_kids.len();
        let helper_status = hs.iter().map(|h| h.status).chain(nested_kids.iter().map(|&c| states[c])).max();
        let address = &list[i].t.address;
        // Until the person chooses, the setting decides; a helper that needs you always shows.
        let folded = count > 0 && !forced && prefs.folds.get(address).copied().unwrap_or(!hs.is_empty() && settings.helpers_folded);
        let mut e = entry(i, kind, depth);
        e.helper_count = count as u32;
        e.helper_status = helper_status;
        e.folded = folded;
        e.forced = forced;
        out.push(e);
        if folded {
            return;
        }
        for &c in &nested_kids {
            draw(c, depth + 1, EntryKind::Nested, &seen, list, helpers, kids, states, settings, prefs, entry, out);
        }
        for h in hs {
            out.push(AgentEntry {
                address: h.t.address.clone(),
                kind: EntryKind::Helper,
                depth: depth + 1 + h.depth,
                title: terminal_label(h.t),
                detail: None,
                machine: machine_of(&h.t.address).map(str::to_owned),
                space_id: None,
                space_name: None,
                tab_id: None,
                pane_id: None,
                status: h.status,
                shown: h.status,
                since_ms: h.t.status_ms.or(h.t.created_ms),
                pinned: false,
                helper_count: 0,
                helper_status: None,
                folded: false,
                forced: false,
                is_agent: h.t.is_agent(),
            });
        }
    }

    let mut groups: Vec<AgentGroup> = Vec::new();
    let push = |id: String, title: String, state: Option<Status>, i: usize, groups: &mut Vec<AgentGroup>| {
        if groups.last().is_none_or(|g| g.id != id) {
            groups.push(AgentGroup { id, title, state, entries: vec![], count: 0 });
        }
        let g = groups.last_mut().unwrap();
        g.count += 1;
        draw(i, 0, EntryKind::Agent, &HashSet::new(), &list, &helpers, &manual_kids, &states, settings, prefs, &entry, &mut g.entries);
    };
    for &i in &pinned {
        push("pinned".into(), "Pinned".into(), None, i, &mut groups);
    }
    for &i in &rest {
        let (id, title, state) = match settings.sort {
            Sort::Priority => {
                let s = states[i];
                let title = match s {
                    Status::Blocked => "Needs you",
                    Status::Done => "Done",
                    Status::Working => "Working",
                    Status::Idle => "Idle",
                };
                (format!("status:{}", s.as_str()), title.to_owned(), Some(s))
            }
            Sort::Space => match space_name(i) {
                Some(r) => (format!("space:{}", r.id), r.name.clone(), None),
                None => ("space:".into(), "No space".into(), None),
            },
        };
        push(id, title, state, i, &mut groups);
    }
    AgentsView { agents: top.len() as u32, need_you: top.iter().filter(|&&i| states[i] == Status::Blocked).count() as u32, groups }
}

#[cfg(test)]
mod tests;
