//! herdr-app's layout over FFI (#72 #73): `HcHub.herdr(observer)` starts a `HerdrFeed` that keeps
//! the `herdr-app` doc (the host's live through a docs-only `events.subscribe`; other machines'
//! read with `doc.get {on}` every minute), each machine's ~/.herdr-nest.json and the spaces' git
//! info. `HerdrFeed.view(prefs, settings)` joins them to the hub's terminal table; the app calls it
//! again on `on_herdr_changed` and on the hub's own `on_agents_changed`. Logic: `donut-herdr`.
//!
//! Read-only: nothing here writes the doc. `set_pinned` writes a label; `new_tab` starts a
//! terminal labelled into a space.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use donut_herdr as h;
use donut_ssh::{PtyEvent, Session};
use serde_json::json;

use crate::hub::{HcHub, LineChannel};
use crate::start::StartedAgent;
use crate::{DonutError, RUNTIME};

/// Other machines' docs and the nest files are read this often.
const FULL_EVERY: Duration = Duration::from_secs(60);
/// Without a docs subscription (an older hc), the host's doc is read this often.
const POLL_EVERY: Duration = Duration::from_secs(15);
/// A folder's git info is trusted this long.
const GIT_TTL: Duration = Duration::from_secs(30);
/// hc heartbeats every 15 s; three missed means the docs channel is dead.
const DEAD_AFTER: Duration = Duration::from_secs(45);

