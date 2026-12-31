//! What each module can do on a host right now (its settings plus the probe's facts), and where
//! the apps put it: the phone's bottom bar and the large screen's three columns.

use crate::probe::HostFacts;
use crate::registry::{Capability, Column, ModuleId, PhoneTab};
use crate::settings::HostSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleState {
    /// Turned off by the person: not shown anywhere but the Modules screen.
    Off,
    /// On, and the host has everything it needs.
    Ready,
    /// On, but the host lacks something: shown greyed with [`ModuleStatus::hint`].
    Unavailable,
    /// On, and not known yet (no probe so far, or it was cut short before the facts it needs).
    Checking,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleStatus {
    pub id: ModuleId,
    pub enabled: bool,
    pub state: ModuleState,
    /// Unavailable: what's missing, in words. Checking: that the host is being checked.
    pub hint: Option<String>,
    /// The setup action that would fix the first missing capability (slice 33 runs them).
    pub setup: Option<&'static str>,
    /// Every capability known to be missing.
    pub missing: Vec<Capability>,
}

impl ModuleStatus {
    /// What the apps gate a module's live data on: turned on, and everything it needs is there.
    pub fn available(&self) -> bool {
        self.state == ModuleState::Ready
    }
}

/// One module's state on a host.
pub fn status(settings: &HostSettings, facts: Option<&HostFacts>, id: ModuleId) -> ModuleStatus {
    let spec = id.spec();
    let enabled = settings.enabled(id);
    let mut missing = Vec::new();
    let mut unknown = false;
    for cap in spec.requires {
        match facts.and_then(|f| cap.met(f)) {
            Some(true) => {}
            Some(false) => missing.push(*cap),
            None => unknown = true,
        }
    }
    let (state, hint, setup) = if !enabled {
        (ModuleState::Off, None, None)
    } else if let (Some(first), Some(f)) = (missing.first(), facts) {
        let (hint, setup) = first.missing(f);
        (ModuleState::Unavailable, Some(hint), setup)
    } else if unknown {
        (ModuleState::Checking, Some("Checking what this host has…".to_owned()), None)
    } else {
        (ModuleState::Ready, None, None)
    };
    ModuleStatus { id, enabled, state, hint, setup, missing }
}

/// Every module's state, in the person's order.
pub fn statuses(settings: &HostSettings, facts: Option<&HostFacts>) -> Vec<ModuleStatus> {
    settings.order().into_iter().map(|id| status(settings, facts, id)).collect()
}

/// One bottom-bar tab and the modules it holds (in order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellTab {
    pub tab: PhoneTab,
    pub modules: Vec<ModuleStatus>,
}

/// Where every module that is on goes. Unavailable and checking modules are placed too (greyed
/// with their hint by the apps); modules that are off are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellPlan {
    /// The phone's bottom bar: Spaces · Agents · Work · More, each only when it holds a module
    /// that is on. More is always there (it also holds the app's Settings).
    pub phone_tabs: Vec<ShellTab>,
    /// The tab a host opens on: Agents when it's there, else the first.
    pub default_tab: PhoneTab,
    pub left: Vec<ModuleStatus>,
    pub center: Vec<ModuleStatus>,
    /// Opened beside the pane from the toolbar: Files and Changes while their `side_panel` is on.
    pub side: Vec<ModuleStatus>,
    pub right: Vec<ModuleStatus>,
    /// Opened as a sheet from the menu: Host setup, and Files or Changes with `side_panel` off.
    pub menu: Vec<ModuleStatus>,
}

