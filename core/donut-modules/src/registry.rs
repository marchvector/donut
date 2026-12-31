//! The module registry: every part of the app a person can turn on or off, with its stable id,
//! its settings (mirroring herdr-app's `main-plus` layout options) and the host capabilities it
//! needs. Adding a module is one entry in [`REGISTRY`] plus its placeholder view on each app.

use crate::probe::{AuthState, HostFacts, NotifierState};

/// A module's stable id. The string form ([`ModuleId::as_str`]) is what the apps and the stored
/// settings use; it never changes once shipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModuleId {
    Spaces,
    Agents,
    Tabs,
    Panes,
    Account,
    Files,
    Changes,
    WorkGithub,
    WorkJira,
    Setup,
}

impl ModuleId {
    /// Every module, in the registry's default order.
    pub const ALL: [ModuleId; 10] = [
        ModuleId::Spaces,
        ModuleId::Agents,
        ModuleId::Tabs,
        ModuleId::Panes,
        ModuleId::Account,
        ModuleId::Files,
        ModuleId::Changes,
        ModuleId::WorkGithub,
        ModuleId::WorkJira,
        ModuleId::Setup,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ModuleId::Spaces => "spaces",
            ModuleId::Agents => "agents",
            ModuleId::Tabs => "tabs",
            ModuleId::Panes => "panes",
            ModuleId::Account => "account",
            ModuleId::Files => "files",
            ModuleId::Changes => "changes",
            ModuleId::WorkGithub => "work-github",
            ModuleId::WorkJira => "work-jira",
            ModuleId::Setup => "setup",
        }
    }

    pub fn parse(s: &str) -> Option<ModuleId> {
        ModuleId::ALL.into_iter().find(|m| m.as_str() == s)
    }

    pub fn spec(self) -> &'static ModuleSpec {
        REGISTRY.iter().find(|s| s.id == self).expect("every module id has a registry entry")
    }
}

