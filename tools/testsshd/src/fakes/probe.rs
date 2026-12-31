//! The fake host capability probe (#71): testsshd answers the app's exact probe command
//! (`donut_modules::PROBE_COMMAND`) with what the scenario's `capabilities` says, in the real
//! script's line format, so tests can put a host in every module state (each tool present,
//! missing, logged out, its keychain locked; a probe cut short; hostile output).
//!
//! ```json
//! "capabilities": {"gh": "locked", "twg": "logged-out", "cswap": true, "herdr_app_doc": false}
//! ```
//!
//! Unset fields follow the scenario: hc is there when the scenario has hc, the herdr-app doc when
//! its hc docs hold one, git is there (testsshd runs real git), everything else is missing.

use serde::Deserialize;

use crate::scenario::Scenario;

/// gh's or twg's state on the fake host.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    /// Installed and signed in.
    Ok,
    Missing,
    LoggedOut,
    /// Installed, signed in, but its token sits in a locked keychain (gh only).
    Locked,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Notifier {
    Running,
    Installed,
    Missing,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    /// `uname -s` (default Linux).
    #[serde(default)]
    pub os: Option<String>,
    /// brew, apt-get, dnf, … (default apt-get on Linux, brew on Darwin).
    #[serde(default)]
    pub package_manager: Option<String>,
    #[serde(default)]
    pub hc: Option<bool>,
    #[serde(default)]
    pub hc_version: Option<String>,
    /// Default: what hc 0.1.23 lists (doc.get, machine.exec, events.subscribe, …).
    #[serde(default)]
    pub hc_methods: Option<Vec<String>>,
    #[serde(default)]
    pub hc_events_docs: Option<bool>,
    #[serde(default)]
    pub herdr_app_doc: Option<bool>,
    #[serde(default)]
    pub git: Option<bool>,
    #[serde(default)]
    pub gh: Option<Tool>,
    #[serde(default)]
    pub twg: Option<Tool>,
    #[serde(default)]
    pub cswap: Option<bool>,
    #[serde(default)]
    pub claude: Option<bool>,
    #[serde(default)]
    pub notifier: Option<Notifier>,
    /// Stop after this key's line, with no `end` (a probe that timed out there).
    #[serde(default)]
    pub cut_after: Option<String>,
    /// Answer exactly this instead (hostile output). `${HEADER}` is the probe's header line.
    #[serde(default)]
    pub raw: Option<String>,
}

const HC_METHODS: &[&str] = &[
    "doc.get", "doc.set", "events.subscribe", "file.read", "machine.exec", "machine.list", "templates.list", "terminal.read",
    "terminal.run", "terminal.send",
];

const KEYS: &[&str] = &[
    "os", "pm", "hc", "hc_version", "hc_methods", "hc_events_docs", "herdr_app_doc", "git", "cswap", "claude", "notifier", "keychain",
    "gh", "gh_auth", "twg", "twg_auth",
];

impl Capabilities {
    /// Refuse fields that would make a probe the real script can't print.
    pub fn validate(&self, at: &str) -> Result<(), String> {
        if self.twg == Some(Tool::Locked) {
            return Err(format!("{at}.twg: only gh keeps its login in a keychain"));
        }
        if let Some(k) = &self.cut_after {
            if !KEYS.contains(&k.as_str()) {
                return Err(format!("{at}.cut_after: unknown key {k:?} (one of {})", KEYS.join(", ")));
            }
        }
        if self.raw.is_some() && *self != (Capabilities { raw: self.raw.clone(), ..Default::default() }) {
            return Err(format!("{at}.raw: raw output stands alone"));
        }
        Ok(())
    }
}

/// What the fake host prints for the probe command, and its exit status: the scenario's
/// capabilities, with any guided setup that finished on this testsshd applied (fakes/setup.rs).
pub fn output(sc: &Scenario) -> (Vec<u8>, u32) {
    output_for(sc, &super::setup::global().capabilities(sc))
}