pub fn shell(settings: &HostSettings, facts: Option<&HostFacts>) -> ShellPlan {
    let on: Vec<ModuleStatus> = statuses(settings, facts).into_iter().filter(|s| s.enabled).collect();
    let phone_tabs: Vec<ShellTab> = PhoneTab::ALL
        .into_iter()
        .map(|tab| ShellTab { tab, modules: on.iter().filter(|s| s.id.spec().phone == tab).cloned().collect() })
        .filter(|t| t.tab == PhoneTab::More || !t.modules.is_empty())
        .collect();
    let default_tab = if phone_tabs.iter().any(|t| t.tab == PhoneTab::Agents) { PhoneTab::Agents } else { phone_tabs[0].tab };
    // main-plus's side panel is a choice: with `side_panel` off, Files or Changes opens as a sheet
    // from the menu instead of beside the pane.
    let wide = |s: &ModuleStatus| match s.id.spec().wide {
        Column::Side if settings.value(s.id, "side_panel").as_deref() == Some("false") => Column::Menu,
        c => c,
    };
    let col = |c: Column| on.iter().filter(|s| wide(s) == c).cloned().collect::<Vec<_>>();
    ShellPlan {
        default_tab,
        left: col(Column::Left),
        center: col(Column::Center),
        side: col(Column::Side),
        right: col(Column::Right),
        menu: col(Column::Menu),
        phone_tabs,
    }
}

/// How the wide shell shows the Work panel (GitHub, Jira).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkPlacement {
    /// A column on the right (iPad and tablet landscape).
    Column,
    /// A sheet over the shell, opened from the toolbar: the centre column keeps its width.
    Sheet,
}

/// The narrowest shell that still takes the Work panel as a third column.
pub const WORK_COLUMN_MIN_WIDTH: u32 = 700;

/// Where the Work panel goes in a wide shell `width` x `height` (points or dp, the shell's own
/// area): a sheet in portrait (the owner's call: it never covers the centre column), and in any
/// window too narrow for three columns; a column otherwise.
pub fn work_placement(width: u32, height: u32) -> WorkPlacement {
    if height > width || width < WORK_COLUMN_MIN_WIDTH {
        WorkPlacement::Sheet
    } else {
        WorkPlacement::Column
    }
}

