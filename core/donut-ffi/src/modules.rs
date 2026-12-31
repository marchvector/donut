//! The modules (#71) through UniFFI: the registry, a host's module settings and availability
//! (`HostModules`), and the capability probe over the host's SSH connection
//! (`SshSession::probe_host`). Logic lives in `donut-modules`; this is the app-facing shape.
//! See docs/MODULES.md.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use donut_modules as m;
use donut_ssh::{PtyEvent, Session};

use crate::DonutError;

// ---------------------------------------------------------------- registry

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneTab {
    Spaces,
    Agents,
    Work,
    More,
}

impl From<m::PhoneTab> for PhoneTab {
    fn from(t: m::PhoneTab) -> Self {
        match t {
            m::PhoneTab::Spaces => PhoneTab::Spaces,
            m::PhoneTab::Agents => PhoneTab::Agents,
            m::PhoneTab::Work => PhoneTab::Work,
            m::PhoneTab::More => PhoneTab::More,
        }
    }
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellColumn {
    Left,
    Center,
    Side,
    Right,
    Menu,
}

impl From<m::Column> for ShellColumn {
    fn from(c: m::Column) -> Self {
        match c {
            m::Column::Left => ShellColumn::Left,
            m::Column::Center => ShellColumn::Center,
            m::Column::Side => ShellColumn::Side,
            m::Column::Right => ShellColumn::Right,
            m::Column::Menu => ShellColumn::Menu,
        }
    }
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKind {
    Choice,
    Switch,
    /// Names separated by commas (`defaultValue` "" is none): repos as owner/name, project keys.
    List,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SettingChoice {
    pub value: String,
    pub label: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SettingSpec {
    pub key: String,
    pub label: String,
    pub description: String,
    pub kind: SettingKind,
    /// A choice's values in display order; empty for a switch.
    pub choices: Vec<SettingChoice>,
    /// A choice's value, or "true" / "false".
    pub default_value: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ModuleSpec {
    /// Stable id: spaces, agents, tabs, panes, account, files, changes, work-github, work-jira, setup.
    pub id: String,
    pub title: String,
    pub summary: String,
    pub default_enabled: bool,
    pub settings: Vec<SettingSpec>,
    /// Capability ids (hc, hc.doc-get, gh.auth, …).
    pub requires: Vec<String>,
    pub phone_tab: PhoneTab,
    pub column: ShellColumn,
}

fn spec_record(s: &m::ModuleSpec) -> ModuleSpec {
    ModuleSpec {
        id: s.id.as_str().into(),
        title: s.title.into(),
        summary: s.summary.into(),
        default_enabled: s.default_enabled,
        settings: s
            .settings
            .iter()
            .map(|x| SettingSpec {
                key: x.key.into(),
                label: x.label.into(),
                description: x.description.into(),
                kind: match x.kind {
                    m::SettingKind::Choice => SettingKind::Choice,
                    m::SettingKind::Switch => SettingKind::Switch,
                    m::SettingKind::List(_) => SettingKind::List,
                },
                choices: x.choices.iter().map(|c| SettingChoice { value: c.value.into(), label: c.label.into() }).collect(),
                default_value: x.default.into(),
            })
            .collect(),
        requires: s.requires.iter().map(|c| c.as_str().into()).collect(),
        phone_tab: s.phone.into(),
        column: s.wide.into(),
    }
}

/// Every module, in the default order.
#[uniffi::export]
pub fn module_registry() -> Vec<ModuleSpec> {
    m::REGISTRY.iter().map(spec_record).collect()
}

/// One module's spec by id (None for an unknown id).
#[uniffi::export]
pub fn module_spec(id: String) -> Option<ModuleSpec> {
    m::ModuleId::parse(&id).map(|i| spec_record(i.spec()))
}

// ---------------------------------------------------------------- facts

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthState {
    Ok,
    LoggedOut,
    KeychainLocked,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifierState {
    Running,
    Installed,
    Missing,
}

/// What the probe found on a host. None: not known (not probed, or cut short before it).
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct HostFacts {
    pub probed_at_ms: u64,
    pub complete: bool,
    pub os: Option<String>,
    pub package_manager: Option<String>,
    pub hc: Option<bool>,
    pub hc_version: Option<String>,
    pub hc_methods: Option<Vec<String>>,
    pub hc_events_docs: Option<bool>,
    pub herdr_app_doc: Option<bool>,
    pub git: Option<bool>,
    pub gh: Option<bool>,
    pub gh_auth: Option<AuthState>,
    pub keychain_locked: Option<bool>,
    pub twg: Option<bool>,
    pub twg_auth: Option<AuthState>,
    pub cswap: Option<bool>,
    pub claude: Option<bool>,
    pub notifier: Option<NotifierState>,
}

impl From<m::HostFacts> for HostFacts {
    fn from(f: m::HostFacts) -> Self {
        let auth = |a: Option<m::AuthState>| {
            a.map(|a| match a {
                m::AuthState::Ok => AuthState::Ok,
                m::AuthState::LoggedOut => AuthState::LoggedOut,
                m::AuthState::KeychainLocked => AuthState::KeychainLocked,
            })
        };
        HostFacts {
            probed_at_ms: f.probed_at_ms,
            complete: f.complete,
            os: f.os,
            package_manager: f.package_manager,
            hc: f.hc,
            hc_version: f.hc_version,
            hc_methods: f.hc_methods,
            hc_events_docs: f.hc_events_docs,
            herdr_app_doc: f.herdr_app_doc,
            git: f.git,
            gh: f.gh,
            gh_auth: auth(f.gh_auth),
            keychain_locked: f.keychain_locked,
            twg: f.twg,
            twg_auth: auth(f.twg_auth),
            cswap: f.cswap,
            claude: f.claude,
            notifier: f.notifier.map(|n| match n {
                m::NotifierState::Running => NotifierState::Running,
                m::NotifierState::Installed => NotifierState::Installed,
                m::NotifierState::Missing => NotifierState::Missing,
            }),
        }
    }
}

impl From<HostFacts> for m::HostFacts {
    fn from(f: HostFacts) -> Self {
        let auth = |a: Option<AuthState>| {
            a.map(|a| match a {
                AuthState::Ok => m::AuthState::Ok,
                AuthState::LoggedOut => m::AuthState::LoggedOut,
                AuthState::KeychainLocked => m::AuthState::KeychainLocked,
            })
        };
        // Through JSON, so anything the app hands back is cleaned as a cached copy would be.
        let raw = m::HostFacts {
            probed_at_ms: f.probed_at_ms,
            complete: f.complete,
            os: f.os,
            package_manager: f.package_manager,
            hc: f.hc,
            hc_version: f.hc_version,
            hc_methods: f.hc_methods,
            hc_events_docs: f.hc_events_docs,
            herdr_app_doc: f.herdr_app_doc,
            git: f.git,
            gh: f.gh,
            gh_auth: auth(f.gh_auth),
            keychain_locked: f.keychain_locked,
            twg: f.twg,
            twg_auth: auth(f.twg_auth),
            cswap: f.cswap,
            claude: f.claude,
            notifier: f.notifier.map(|n| match n {
                NotifierState::Running => m::NotifierState::Running,
                NotifierState::Installed => m::NotifierState::Installed,
                NotifierState::Missing => m::NotifierState::Missing,
            }),
        };
        m::HostFacts::from_json(&raw.to_json()).unwrap_or_default()
    }
}

/// The exact probe command (tools/testsshd answers it for scenarios).
pub fn probe_command() -> &'static str {
    m::PROBE_COMMAND
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Run the probe on `session`: one exec of the fixed command, read until it ends, the timeout
/// or the size cap (what came back by then is kept; later facts stay unknown).
pub(crate) async fn probe(session: &Session) -> Result<m::HostFacts, DonutError> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(m::probe::PROBE_TIMEOUT_MS);
    let timed_out = || DonutError::Network { detail: "the host check timed out".into() };
    let pty = tokio::time::timeout_at(deadline, session.open_stream(m::PROBE_COMMAND)).await.map_err(|_| timed_out())??;
    pty.eof()?;
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, pty.recv()).await {
            Err(_) => break,
            Ok(PtyEvent::Data(d)) => {
                out.extend_from_slice(&d);
                if out.len() >= m::probe::MAX_PROBE_OUTPUT {
                    break;
                }
            }
            Ok(PtyEvent::Exit(_)) => {}
            Ok(PtyEvent::Closed) => break,
        }
    }
    drop(pty); // closes the channel if the host is still going
    m::parse_probe(&out, now_ms()).map_err(|_| DonutError::Network { detail: "the host check printed something unexpected".into() })
}

// ---------------------------------------------------------------- a host's modules

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleState {
    Off,
    Ready,
    Unavailable,
    Checking,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ModuleStatus {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub state: ModuleState,
    /// enabled && every capability met: what a module gates its live data on.
    pub available: bool,
    pub hint: Option<String>,
    /// A setup action id (install-hc, gh-login, unlock-keychain, …); slice 33 runs them.
    pub setup_action: Option<String>,
    /// Capability ids known to be missing.
    pub missing: Vec<String>,
}

impl From<m::ModuleStatus> for ModuleStatus {
    fn from(s: m::ModuleStatus) -> Self {
        ModuleStatus {
            id: s.id.as_str().into(),
            title: s.id.spec().title.into(),
            enabled: s.enabled,
            available: s.available(),
            state: match s.state {
                m::ModuleState::Off => ModuleState::Off,
                m::ModuleState::Ready => ModuleState::Ready,
                m::ModuleState::Unavailable => ModuleState::Unavailable,
                m::ModuleState::Checking => ModuleState::Checking,
            },
            hint: s.hint,
            setup_action: s.setup.map(Into::into),
            missing: s.missing.iter().map(|c| c.as_str().into()).collect(),
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ShellTab {
    pub tab: PhoneTab,
    pub title: String,
    pub modules: Vec<ModuleStatus>,
}

/// Where each module that is on goes, on a phone and on a large screen.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ModuleShell {
    pub phone_tabs: Vec<ShellTab>,
    pub default_tab: PhoneTab,
    pub left: Vec<ModuleStatus>,
    pub center: Vec<ModuleStatus>,
    pub side: Vec<ModuleStatus>,
    pub right: Vec<ModuleStatus>,
    pub menu: Vec<ModuleStatus>,
}

/// How a wide shell shows the Work panel (`shellWorkPlacement`).
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkPlacement {
    /// A column on the right.
    Column,
    /// A sheet (a bottom sheet on Android), so the centre column keeps its width.
    Sheet,
}

/// Where a wide shell of `width` x `height` (points or dp) puts the Work panel: a sheet in
/// portrait and when three columns don't fit, else a column. Both apps ask this, so an iPad and an
/// Android tablet decide alike.
#[uniffi::export]
pub fn shell_work_placement(width: u32, height: u32) -> WorkPlacement {
    match m::work_placement(width, height) {
        m::WorkPlacement::Column => WorkPlacement::Column,
        m::WorkPlacement::Sheet => WorkPlacement::Sheet,
    }
}

/// Whether the app's host list stays beside an open host in a window of `width` x `height`
/// (false in portrait: the host's own columns get the width).
#[uniffi::export]
pub fn shell_hosts_beside_host(width: u32, height: u32) -> bool {
    m::hosts_beside_host(width, height)
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct SettingValue {
    pub key: String,
    pub value: String,
}

/// One host's modules: its stored settings and its cached probe facts. The apps make one per host
/// from their per-host store, change it here, and store `settings_json()` / `facts_json()` back.
#[derive(uniffi::Object)]
pub struct HostModules {
    inner: Mutex<(m::HostSettings, Option<m::HostFacts>)>,
}

#[uniffi::export]
impl HostModules {
    /// From the per-host store's blobs (None for a host saved before modules: the defaults, and no
    /// facts until the first probe).
    #[uniffi::constructor]
    pub fn new(settings_json: Option<String>, facts_json: Option<String>) -> Arc<Self> {
        let s = m::HostSettings::from_json(settings_json.as_deref());
        let f = facts_json.as_deref().and_then(m::HostFacts::from_json);
        Arc::new(HostModules { inner: Mutex::new((s, f)) })
    }

    pub fn statuses(&self) -> Vec<ModuleStatus> {
        let g = self.inner.lock().unwrap();
        m::statuses(&g.0, g.1.as_ref()).into_iter().map(Into::into).collect()
    }

    pub fn status(&self, id: String) -> Option<ModuleStatus> {
        let id = m::ModuleId::parse(&id)?;
        let g = self.inner.lock().unwrap();
        Some(m::status(&g.0, g.1.as_ref(), id).into())
    }

    /// On, and the host has what it needs.
    pub fn is_available(&self, id: String) -> bool {
        self.status(id).is_some_and(|s| s.available)
    }

    pub fn shell(&self) -> ModuleShell {
        let g = self.inner.lock().unwrap();
        let p = m::shell(&g.0, g.1.as_ref());
        let list = |v: Vec<m::ModuleStatus>| v.into_iter().map(Into::into).collect::<Vec<ModuleStatus>>();
        ModuleShell {
            phone_tabs: p
                .phone_tabs
                .into_iter()
                .map(|t| ShellTab { tab: t.tab.into(), title: t.tab.title().into(), modules: list(t.modules) })
                .collect(),
            default_tab: p.default_tab.into(),
            left: list(p.left),
            center: list(p.center),
            side: list(p.side),
            right: list(p.right),
            menu: list(p.menu),
        }
    }

    pub fn set_enabled(&self, id: String, enabled: bool) {
        if let Some(id) = m::ModuleId::parse(&id) {
            self.inner.lock().unwrap().0.set_enabled(id, enabled);
        }
    }

    /// False (nothing changed) for an unknown module or key, or a value the setting doesn't take.
    pub fn set_value(&self, id: String, key: String, value: String) -> bool {
        let Some(id) = m::ModuleId::parse(&id) else { return false };
        self.inner.lock().unwrap().0.set_value(id, &key, &value)
    }

    pub fn value(&self, id: String, key: String) -> Option<String> {
        self.inner.lock().unwrap().0.value(m::ModuleId::parse(&id)?, &key)
    }

    pub fn values(&self, id: String) -> Vec<SettingValue> {
        let Some(id) = m::ModuleId::parse(&id) else { return Vec::new() };
        self.inner.lock().unwrap().0.values(id).into_iter().map(|(k, v)| SettingValue { key: k.into(), value: v }).collect()
    }

    /// Move a module to `to` in the order (a drag in the Modules screen).
    pub fn move_module(&self, id: String, to: u32) {
        if let Some(id) = m::ModuleId::parse(&id) {
            self.inner.lock().unwrap().0.move_module(id, to as usize);
        }
    }

    /// Every module id in the person's order.
    pub fn order(&self) -> Vec<String> {
        self.inner.lock().unwrap().0.order().into_iter().map(|i| i.as_str().into()).collect()
    }

    /// The settings' stored form, for the per-host store.
    pub fn settings_json(&self) -> String {
        self.inner.lock().unwrap().0.to_json()
    }

    pub fn facts(&self) -> Option<HostFacts> {
        self.inner.lock().unwrap().1.clone().map(Into::into)
    }

    pub fn set_facts(&self, facts: Option<HostFacts>) {
        self.inner.lock().unwrap().1 = facts.map(Into::into);
    }

    /// The facts' cached form, for the per-host store.
    pub fn facts_json(&self) -> Option<String> {
        self.inner.lock().unwrap().1.as_ref().map(|f| f.to_json())
    }

    /// No facts, stale ones (older than 15 min) or a probe that was cut short: probe again.
    pub fn probe_due(&self, now_ms: u64) -> bool {
        self.inner.lock().unwrap().1.as_ref().is_none_or(|f| f.is_stale(now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_modules_round_trip_through_the_store() {
        let h = HostModules::new(None, None);
        assert_eq!(h.order().len(), module_registry().len());
        assert!(h.probe_due(now_ms()));
        assert_eq!(h.status("agents".into()).unwrap().state, ModuleState::Checking);
        assert!(h.is_available("files".into()));
        assert!(!h.set_value("spaces".into(), "space_tabs".into(), "nope".into()));
        assert!(h.set_value("spaces".into(), "space_tabs".into(), "always".into()));
        h.set_enabled("work-jira".into(), false);
        h.move_module("setup".into(), 0);
        let facts = m::parse_probe(b"donut-probe 1\nhc=yes\nhc_methods=doc.get\nherdr_app_doc=yes\ngit=yes\ngh=yes\ngh_auth=locked\ntwg=no\ncswap=no\nend\n", now_ms()).unwrap();
        h.set_facts(Some(facts.into()));
        let again = HostModules::new(Some(h.settings_json()), h.facts_json());
        assert_eq!(again.order()[0], "setup");
        assert_eq!(again.value("spaces".into(), "space_tabs".into()).as_deref(), Some("always"));
        assert!(!again.probe_due(now_ms()));
        let gh = again.status("work-github".into()).unwrap();
        assert_eq!((gh.state, gh.setup_action.as_deref()), (ModuleState::Unavailable, Some("unlock-keychain")));
        assert_eq!(again.status("work-jira".into()).unwrap().state, ModuleState::Off);
        assert!(again.is_available("agents".into()) && again.is_available("spaces".into()));
        let shell = again.shell();
        assert_eq!(shell.default_tab, PhoneTab::Agents);
        assert_eq!(shell.phone_tabs.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Spaces", "Agents", "Work", "More"]);
        assert_eq!(shell.right.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["work-github"], "jira is off");
        assert_eq!(again.status("company".into()), None);
        assert!(module_spec("company".into()).is_none());
    }

    #[test]
    fn facts_from_the_app_are_cleaned() {
        let h = HostModules::new(None, None);
        let mut f: HostFacts = m::HostFacts::default().into();
        f.hc_version = Some("1.0\u{202e}".into());
        f.os = Some("Linux; rm".into());
        h.set_facts(Some(f));
        let back = h.facts().unwrap();
        assert_eq!((back.hc_version.as_deref(), back.os), (Some("1.0"), None));
    }
}