#[uniffi::export(with_foreign)]
pub trait HerdrObserver: Send + Sync {
    /// The doc, git info or nesting changed: call `view` again.
    fn on_herdr_changed(&self);
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HerdrStatus {
    Idle,
    Working,
    Done,
    Blocked,
}

impl From<h::Status> for HerdrStatus {
    fn from(s: h::Status) -> Self {
        match s {
            h::Status::Idle => HerdrStatus::Idle,
            h::Status::Working => HerdrStatus::Working,
            h::Status::Done => HerdrStatus::Done,
            h::Status::Blocked => HerdrStatus::Blocked,
        }
    }
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HerdrEntryKind {
    Agent,
    /// Nested under another agent by hand (nest.parent).
    Nested,
    /// Started by the agent above it (hc's parent).
    Helper,
}

/// The modules' settings that shape the view, as stored (docs/MODULES.md).
#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrSettings {
    /// Spaces' `space_tabs`: click, always or off.
    pub space_tabs: String,
    /// Tabs' `split_panes`: "true" or "false".
    pub split_panes: String,
    /// Agents' `sort`: priority or space.
    pub sort: String,
    /// Agents' `helpers`: show or folded.
    pub helpers: String,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrPane {
    pub id: String,
    pub terminal: Option<String>,
    pub label: String,
    pub status: Option<HerdrStatus>,
    pub cwd: Option<String>,
    pub folder: Option<String>,
    pub is_agent: bool,
    pub module: Option<String>,
    pub active: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrTab {
    pub id: String,
    pub index: u32,
    pub label: String,
    pub named: bool,
    pub status: Option<HerdrStatus>,
    pub panes: Vec<HerdrPane>,
    pub panes_listed: bool,
    pub active: bool,
    /// Started from the phone; herdr-app hasn't adopted it yet.
    pub pending: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrGit {
    pub repo: String,
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub linked: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrSpace {
    pub id: String,
    pub name: String,
    pub letter: String,
    /// cyan, yellow, blue, magenta, green or red (phone-local).
    pub color: Option<String>,
    pub folder: Option<String>,
    pub machine: Option<String>,
    pub depth: u32,
    pub kids: u32,
    pub folded: bool,
    pub status: Option<HerdrStatus>,
    pub git: Option<HerdrGit>,
    pub git_tail: Option<String>,
    pub tabs: Vec<HerdrTab>,
    pub tabs_listed: bool,
    pub active: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrAgent {
    pub address: String,
    pub kind: HerdrEntryKind,
    pub depth: u32,
    pub title: String,
    pub detail: Option<String>,
    pub machine: Option<String>,
    pub space_id: Option<String>,
    pub space_name: Option<String>,
    pub tab_id: Option<String>,
    pub pane_id: Option<String>,
    pub status: HerdrStatus,
    /// With its helpers and nested agents rolled up.
    pub shown: HerdrStatus,
    pub since_ms: Option<u64>,
    pub pinned: bool,
    pub helper_count: u32,
    pub helper_status: Option<HerdrStatus>,
    pub folded: bool,
    pub forced: bool,
    pub is_agent: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrAgentGroup {
    pub id: String,
    pub title: String,
    pub state: Option<HerdrStatus>,
    pub entries: Vec<HerdrAgent>,
    pub count: u32,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrView {
    /// The host's doc has been read (or found missing) at least once.
    pub loaded: bool,
    /// Why the doc couldn't be read or used; what was shown before stays.
    pub problem: Option<String>,
    pub spaces: Vec<HerdrSpace>,
    pub groups: Vec<HerdrAgentGroup>,
    /// "Agents N · K need you".
    pub agents: u32,
    pub need_you: u32,
    pub active_space: Option<String>,
    pub active_tab: Option<String>,
    pub active_pane: Option<String>,
    /// The active space's tabs.
    pub strip: Vec<HerdrTab>,
    /// The active tab's panes.
    pub panes: Vec<HerdrPane>,
    pub zoomed: bool,
    /// The focused terminal (phone-local): the agent picked in Agents while it is there, else the
    /// selected pane's terminal once a space, tab, pane or agent was picked; none before. Files and
    /// Changes follow its folder and Account's `session` card its session.
    pub focused: Option<String>,
    pub skipped: u32,
    /// The prefs changed while building (new spaces got colours): save `prefs.json()`.
    pub prefs_changed: bool,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HerdrNewTab {
    /// The new tab, as the view names it (select it with `prefs.select_tab`).
    pub tab_id: String,
    pub space_id: String,
    pub started: StartedAgent,
}

fn pane(p: h::view::PaneRow) -> HerdrPane {
    HerdrPane {
        id: p.id,
        terminal: p.terminal,
        label: p.label,
        status: p.status.map(Into::into),
        cwd: p.cwd,
        folder: p.folder,
        is_agent: p.is_agent,
        module: p.module,
        active: p.active,
    }
}

fn tab(t: h::view::TabRow) -> HerdrTab {
    HerdrTab {
        id: t.id,
        index: t.index,
        label: t.label,
        named: t.named,
        status: t.status.map(Into::into),
        panes: t.panes.into_iter().map(pane).collect(),
        panes_listed: t.panes_listed,
        active: t.active,
        pending: t.pending,
    }
}

fn space(s: h::view::SpaceRow) -> HerdrSpace {
    HerdrSpace {
        id: s.id,
        name: s.name,
        letter: s.letter,
        color: s.color,
        folder: s.folder,
        machine: s.machine,
        depth: s.depth,
        kids: s.kids,
        folded: s.folded,
        status: s.status.map(Into::into),
        git: s.git.map(|g| HerdrGit { repo: g.repo, branch: g.branch, ahead: g.ahead, behind: g.behind, linked: g.linked }),
        git_tail: s.git_tail,
        tabs: s.tabs.into_iter().map(tab).collect(),
        tabs_listed: s.tabs_listed,
        active: s.active,
    }
}

fn agent(e: h::view::AgentEntry) -> HerdrAgent {
    HerdrAgent {
        address: e.address,
        kind: match e.kind {
            h::view::EntryKind::Agent => HerdrEntryKind::Agent,
            h::view::EntryKind::Nested => HerdrEntryKind::Nested,
            h::view::EntryKind::Helper => HerdrEntryKind::Helper,
        },
        depth: e.depth,
        title: e.title,
        detail: e.detail,
        machine: e.machine,
        space_id: e.space_id,
        space_name: e.space_name,
        tab_id: e.tab_id,
        pane_id: e.pane_id,
        status: e.status.into(),
        shown: e.shown.into(),
        since_ms: e.since_ms,
        pinned: e.pinned,
        helper_count: e.helper_count,
        helper_status: e.helper_status.map(Into::into),
        folded: e.folded,
        forced: e.forced,
        is_agent: e.is_agent,
    }
}

/// What is the phone's own (colours, folds, selection, zoom), per host. The app keeps `json()` and
/// hands it back next time; garbage reads as nothing chosen.
#[derive(uniffi::Object)]
pub struct HerdrPrefs {
    inner: Mutex<h::Prefs>,
}

#[uniffi::export]
impl HerdrPrefs {
    #[uniffi::constructor]
    pub fn new(json: Option<String>) -> Arc<Self> {
        Arc::new(HerdrPrefs { inner: Mutex::new(h::Prefs::from_json(json.as_deref())) })
    }

    pub fn json(&self) -> String {
        self.inner.lock().unwrap().to_json()
    }

    /// Fold (true) or show an agent's helpers.
    pub fn set_fold(&self, address: String, folded: bool) {
        self.inner.lock().unwrap().set_fold(&address, folded);
    }

    /// Open or close a space's tab list (`space_tabs: click`).
    pub fn toggle_tabs(&self, space: String) {
        self.inner.lock().unwrap().toggle_tabs(&space);
    }

    /// Fold or show a space's nested spaces.
    pub fn toggle_space_fold(&self, space: String) {
        self.inner.lock().unwrap().toggle_space_fold(&space);
    }

    pub fn select_space(&self, space: String) {
        self.inner.lock().unwrap().select_space(&space);
    }

    pub fn select_tab(&self, space: String, tab: String) {
        self.inner.lock().unwrap().select_tab(&space, &tab);
    }

    pub fn select_pane(&self, tab: String, pane: String) {
        self.inner.lock().unwrap().select_pane(&tab, &pane);
    }

    /// The person picked this agent (Agents): it becomes the focused terminal, and its space, tab
    /// and pane (when it has them) are selected so Tabs and Panes follow.
    pub fn focus_agent(&self, agent: HerdrAgent) {
        self.inner.lock().unwrap().focus_agent(&agent.address, agent.space_id.as_deref(), agent.tab_id.as_deref(), agent.pane_id.as_deref());
    }

    /// The selected pane fills the screen (phone-local).
    pub fn set_zoomed(&self, zoomed: bool) {
        self.inner.lock().unwrap().zoomed = zoomed;
    }
}

/// `ms` as an agent row's age (`<1m`, `5m`, `3h`, `2d`).
#[uniffi::export]
pub fn herdr_age(since_ms: u64, now_ms: u64) -> String {
    h::view::age(now_ms.saturating_sub(since_ms))
}

#[derive(Default)]
struct FeedState {
    /// "" for the host, else the machine: its doc.
    docs: BTreeMap<String, h::Doc>,
    /// The host's doc has been read (or found missing).
    loaded: bool,
    /// Every connected machine's doc was read last time.
    machines_ok: bool,
    problem: Option<String>,
    git: BTreeMap<(String, String), h::GitInfo>,
    /// When each folder was last asked about.
    asked: BTreeMap<(String, String), Instant>,
    nest: BTreeMap<String, h::NestFile>,
}

#[derive(uniffi::Object)]
pub struct HerdrFeed {
    hub: Arc<HcHub>,
    state: Arc<Mutex<FeedState>>,
    stop: tokio::sync::watch::Sender<bool>,
    wake: Arc<tokio::sync::Notify>,
}

impl Drop for HerdrFeed {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

#[uniffi::export]
impl HcHub {
    /// Start following herdr-app's layout on this host (one feed per hub is plenty).
    pub fn herdr(self: Arc<Self>, observer: Arc<dyn HerdrObserver>) -> Arc<HerdrFeed> {
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let feed = Arc::new(HerdrFeed { hub: self.clone(), state: Default::default(), stop, wake: Default::default() });
        RUNTIME.spawn(run(self, feed.state.clone(), observer, stop_rx, feed.wake.clone()));
        feed
    }
}

#[uniffi::export]
impl HerdrFeed {
    /// The spaces, tabs, panes and agents as they are now, shaped by `settings` and `prefs`.
    pub fn view(&self, prefs: Arc<HerdrPrefs>, settings: HerdrSettings) -> HerdrView {
        let st = self.state.lock().unwrap();
        let table = self.hub.table.lock().unwrap();
        let docs: Vec<h::Doc> = st.docs.values().cloned().collect();
        let core_id = self.hub.core_id();
        let world = h::World { docs: &docs, terminals: &table.terminals, git: &st.git, nest: &st.nest, core_id: &core_id };
        let s = h::Settings::from_values(&settings.space_tabs, &settings.split_panes, &settings.sort, &settings.helpers);
        let complete = st.loaded && st.machines_ok;
        let mut p = prefs.inner.lock().unwrap();
        let (v, changed) = h::build(&world, s, &mut p, complete);
        HerdrView {
            loaded: st.loaded,
            problem: st.problem.clone(),
            spaces: v.spaces.into_iter().map(space).collect(),
            groups: v
                .agents
                .groups
                .into_iter()
                .map(|g| HerdrAgentGroup { id: g.id, title: g.title, state: g.state.map(Into::into), entries: g.entries.into_iter().map(agent).collect(), count: g.count })
                .collect(),
            agents: v.agents.agents,
            need_you: v.agents.need_you,
            active_space: v.active_space,
            active_tab: v.active_tab,
            active_pane: v.active_pane,
            strip: v.strip.into_iter().map(tab).collect(),
            panes: v.panes.into_iter().map(pane).collect(),
            zoomed: v.zoomed,
            focused: v.focused,
            skipped: v.skipped,
            prefs_changed: changed,
        }
    }

    /// Read everything again now (pull to refresh).
    pub fn refresh(&self) {
        self.state.lock().unwrap().asked.clear();
        self.wake.notify_one();
    }

    /// Pin an agent to the top of the Agents list, on every herdr client (the `herdr.pinned`
    /// label, as `terminal.pin` writes it). A label, not layout structure.
    pub async fn set_pinned(&self, address: String, pinned: bool) -> Result<(), DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { detail: "bad terminal address".into() });
        }
        let labels = json!({h::view::PINNED_LABEL: if pinned { "1" } else { "" }});
        self.hub.hc_request("terminal.label", json!({"terminal": address, "labels": labels})).await.map(|_| ())
    }

    /// Start a new tab in `space` (`agent`: Claude with `prompt` as its first message; else that
    /// machine's shell). herdr-app adopts it from its labels; the view shows it as pending meanwhile.
    pub async fn new_tab(&self, space: String, agent: bool, prompt: String) -> Result<HerdrNewTab, DonutError> {
        let folder = {
            let st = self.state.lock().unwrap();
            st.docs.values().flat_map(|d| &d.spaces).find(|s| s.id == space).map(|s| s.folder.clone())
        };
        let Some(folder) = folder else { return Err(DonutError::Network { detail: "that space isn't in the layout".into() }) };
        let what = if agent { h::start::NewTab::Agent } else { h::start::NewTab::Shell };
        let (params, tab_id) = h::start::new_tab_params(&space, folder.as_deref(), what, &prompt).map_err(|e| DonutError::Network { detail: e })?;
        let started = self.hub.run_terminal(params).await?;
        Ok(HerdrNewTab { tab_id, space_id: space, started })
    }

    /// Stop following (named `stop`: `close` collides with Kotlin's AutoCloseable).
    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }
}

/// Run `cmd` over SSH and keep at most `cap` bytes of its stdout, within `wait`.
async fn exec_capped(session: &Session, cmd: &str, cap: usize, wait: Duration) -> Result<Vec<u8>, DonutError> {
    let deadline = tokio::time::Instant::now() + wait;
    let timed_out = || DonutError::Network { detail: "timed out".into() };
    let pty = tokio::time::timeout_at(deadline, session.open_stream(cmd)).await.map_err(|_| timed_out())??;
    pty.eof()?;
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, pty.recv()).await {
            Err(_) => break,
            Ok(PtyEvent::Data(d)) => {
                out.extend_from_slice(&d);
                if out.len() >= cap {
                    out.truncate(cap);
                    break;
                }
            }
            Ok(PtyEvent::Exit(_)) => {}
            Ok(PtyEvent::Closed) => break,
        }
    }
    Ok(out)
}

/// `argv` on `machine` ("" for the host: over SSH, every word quoted), at most `cap` bytes.
async fn run_argv(hub: &HcHub, machine: &str, argv: Vec<String>, ssh_cmd: String, cap: usize) -> Result<Vec<u8>, DonutError> {
    let wait = Duration::from_millis(h::git::GIT_TIMEOUT_MS);
    if machine.is_empty() {
        return exec_capped(&hub.session, &ssh_cmd, cap, wait).await;
    }
    let params = h::exec::machine_exec_params(&argv, machine).ok_or_else(|| DonutError::Network { detail: "bad machine name".into() })?;
    let r = tokio::time::timeout(wait, hub.hc_request("machine.exec", params)).await.map_err(|_| DonutError::Network { detail: "timed out".into() })??;
    h::exec::exec_stdout(&r, cap).ok_or_else(|| DonutError::Network { detail: "machine.exec said nothing usable".into() })
}

/// Read the host's doc.
async fn load_local(hub: &HcHub, state: &Mutex<FeedState>) {
    let r = hub.hc_request("doc.get", json!({"name": h::DOC_NAME})).await;
    let mut st = state.lock().unwrap();
    match r.map(|r| h::doc::from_get_result(&r, None)) {
        Ok(Ok(Some(d))) => {
            st.docs.insert(String::new(), d);
            st.loaded = true;
            st.problem = None;
        }
        Ok(Ok(None)) => {
            st.docs.remove("");
            st.loaded = true;
            st.problem = None;
        }
        Ok(Err(e)) => {
            st.loaded = true;
            st.problem = Some(problem(&e));
        }
        Err(e) => st.problem = Some(problem(&e.to_string())),
    }
}

/// Characters of a problem line shown.
const MAX_PROBLEM: usize = 300;

/// The problem line for a doc that couldn't be read: hc's own error text is the host's, so it is
/// cleaned and bounded like everything else from there.
fn problem(why: &str) -> String {
    donut_hc::shown(&format!("herdr-app's layout couldn't be read: {why}"), MAX_PROBLEM)
}

/// Read every connected machine's doc and its nest file, and the host's nest file.
async fn load_machines(hub: &HcHub, state: &Mutex<FeedState>) {
    let mut ok = true;
    let mut seen = BTreeSet::new();
    let machines: Vec<String> = match hub.hc_request("machine.list", json!({})).await {
        Ok(r) => r
            .get("machines")
            .and_then(|m| m.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|m| m.get("state").and_then(|s| s.as_str()).is_none_or(|s| s == "connected"))
            .filter_map(|m| m.get("name").and_then(|n| n.as_str()))
            .filter(|n| h::doc::is_machine(n))
            .take(32)
            .map(str::to_owned)
            .collect(),
        // An hc without machines (or an older one): only the host.
        Err(_) => vec![],
    };
    for m in &machines {
        seen.insert(m.clone());
        match hub.hc_request("doc.get", json!({"name": h::DOC_NAME, "on": m})).await.map(|r| h::doc::from_get_result(&r, Some(m))) {
            Ok(Ok(Some(d))) => {
                state.lock().unwrap().docs.insert(m.clone(), d);
            }
            Ok(Ok(None)) => {
                state.lock().unwrap().docs.remove(m);
            }
            // Away for now: keep what it showed.
            _ => ok = false,
        }
    }
    let mut nests = BTreeMap::new();
    for m in std::iter::once(String::new()).chain(machines.iter().cloned()) {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), h::nest::NEST_SCRIPT.to_owned()];
        if let Ok(bytes) = run_argv(hub, &m, argv, h::nest::NEST_COMMAND.to_owned(), h::nest::MAX_NEST_BYTES + 1).await {
            if let Some(n) = h::nest::parse_nest(&bytes) {
                nests.insert(m, n);
            }
        }
    }
    let mut st = state.lock().unwrap();
    st.docs.retain(|k, _| k.is_empty() || seen.contains(k));
    st.nest = nests;
    st.machines_ok = ok;
}

/// Ask git about the spaces' folders that are new or stale.
async fn refresh_git(hub: &HcHub, state: &Mutex<FeedState>) -> bool {
    let todo: BTreeMap<String, Vec<String>> = {
        let st = state.lock().unwrap();
        let table = hub.table.lock().unwrap();
        let docs: Vec<h::Doc> = st.docs.values().cloned().collect();
        let core_id = hub.core_id();
        let w = h::World { docs: &docs, terminals: &table.terminals, git: &st.git, nest: &st.nest, core_id: &core_id };
        let now = Instant::now();
        h::view::git_locations(&w)
            .into_iter()
            .map(|(m, dirs)| {
                let dirs: Vec<String> = dirs.into_iter().filter(|d| st.asked.get(&(m.clone(), d.clone())).is_none_or(|at| now.duration_since(*at) >= GIT_TTL)).take(h::git::MAX_GIT_DIRS).collect();
                (m, dirs)
            })
            .filter(|(_, d)| !d.is_empty())
            .collect()
    };
    let mut changed = false;
    for (m, dirs) in todo {
        let out = run_argv(hub, &m, h::git::git_argv(&dirs), h::git::git_command(&dirs), h::git::MAX_GIT_OUTPUT).await;
        let mut st = state.lock().unwrap();
        let now = Instant::now();
        for d in &dirs {
            st.asked.insert((m.clone(), d.clone()), now);
        }
        let Ok(out) = out else { continue };
        for (i, info) in h::git::parse_git(&out, dirs.len()) {
            let key = (m.clone(), dirs[i].clone());
            let before = st.git.get(&key).cloned();
            match info {
                Some(g) => st.git.insert(key, g),
                None => st.git.remove(&key),
            };
            changed |= before.as_ref() != st.git.get(&(m.clone(), dirs[i].clone()));
        }
        if st.asked.len() > 2048 {
            st.asked.clear();
        }
    }
    changed
}

/// A docs-only subscription to the host's `herdr-app` doc; Err when hc refuses (an older hc).
async fn subscribe(session: &Session) -> Result<LineChannel, DonutError> {
    let mut ch = LineChannel::open(session).await?;
    ch.send(donut_hc::hello(1))?;
    ch.send(donut_hc::request(2, "events.subscribe", json!({"docs": [h::DOC_NAME]})))?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let line = tokio::time::timeout_at(deadline, ch.next_line()).await.map_err(|_| DonutError::Network { detail: "subscribe timed out".into() })?.ok_or(DonutError::Closed)?;
        match donut_hc::parse_line(&line) {
            Ok(donut_hc::Message::Response { id: 2, .. }) => return Ok(ch),
            Ok(donut_hc::Message::Error { id: Some(2), message, .. }) => return Err(DonutError::Network { detail: message }),
            _ => {}
        }
    }
}

/// Wait for a doc event on the subscription: true when one came, false when the channel died
/// (closed, or nothing at all, not even a heartbeat, since `heard` + [`DEAD_AFTER`]). `heard`
/// lives across calls: the run loop's tick cancels this wait, and a fresh timer each time would
/// never see a silent channel.
async fn doc_event(ch: &mut LineChannel, heard: &mut tokio::time::Instant) -> bool {
    loop {
        match tokio::time::timeout_at(*heard + DEAD_AFTER, ch.next_line()).await {
            Ok(Some(line)) => {
                *heard = tokio::time::Instant::now();
                if let Ok(donut_hc::Message::Event { kind, .. }) = donut_hc::parse_line(&line) {
                    if kind == "doc" {
                        return true;
                    }
                }
            }
            _ => return false,
        }
    }
}

async fn run(hub: Arc<HcHub>, state: Arc<Mutex<FeedState>>, observer: Arc<dyn HerdrObserver>, mut stop: tokio::sync::watch::Receiver<bool>, wake: Arc<tokio::sync::Notify>) {
    let mut sub: Option<LineChannel> = None;
    let mut heard = tokio::time::Instant::now();
    let mut tried_sub = false;
    let mut next_full = Instant::now();
    loop {
        if *stop.borrow() {
            return;
        }
        load_local(&hub, &state).await;
        if Instant::now() >= next_full {
            load_machines(&hub, &state).await;
            next_full = Instant::now() + FULL_EVERY;
        }
        observer.on_herdr_changed();
        if refresh_git(&hub, &state).await {
            observer.on_herdr_changed();
        }
        if sub.is_none() && (!tried_sub || hub.session.is_closed()) {
            tried_sub = true;
            sub = subscribe(&hub.session).await.ok();
            heard = tokio::time::Instant::now();
        }
        if hub.session.is_closed() {
            return;
        }
        let tick = tokio::time::sleep(if sub.is_some() { FULL_EVERY / 2 } else { POLL_EVERY });
        tokio::select! {
            _ = stop.changed() => return,
            _ = wake.notified() => {}
            _ = tick => {}
            alive = async {
                match sub.as_mut() {
                    Some(ch) => doc_event(ch, &mut heard).await,
                    None => std::future::pending().await,
                }
            } => {
                if alive {
                    // herdr-app writes in bursts; read once they settle.
                    tokio::time::sleep(Duration::from_millis(250)).await;
                } else {
                    sub = None;
                    tried_sub = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn problems_from_the_host_are_cleaned_and_bounded() {
        let p = super::problem(&format!("bad\u{1b}[2J\u{202e}{}", "x".repeat(10_000)));
        assert!(p.starts_with("herdr-app's layout couldn't be read: bad[2J"), "{p}");
        assert_eq!(p.chars().count(), super::MAX_PROBLEM);
    }
}