/// Whether the app's host list stays beside an open host in a window `width` x `height`: not in
/// portrait, where it would cover (iOS) or squeeze (Android) the host's left column. The list is
/// one tap away (the sidebar button, Back).
pub fn hosts_beside_host(width: u32, height: u32) -> bool {
    width >= height
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{parse_probe, AuthState};

    fn facts(text: &str) -> HostFacts {
        parse_probe(format!("donut-probe 1\n{text}\nend\n").as_bytes(), 1).unwrap()
    }

    fn full() -> HostFacts {
        facts("os=Darwin\npm=brew\nhc=yes\nhc_version=0.1.23\nhc_methods=doc.get machine.exec events.subscribe\nhc_events_docs=yes\n\
               herdr_app_doc=yes\ngit=yes\ncswap=yes\nclaude=yes\nnotifier=running\ngh=yes\ngh_auth=ok\ntwg=yes\ntwg_auth=ok")
    }

    fn state(s: &[ModuleStatus], id: ModuleId) -> &ModuleStatus {
        s.iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn everything_ready_on_a_full_host() {
        let s = statuses(&HostSettings::defaults(), Some(&full()));
        assert!(s.iter().all(|m| m.state == ModuleState::Ready && m.available() && m.hint.is_none()), "{s:#?}");
    }

    #[test]
    fn nothing_probed_yet_is_checking_except_what_needs_nothing() {
        let s = statuses(&HostSettings::defaults(), None);
        assert_eq!(state(&s, ModuleId::Files).state, ModuleState::Ready, "Files needs only SFTP");
        assert_eq!(state(&s, ModuleId::Setup).state, ModuleState::Ready);
        assert_eq!(state(&s, ModuleId::Agents).state, ModuleState::Checking);
        assert!(!state(&s, ModuleId::Agents).available());
        assert!(state(&s, ModuleId::Agents).hint.as_deref().unwrap().contains("Checking"));
    }

    #[test]
    fn a_bare_host_greys_modules_with_the_first_missing_thing() {
        let f = facts("os=Linux\npm=apt\nhc=no\ngit=no\ncswap=no\nclaude=no\nnotifier=no\ngh=no\ntwg=no");
        let s = statuses(&HostSettings::defaults(), Some(&f));
        let sp = state(&s, ModuleId::Spaces);
        assert_eq!(sp.state, ModuleState::Unavailable);
        assert_eq!(sp.setup, Some("install-hc"));
        assert_eq!(sp.missing, [Capability::Hc, Capability::HcDocGet, Capability::HerdrAppDoc], "hc's facts are unmet without hc");
        assert!(sp.hint.as_deref().unwrap().contains("hc"));
        let gh = state(&s, ModuleId::WorkGithub);
        assert_eq!((gh.state, gh.setup), (ModuleState::Unavailable, Some("install-gh")));
        assert_eq!(gh.missing, [Capability::Gh, Capability::GhAuth]);
        assert_eq!(state(&s, ModuleId::WorkJira).setup, Some("install-twg"));
        assert_eq!(state(&s, ModuleId::Changes).setup, Some("install-git"));
        assert_eq!(state(&s, ModuleId::Account).setup, None, "cswap has no setup action");
        assert_eq!(state(&s, ModuleId::Files).state, ModuleState::Ready);
    }

    #[test]
    fn a_locked_keychain_asks_to_unlock_not_to_sign_in() {
        let mut f = full();
        f.gh_auth = Some(AuthState::KeychainLocked);
        f.twg_auth = Some(AuthState::LoggedOut);
        let s = statuses(&HostSettings::defaults(), Some(&f));
        let gh = state(&s, ModuleId::WorkGithub);
        assert_eq!((gh.state, gh.setup), (ModuleState::Unavailable, Some("unlock-keychain")));
        assert!(gh.hint.as_deref().unwrap().contains("keychain is locked"));
        f.gh_auth = Some(AuthState::LoggedOut);
        assert_eq!(status(&HostSettings::defaults(), Some(&f), ModuleId::WorkGithub).setup, Some("gh-login"));
        assert_eq!(state(&s, ModuleId::WorkJira).setup, Some("twg-login"));
    }

    #[test]
    fn an_old_hc_or_no_layout_doc() {
        let mut f = full();
        f.hc_methods = Some(vec!["terminal.run".into()]);
        let s = status(&HostSettings::defaults(), Some(&f), ModuleId::Spaces);
        assert_eq!((s.state, s.setup), (ModuleState::Unavailable, Some("update-hc")));
        assert_eq!(status(&HostSettings::defaults(), Some(&f), ModuleId::Agents).state, ModuleState::Ready);
        let mut f = full();
        f.herdr_app_doc = Some(false);
        let s = status(&HostSettings::defaults(), Some(&f), ModuleId::Tabs);
        assert_eq!((s.state, s.setup), (ModuleState::Unavailable, None));
        assert!(s.hint.unwrap().contains("herdr-app"));
    }

    #[test]
    fn a_probe_cut_short_keeps_what_it_knows() {
        // Cut before gh: GitHub is checking, a module whose needs were reported is decided.
        let f = parse_probe(b"donut-probe 1\nhc=yes\nhc_methods=doc.get\nherdr_app_doc=yes\ngit=no\n", 1).unwrap();
        let s = statuses(&HostSettings::defaults(), Some(&f));
        assert_eq!(state(&s, ModuleId::WorkGithub).state, ModuleState::Checking);
        assert_eq!(state(&s, ModuleId::Spaces).state, ModuleState::Ready);
        assert_eq!(state(&s, ModuleId::Changes).state, ModuleState::Unavailable);
    }

    #[test]
    fn off_beats_everything() {
        let mut h = HostSettings::defaults();
        h.set_enabled(ModuleId::Agents, false);
        let s = status(&h, Some(&full()), ModuleId::Agents);
        assert_eq!((s.state, s.enabled, s.available(), s.hint), (ModuleState::Off, false, false, None));
    }

    #[test]
    fn the_shell_follows_the_modules() {
        let plan = shell(&HostSettings::defaults(), Some(&full()));
        let tabs: Vec<PhoneTab> = plan.phone_tabs.iter().map(|t| t.tab).collect();
        assert_eq!(tabs, PhoneTab::ALL);
        assert_eq!(plan.default_tab, PhoneTab::Agents);
        let ids = |v: &[ModuleStatus]| v.iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(&plan.phone_tabs[0].modules), [ModuleId::Spaces, ModuleId::Tabs, ModuleId::Panes]);
        assert_eq!(ids(&plan.phone_tabs[2].modules), [ModuleId::WorkGithub, ModuleId::WorkJira]);
        assert_eq!(ids(&plan.phone_tabs[3].modules), [ModuleId::Account, ModuleId::Files, ModuleId::Changes, ModuleId::Setup]);
        assert_eq!(ids(&plan.left), [ModuleId::Spaces, ModuleId::Agents, ModuleId::Account]);
        assert_eq!(ids(&plan.center), [ModuleId::Tabs, ModuleId::Panes]);
        assert_eq!(ids(&plan.side), [ModuleId::Files, ModuleId::Changes]);
        assert_eq!(ids(&plan.right), [ModuleId::WorkGithub, ModuleId::WorkJira]);
        assert_eq!(ids(&plan.menu), [ModuleId::Setup]);

        // Spaces, Tabs, Panes, both Work modules and Agents off: those tabs go, More stays.
        let mut h = HostSettings::defaults();
        for m in [ModuleId::Spaces, ModuleId::Tabs, ModuleId::Panes, ModuleId::WorkGithub, ModuleId::WorkJira, ModuleId::Agents] {
            h.set_enabled(m, false);
        }
        let plan = shell(&h, Some(&full()));
        assert_eq!(plan.phone_tabs.iter().map(|t| t.tab).collect::<Vec<_>>(), [PhoneTab::More]);
        assert_eq!(plan.default_tab, PhoneTab::More);
        assert!(plan.right.is_empty() && plan.center.is_empty());
        // Everything off: More alone, and empty but for the app's own rows.
        let mut h = HostSettings::defaults();
        ModuleId::ALL.into_iter().for_each(|m| h.set_enabled(m, false));
        let plan = shell(&h, None);
        assert_eq!(plan.phone_tabs.len(), 1);
        assert!(plan.phone_tabs[0].modules.is_empty());

        // The person's order orders each tab and column; unavailable modules are still placed.
        let mut h = HostSettings::defaults();
        h.move_module(ModuleId::Setup, 0);
        h.move_module(ModuleId::WorkJira, 0);
        let plan = shell(&h, Some(&facts("hc=no\ngh=no\ntwg=no\ngit=no\ncswap=no")));
        assert_eq!(ids(&plan.phone_tabs.iter().find(|t| t.tab == PhoneTab::More).unwrap().modules)[0], ModuleId::Setup);
        assert_eq!(ids(&plan.right), [ModuleId::WorkJira, ModuleId::WorkGithub]);
        assert!(plan.right.iter().all(|m| m.state == ModuleState::Unavailable));

        // `side_panel` off: that module opens from the menu (a sheet), not beside the pane.
        let mut h = HostSettings::defaults();
        assert!(h.set_value(ModuleId::Changes, "side_panel", "false"));
        let plan = shell(&h, Some(&full()));
        assert_eq!(ids(&plan.side), [ModuleId::Files]);
        assert_eq!(ids(&plan.menu), [ModuleId::Changes, ModuleId::Setup]);
        assert_eq!(ids(&plan.phone_tabs[3].modules), [ModuleId::Account, ModuleId::Files, ModuleId::Changes, ModuleId::Setup], "a phone has no side panel");
    }
    #[test]
    fn work_is_a_sheet_in_portrait_and_narrow_windows() {
        // iPad Pro 11" portrait and landscape (the shell's area, host sidebar hidden / shown).
        assert_eq!(work_placement(834, 1150), WorkPlacement::Sheet);
        assert_eq!(work_placement(874, 790), WorkPlacement::Column);
        // iPad Pro 13" portrait, a 10" Android tablet in portrait, a landscape 7" tablet's detail pane.
        assert_eq!(work_placement(1032, 1300), WorkPlacement::Sheet);
        assert_eq!(work_placement(800, 1200), WorkPlacement::Sheet);
        assert_eq!(work_placement(600, 560), WorkPlacement::Sheet);
        assert_eq!(work_placement(WORK_COLUMN_MIN_WIDTH, WORK_COLUMN_MIN_WIDTH), WorkPlacement::Column);
        assert!(hosts_beside_host(1194, 834));
        assert!(!hosts_beside_host(834, 1194));
    }

}