/// Something a module needs from the host, learned by the probe ([`crate::probe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// herdr's `hc` is installed.
    Hc,
    /// hc answers `doc.get` (layout docs).
    HcDocGet,
    /// hc answers `machine.exec` (commands on other machines).
    HcMachineExec,
    /// hc's `events.subscribe` takes `docs` (live layout updates).
    HcEventsDocs,
    /// The host has a `herdr-app` doc (herdr-app's spaces and tabs).
    HerdrAppDoc,
    Git,
    /// The GitHub CLI is installed.
    Gh,
    /// `gh auth status` passes.
    GhAuth,
    /// Atlassian's `twg` CLI is installed (looked up in a login shell).
    Twg,
    /// twg has a saved login.
    TwgAuth,
    Cswap,
    Claude,
    /// donut-notifier is running (push notifications).
    Notifier,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Hc => "hc",
            Capability::HcDocGet => "hc.doc-get",
            Capability::HcMachineExec => "hc.machine-exec",
            Capability::HcEventsDocs => "hc.events-docs",
            Capability::HerdrAppDoc => "herdr-app-doc",
            Capability::Git => "git",
            Capability::Gh => "gh",
            Capability::GhAuth => "gh.auth",
            Capability::Twg => "twg",
            Capability::TwgAuth => "twg.auth",
            Capability::Cswap => "cswap",
            Capability::Claude => "claude",
            Capability::Notifier => "notifier",
        }
    }

    /// What the probe says about it: Some(true) met, Some(false) not, None not known (no probe
    /// yet, or the probe was cut short before reaching it).
    pub fn met(self, f: &HostFacts) -> Option<bool> {
        let method = |m: &str| f.hc_methods.as_ref().map(|v| v.iter().any(|x| x == m));
        // A missing tool can't be logged in: its auth is known to be unmet.
        let auth = |tool: Option<bool>, auth: Option<AuthState>| match (tool, auth) {
            (Some(false), _) => Some(false),
            (_, Some(a)) => Some(a == AuthState::Ok),
            _ => None,
        };
        // hc's own facts are only asked when hc is there.
        let of_hc = |v: Option<bool>| if f.hc == Some(false) { Some(false) } else { v };
        match self {
            Capability::Hc => f.hc,
            Capability::HcDocGet => of_hc(method("doc.get")),
            Capability::HcMachineExec => of_hc(method("machine.exec")),
            Capability::HcEventsDocs => of_hc(f.hc_events_docs),
            Capability::HerdrAppDoc => of_hc(f.herdr_app_doc),
            Capability::Git => f.git,
            Capability::Gh => f.gh,
            Capability::GhAuth => auth(f.gh, f.gh_auth),
            Capability::Twg => f.twg,
            Capability::TwgAuth => auth(f.twg, f.twg_auth),
            Capability::Cswap => f.cswap,
            Capability::Claude => f.claude,
            Capability::Notifier => f.notifier.map(|n| n == NotifierState::Running),
        }
    }

    /// What to tell the person when it isn't met, and the setup action that would fix it (the
    /// actions themselves are slice 33; these ids are stable).
    pub fn missing(self, f: &HostFacts) -> (String, Option<&'static str>) {
        let (hint, setup): (&str, Option<&'static str>) = match self {
            Capability::Hc => ("herdr (hc) isn't installed on this host", Some("install-hc")),
            Capability::HcDocGet => ("this host's hc is too old for layouts (no doc.get): update hc", Some("update-hc")),
            Capability::HcMachineExec => ("this host's hc can't run commands on other machines (no machine.exec): update hc", Some("update-hc")),
            Capability::HcEventsDocs => ("this host's hc can't follow layout changes live: update hc", Some("update-hc")),
            Capability::HerdrAppDoc => ("no herdr-app layout on this host yet: open herdr-app there once", None),
            Capability::Git => ("git isn't installed on this host", Some("install-git")),
            Capability::Gh => ("the GitHub CLI (gh) isn't installed on this host", Some("install-gh")),
            Capability::GhAuth if f.gh_auth == Some(AuthState::KeychainLocked) => {
                ("gh can't read its login: the host's keychain is locked. Unlock it on the host (or sign in to gh again)", Some("unlock-keychain"))
            }
            Capability::GhAuth => ("gh isn't signed in on this host", Some("gh-login")),
            Capability::Twg => ("Atlassian's twg CLI isn't installed on this host", Some("install-twg")),
            Capability::TwgAuth => ("twg isn't signed in on this host", Some("twg-login")),
            Capability::Cswap => ("cswap isn't installed on this host", None),
            Capability::Claude => ("Claude Code isn't installed on this host", Some("install-claude")),
            Capability::Notifier if f.notifier == Some(NotifierState::Installed) => ("donut-notifier is installed but not running", Some("start-notifier")),
            Capability::Notifier => ("donut-notifier isn't installed on this host", Some("install-notifier")),
        };
        (hint.to_owned(), setup)
    }
}

/// Where a module sits on a phone: one of the four bottom-bar tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneTab {
    Spaces,
    Agents,
    Work,
    More,
}

impl PhoneTab {
    pub const ALL: [PhoneTab; 4] = [PhoneTab::Spaces, PhoneTab::Agents, PhoneTab::Work, PhoneTab::More];

    pub fn title(self) -> &'static str {
        match self {
            PhoneTab::Spaces => "Spaces",
            PhoneTab::Agents => "Agents",
            PhoneTab::Work => "Work",
            PhoneTab::More => "More",
        }
    }
}

/// Where a module sits on an iPad or a large Android screen (main-plus's three columns).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// The sidebar: spaces, agents, the account card.
    Left,
    /// The tab strip and the terminal pane.
    Center,
    /// The optional panel beside the pane (Files, Changes).
    Side,
    /// The Work panel (GitHub, Jira).
    Right,
    /// The window's menu (not a column).
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKind {
    /// One of `choices`.
    Choice,
    /// On or off (stored as `"true"` / `"false"`).
    Switch,
    /// A list of names, stored as one string, `", "`-separated (`""` is none).
    List(ListItem),
}

/// What a list setting holds; every item must be one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListItem {
    /// A GitHub repo, `owner/name`.
    Repo,
    /// A Jira project key, `ABC` (stored upper-case).
    ProjectKey,
}

/// Most items a list setting keeps.
pub const MAX_LIST_ITEMS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub value: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: SettingKind,
    /// Choice: the values allowed (in display order). Switch: empty.
    pub choices: &'static [Choice],
    /// A choice's value, or `"true"` / `"false"`.
    pub default: &'static str,
}