/// The probe's answer for these capabilities.
pub fn output_for(sc: &Scenario, c: &Capabilities) -> (Vec<u8>, u32) {
    let c = c.clone();
    if let Some(raw) = &c.raw {
        return (raw.replace("${HEADER}", donut_modules::probe::PROBE_HEADER).into_bytes(), 0);
    }
    let os = c.os.clone().unwrap_or_else(|| "Linux".into());
    let darwin = os == "Darwin";
    let hc = c.hc.unwrap_or(sc.hc.is_some());
    let doc = sc.hc.as_ref().is_some_and(|h| h.docs.contains_key("herdr-app"));
    let gh = c.gh.unwrap_or(Tool::Missing);
    let twg = c.twg.unwrap_or(Tool::Missing);
    let yn = |b: bool| if b { "yes" } else { "no" };
    let mut lines: Vec<(&str, String)> = vec![
        ("os", os.clone()),
        ("pm", c.package_manager.clone().unwrap_or_else(|| if darwin { "brew" } else { "apt-get" }.into())),
        ("hc", yn(hc).into()),
    ];
    if hc {
        let methods = c.hc_methods.clone().unwrap_or_else(|| HC_METHODS.iter().map(|m| m.to_string()).collect());
        let has_doc_get = methods.iter().any(|m| m == "doc.get");
        lines.push(("hc_version", c.hc_version.clone().unwrap_or_else(|| "hc 0.1.23".into())));
        lines.push(("hc_methods", methods.join(" ")));
        lines.push(("hc_events_docs", yn(c.hc_events_docs.unwrap_or(true)).into()));
        lines.push(("herdr_app_doc", yn(has_doc_get && c.herdr_app_doc.unwrap_or(doc)).into()));
    }
    lines.push(("git", yn(c.git.unwrap_or(true)).into()));
    lines.push(("cswap", yn(c.cswap.unwrap_or(sc.cswap.is_some())).into()));
    lines.push(("claude", yn(c.claude.unwrap_or(false)).into()));
    let notifier = match c.notifier.unwrap_or(Notifier::Missing) {
        Notifier::Running => "running",
        Notifier::Installed => "installed",
        Notifier::Missing => "no",
    };
    lines.push(("notifier", notifier.into()));
    if darwin {
        lines.push(("keychain", if gh == Tool::Locked { "locked" } else { "unlocked" }.into()));
    }
    lines.push(("gh", yn(gh != Tool::Missing).into()));
    match gh {
        Tool::Missing => {}
        Tool::Ok => lines.push(("gh_auth", "ok".into())),
        Tool::LoggedOut => lines.push(("gh_auth", "logged-out".into())),
        Tool::Locked => lines.push(("gh_auth", "locked".into())),
    }
    lines.push(("twg", yn(twg != Tool::Missing).into()));
    match twg {
        Tool::Missing => {}
        Tool::Ok => lines.push(("twg_auth", "ok".into())),
        Tool::LoggedOut | Tool::Locked => lines.push(("twg_auth", "logged-out".into())),
    }
    let mut out = format!("{}\n", donut_modules::probe::PROBE_HEADER);
    for (k, v) in &lines {
        out.push_str(&format!("{k}={v}\n"));
        if c.cut_after.as_deref() == Some(*k) {
            return (out.into_bytes(), 124);
        }
    }
    out.push_str("end\n");
    (out.into_bytes(), 0)
}

/// The modules' states the scenario's fake probe gives with default settings, for its
/// `expect.modules`: `{"<state>": ["<module id>", …]}` with states ready, unavailable, checking.
/// Also `"setup": {"<module id>": "<action>"}` for the unavailable ones that name an action.
pub fn check_expect(sc: &Scenario) -> Result<(), String> {
    let Some(want) = sc.expect.get("modules") else { return Ok(()) };
    let want = want.as_object().ok_or("expect.modules: an object")?;
    let facts = donut_modules::parse_probe(&output(sc).0, 1).map_err(|_| "the fake probe's output isn't a probe".to_string())?;
    let all = donut_modules::statuses(&donut_modules::HostSettings::defaults(), Some(&facts));
    for (k, v) in want {
        match k.as_str() {
            "ready" | "unavailable" | "checking" => {
                let state = match k.as_str() {
                    "ready" => donut_modules::ModuleState::Ready,
                    "unavailable" => donut_modules::ModuleState::Unavailable,
                    _ => donut_modules::ModuleState::Checking,
                };
                let mut got: Vec<&str> = all.iter().filter(|s| s.state == state).map(|s| s.id.as_str()).collect();
                let mut exp: Vec<&str> = v.as_array().ok_or("a list of module ids")?.iter().filter_map(|x| x.as_str()).collect();
                got.sort();
                exp.sort();
                if got != exp {
                    return Err(format!("{}: {k} modules {got:?}, expected {exp:?}", sc.name));
                }
            }
            "setup" => {
                for (id, action) in v.as_object().ok_or("expect.modules.setup: an object")? {
                    let s = all.iter().find(|s| s.id.as_str() == id).ok_or(format!("expect.modules.setup: no module {id}"))?;
                    if s.setup != action.as_str() {
                        return Err(format!("{}: {id}'s setup action is {:?}, expected {action}", sc.name, s.setup));
                    }
                }
            }
            "os" => {
                if facts.os.as_deref() != v.as_str() {
                    return Err(format!("{}: os {:?}, expected {v}", sc.name, facts.os));
                }
            }
            other => return Err(format!("expect.modules.{other}: unknown (ready, unavailable, checking, setup, os)")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_modules::{AuthState, ModuleId, ModuleState};
    use std::path::Path;

    fn scenario(json: &str) -> Scenario {
        crate::scenario::load_str("t", json, Path::new("."), None, Path::new("/tmp/donut-fake-probe")).unwrap()
    }

    fn facts(sc: &Scenario) -> donut_modules::HostFacts {
        donut_modules::parse_probe(&output(sc).0, 1).unwrap()
    }

    #[test]
    fn defaults_follow_the_scenario() {
        let f = facts(&scenario(r#"{"description": "x", "hc": {"docs": {"herdr-app": {"spaces": []}}}}"#));
        assert!(f.complete);
        assert_eq!((f.hc, f.herdr_app_doc, f.git, f.gh, f.twg, f.cswap), (Some(true), Some(true), Some(true), Some(false), Some(false), Some(false)));
        assert_eq!(f.os.as_deref(), Some("Linux"));
        let f = facts(&scenario(r#"{"description": "x"}"#));
        assert_eq!((f.hc, f.herdr_app_doc), (Some(false), None), "no hc in the scenario, none on the fake host");
        let f = facts(&scenario(r#"{"description": "x", "hc": {}}"#));
        assert_eq!(f.herdr_app_doc, Some(false));
    }

    #[test]
    fn every_tool_state() {
        let f = facts(&scenario(r#"{"description": "x", "hc": {}, "capabilities": {"os": "Darwin", "gh": "locked", "twg": "logged-out", "cswap": true, "notifier": "installed"}}"#));
        assert_eq!((f.gh_auth, f.keychain_locked, f.twg_auth), (Some(AuthState::KeychainLocked), Some(true), Some(AuthState::LoggedOut)));
        assert_eq!(f.package_manager.as_deref(), Some("brew"));
        assert_eq!(f.notifier, Some(donut_modules::NotifierState::Installed));
        let f = facts(&scenario(r#"{"description": "x", "hc": {}, "capabilities": {"gh": "ok", "twg": "ok", "hc_methods": ["terminal.run"]}}"#));
        assert_eq!((f.gh_auth, f.twg_auth, f.keychain_locked), (Some(AuthState::Ok), Some(AuthState::Ok), None));
        assert_eq!(f.herdr_app_doc, Some(false), "no doc.get, no doc");
        let st = donut_modules::status(&donut_modules::HostSettings::defaults(), Some(&f), ModuleId::Spaces);
        assert_eq!(st.setup, Some("update-hc"));
    }

    #[test]
    fn cut_short_and_raw() {
        let sc = scenario(r#"{"description": "x", "hc": {}, "capabilities": {"cut_after": "git"}}"#);
        assert_eq!(output(&sc).1, 124);
        let f = facts(&sc);
        assert!(!f.complete);
        assert_eq!((f.git, f.gh), (Some(true), None));
        let st = donut_modules::status(&donut_modules::HostSettings::defaults(), Some(&f), ModuleId::WorkGithub);
        assert_eq!(st.state, ModuleState::Checking);
        let sc = scenario(r#"{"description": "x", "capabilities": {"raw": "junk\n${HEADER}\ngit=yes\nend\n"}}"#);
        assert_eq!(facts(&sc).git, Some(true));
    }

    #[test]
    fn bad_capabilities_are_refused() {
        for (json, why) in [
            (r#"{"description": "x", "capabilities": {"twg": "locked"}}"#, "only gh"),
            (r#"{"description": "x", "capabilities": {"cut_after": "nope"}}"#, "unknown key"),
            (r#"{"description": "x", "capabilities": {"raw": "x", "gh": "ok"}}"#, "stands alone"),
            (r#"{"description": "x", "capabilities": {"gh": "maybe"}}"#, "unknown variant"),
            (r#"{"description": "x", "capabilities": {"bogus": 1}}"#, "unknown field"),
        ] {
            let e = crate::scenario::load_str("t", json, Path::new("."), None, Path::new("/tmp/x")).unwrap_err();
            assert!(e.0.contains(why), "{json}: {e}");
        }
    }
}