impl SettingSpec {
    /// Whether `v` is a value this setting takes.
    pub fn accepts(&self, v: &str) -> bool {
        self.normalize(v).is_some()
    }

    /// `v` as this setting stores it, or None when it doesn't take it. A list is split on commas,
    /// spaces and newlines, each item checked, duplicates dropped, then joined with `", "`.
    pub fn normalize(&self, v: &str) -> Option<String> {
        match self.kind {
            SettingKind::Choice => self.choices.iter().any(|c| c.value == v).then(|| v.to_owned()),
            SettingKind::Switch => (v == "true" || v == "false").then(|| v.to_owned()),
            SettingKind::List(item) => {
                if v.len() > 8192 {
                    return None;
                }
                let mut out: Vec<String> = Vec::new();
                for raw in v.split([',', ' ', '\n', '\t']).filter(|x| !x.is_empty()) {
                    let it = match item {
                        ListItem::Repo => crate::github::valid_repo(raw).then(|| raw.to_owned()),
                        ListItem::ProjectKey => Some(raw.to_ascii_uppercase()).filter(|k| crate::jira::valid_project(k)),
                    }?;
                    if !out.iter().any(|o| o.eq_ignore_ascii_case(&it)) {
                        out.push(it);
                    }
                }
                (out.len() <= MAX_LIST_ITEMS).then(|| out.join(", "))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleSpec {
    pub id: ModuleId,
    pub title: &'static str,
    /// One line on what it shows.
    pub summary: &'static str,
    pub default_enabled: bool,
    pub settings: &'static [SettingSpec],
    /// Every capability must be met for the module to work; the first unmet one is the hint.
    pub requires: &'static [Capability],
    pub phone: PhoneTab,
    pub wide: Column,
}

impl ModuleSpec {
    pub fn setting(&self, key: &str) -> Option<&'static SettingSpec> {
        self.settings.iter().find(|s| s.key == key)
    }
}

const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label }
}

const fn switch(key: &'static str, label: &'static str, description: &'static str, on: bool) -> SettingSpec {
    SettingSpec { key, label, description, kind: SettingKind::Switch, choices: &[], default: if on { "true" } else { "false" } }
}

const LAYOUT: &[Capability] = &[Capability::Hc, Capability::HcDocGet, Capability::HerdrAppDoc];

/// Every module, in the default order. Settings mirror main-plus's layout options and the mods
/// behind it (nest-side, sheet-tabs, sheet-pane, cswap, files, changes, github).
pub const REGISTRY: &[ModuleSpec] = &[
    ModuleSpec {
        id: ModuleId::Spaces,
        title: "Spaces",
        summary: "herdr-app's spaces, each with its folder and tabs",
        default_enabled: true,
        settings: &[
            SettingSpec {
                key: "space_tabs",
                label: "Tabs in the list",
                description: "Whether a space lists its tabs under it. On tap: the tab count on a space's row opens and closes its list.",
                kind: SettingKind::Choice,
                choices: &[choice("click", "On tap"), choice("always", "Always"), choice("off", "Off")],
                default: "click",
            },
            SettingSpec {
                key: "space_marks",
                label: "Space marks",
                description: "How spaces are marked in the list.",
                kind: SettingKind::Choice,
                choices: &[choice("color", "Colour"), choice("letter", "Letter")],
                default: "color",
            },
        ],
        requires: LAYOUT,
        phone: PhoneTab::Spaces,
        wide: Column::Left,
    },
    ModuleSpec {
        id: ModuleId::Agents,
        title: "Agents",
        summary: "Every agent on the host, the ones that need you first",
        default_enabled: true,
        settings: &[
            SettingSpec {
                key: "sort",
                label: "Sort",
                description: "Agents by priority (needs you, working, idle) or grouped by their space.",
                kind: SettingKind::Choice,
                choices: &[choice("priority", "Priority"), choice("space", "By space")],
                default: "priority",
            },
            SettingSpec {
                key: "helpers",
                label: "Helpers",
                description: "How an agent's helpers start in the list. Your own folds are kept.",
                kind: SettingKind::Choice,
                choices: &[choice("show", "Show"), choice("folded", "Folded")],
                default: "show",
            },
        ],
        requires: &[Capability::Hc],
        phone: PhoneTab::Agents,
        wide: Column::Left,
    },
    ModuleSpec {
        id: ModuleId::Tabs,
        title: "Tabs",
        summary: "A space's tabs, as herdr-app's tab strip",
        default_enabled: true,
        settings: &[switch("split_panes", "Split panes", "List a split tab's panes under it.", true)],
        requires: LAYOUT,
        phone: PhoneTab::Spaces,
        wide: Column::Center,
    },
    ModuleSpec {
        id: ModuleId::Panes,
        title: "Panes",
        summary: "A tab's terminals in their split layout",
        default_enabled: true,
        settings: &[SettingSpec {
            key: "layout",
            label: "Layout",
            description: "Show a split tab as its split (large screens), or one pane at a time.",
            kind: SettingKind::Choice,
            choices: &[choice("split", "Split"), choice("single", "One at a time")],
            default: "split",
        }],
        requires: LAYOUT,
        phone: PhoneTab::Spaces,
        wide: Column::Center,
    },
    ModuleSpec {
        id: ModuleId::Account,
        title: "Account",
        summary: "The Claude account card (cswap)",
        default_enabled: true,
        settings: &[SettingSpec {
            key: "account_card",
            label: "Account",
            description: "Which account the card shows: the one the selected session uses, or this host's.",
            kind: SettingKind::Choice,
            choices: &[choice("session", "Session"), choice("local", "This host")],
            default: "session",
        }],
        requires: &[Capability::Cswap],
        phone: PhoneTab::More,
        wide: Column::Left,
    },
    ModuleSpec {
        id: ModuleId::Files,
        title: "Files",
        summary: "Browse and edit the host's files",
        default_enabled: true,
        settings: &[
            switch("hidden", "Hidden files", "Show files whose names start with a dot.", false),
            switch("side_panel", "Beside the pane", "On large screens, open Files beside the terminal pane; off, it opens from the menu.", true),
        ],
        requires: &[],
        phone: PhoneTab::More,
        wide: Column::Side,
    },
    ModuleSpec {
        id: ModuleId::Changes,
        title: "Changes",
        summary: "The git changes in the selected space's folder",
        default_enabled: true,
        settings: &[switch("side_panel", "Beside the pane", "On large screens, open Changes beside the terminal pane; off, it opens from the menu.", true)],
        requires: &[Capability::Git],
        phone: PhoneTab::More,
        wide: Column::Side,
    },
    ModuleSpec {
        id: ModuleId::WorkGithub,
        title: "GitHub",
        summary: "Pull requests and issues, through the host's gh login",
        default_enabled: true,
        settings: &[SettingSpec {
            key: "show",
            label: "Show",
            description: "What the GitHub tab lists.",
            kind: SettingKind::Choice,
            choices: &[choice("both", "PRs and issues"), choice("prs", "Pull requests"), choice("issues", "Issues")],
            default: "both",
        }, SettingSpec {
            key: "watch",
            label: "Watched repos",
            description: "The repos the Watched view lists, as owner/name, separated by commas.",
            kind: SettingKind::List(ListItem::Repo),
            choices: &[],
            default: "",
        }],
        requires: &[Capability::Gh, Capability::GhAuth],
        phone: PhoneTab::Work,
        wide: Column::Right,
    },
    ModuleSpec {
        id: ModuleId::WorkJira,
        title: "Jira",
        summary: "Your issues and the sprint, through the host's twg login",
        default_enabled: true,
        settings: &[SettingSpec {
            key: "scope",
            label: "Show",
            description: "The view the Jira tab opens on: your open issues, the open sprint, or everything open.",
            kind: SettingKind::Choice,
            choices: &[choice("mine", "My issues"), choice("sprint", "Sprint"), choice("all", "Everything open")],
            default: "mine",
        }, SettingSpec {
            key: "projects",
            label: "Sprint projects",
            description: "The project keys the Sprint view covers (none: every open sprint), separated by commas.",
            kind: SettingKind::List(ListItem::ProjectKey),
            choices: &[],
            default: "",
        }],
        requires: &[Capability::Twg, Capability::TwgAuth],
        phone: PhoneTab::Work,
        wide: Column::Right,
    },
    ModuleSpec {
        id: ModuleId::Setup,
        title: "Host setup",
        summary: "What this host is missing, and how to add it",
        default_enabled: true,
        settings: &[],
        requires: &[],
        phone: PhoneTab::More,
        wide: Column::Menu,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_has_one_entry_and_ids_round_trip() {
        assert_eq!(REGISTRY.len(), ModuleId::ALL.len());
        for (i, id) in ModuleId::ALL.into_iter().enumerate() {
            assert_eq!(REGISTRY[i].id, id, "the registry is in ModuleId::ALL order");
            assert_eq!(ModuleId::parse(id.as_str()), Some(id));
            assert_eq!(REGISTRY.iter().filter(|s| s.id == id).count(), 1);
        }
        assert_eq!(ModuleId::parse("Spaces"), None, "ids are exact");
        assert_eq!(ModuleId::parse("company"), None, "the org view is gone (#70)");
    }

    #[test]
    fn the_ids_are_the_shipped_ones() {
        let ids: Vec<&str> = ModuleId::ALL.iter().map(|m| m.as_str()).collect();
        assert_eq!(ids, ["spaces", "agents", "tabs", "panes", "account", "files", "changes", "work-github", "work-jira", "setup"]);
    }

    #[test]
    fn settings_are_well_formed() {
        for m in REGISTRY {
            let mut keys: Vec<&str> = m.settings.iter().map(|s| s.key).collect();
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), m.settings.len(), "{}: duplicate setting keys", m.id.as_str());
            for s in m.settings {
                assert!(s.accepts(s.default), "{}.{}: the default {:?} isn't allowed", m.id.as_str(), s.key, s.default);
                assert!(!s.label.is_empty() && !s.description.is_empty());
                assert!(s.key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'), "{}", s.key);
                match s.kind {
                    SettingKind::Choice => assert!(s.choices.len() >= 2),
                    SettingKind::Switch => assert!(s.choices.is_empty() && !s.accepts("on")),
                    SettingKind::List(_) => assert!(s.choices.is_empty() && s.accepts("")),
                }
            }
        }
    }

    #[test]
    fn main_plus_options_are_mirrored() {
        let get = |id: ModuleId, k: &str| id.spec().setting(k).unwrap_or_else(|| panic!("{} has no {k}", id.as_str()));
        let values = |s: &SettingSpec| s.choices.iter().map(|c| c.value).collect::<Vec<_>>();
        assert_eq!(values(get(ModuleId::Spaces, "space_tabs")), ["click", "always", "off"]);
        assert_eq!(get(ModuleId::Spaces, "space_tabs").default, "click");
        assert_eq!(values(get(ModuleId::Agents, "helpers")), ["show", "folded"]);
        assert_eq!(values(get(ModuleId::Agents, "sort")), ["priority", "space"]);
        assert_eq!(get(ModuleId::Tabs, "split_panes").default, "true");
        assert_eq!(values(get(ModuleId::Account, "account_card")), ["session", "local"]);
    }

    #[test]
    fn list_settings_normalize_and_refuse_bad_items() {
        let watch = ModuleId::WorkGithub.spec().setting("watch").unwrap();
        assert_eq!(watch.normalize(" acme/rocket,acme/fuel\nACME/rocket ").as_deref(), Some("acme/rocket, acme/fuel"));
        assert_eq!(watch.normalize("").as_deref(), Some(""));
        for bad in ["acme", "acme/rocket;rm", "acme/../x", "a/b/c", "$(x)/y"] {
            assert_eq!(watch.normalize(bad), None, "{bad}");
        }
        let many: Vec<String> = (0..=MAX_LIST_ITEMS).map(|i| format!("o/r{i}")).collect();
        assert_eq!(watch.normalize(&many.join(",")), None);
        let keys = ModuleId::WorkJira.spec().setting("projects").unwrap();
        assert_eq!(keys.normalize("rock, FUEL").as_deref(), Some("ROCK, FUEL"));
        assert_eq!(keys.normalize("rock-1"), None);
    }
}
