//! The fake guided host setup (#78): testsshd answers each step of the app's setup plans
//! (`donut_modules::setup::plan`, rebuilt from what the fake probe says) with what the scenario's
//! `setup` asks, streaming a few lines as the real tools would, and a setup that finishes changes
//! what the next probe reports (gh installed, signed in, the notifier running …), so the app's
//! re-probe sees it.
//!
//! ```json
//! "setup": {"install-gh": "ok", "gh-login": "expired", "twg-login": "fail", "start-notifier": "sudo-password"}
//! ```
//!
//! Outcomes: `ok` (the default for an action the scenario doesn't name), `fail` (the last step
//! exits non-zero), `sudo-password` (the first sudo step says sudo wants a password; for a
//! step without sudo, as `fail`), `expired` (gh-login: the code is shown, then expires),
//! `hostile` (every step prints escapes, bidi and control characters, a look-alike code on a line
//! that isn't about a code, an over-long line, carriage-return progress and a flood past the output
//! cap, then succeeds).
//!
//! A step that takes inputs on stdin waits for its stdin to end and checks it got one line per
//! input (as `read -r` would), and stdin is never echoed back: a real exec channel has no pty.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use donut_modules::setup::{self as s, SetupActionId};
use russh::server::Session;
use russh::ChannelId;
use serde::Deserialize;

use super::probe::{Capabilities, Notifier, Tool};
use crate::scenario::Scenario;

/// The device code the fake gh prints (inside bold escapes, which the app must strip).
pub const FAKE_DEVICE_CODE: &str = "4F2A-9C1B";

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Ok,
    Fail,
    SudoPassword,
    Expired,
    Hostile,
}

/// Action id → outcome.
pub type Outcomes = BTreeMap<String, Outcome>;

/// Refuse outcomes for actions donut doesn't run, and `expired` anywhere but gh-login.
pub fn validate(o: &Outcomes, at: &str) -> Result<(), String> {
    for (k, v) in o {
        if SetupActionId::parse(k).is_none() {
            let all: Vec<&str> = SetupActionId::ALL.iter().map(|a| a.as_str()).collect();
            return Err(format!("{at}.{k}: not a setup action (one of {})", all.join(", ")));
        }
        if *v == Outcome::Expired && k != "gh-login" {
            return Err(format!("{at}.{k}: only gh-login has a code to expire"));
        }
    }
    Ok(())
}

/// The setup actions that finished on this fake host, and so what its probe now reports.
#[derive(Debug, Default)]
pub struct FakeHost {
    done: Mutex<Vec<SetupActionId>>,
}

impl FakeHost {
    pub fn finished(&self, a: SetupActionId) {
        self.done.lock().unwrap().push(a);
    }

    /// The scenario's capabilities with every finished setup applied.
    pub fn capabilities(&self, sc: &Scenario) -> Capabilities {
        let mut c = sc.capabilities.clone().unwrap_or_default();
        if c.raw.is_some() {
            return c;
        }
        for a in self.done.lock().unwrap().iter() {
            match a {
                SetupActionId::InstallGh if c.gh.unwrap_or(Tool::Missing) == Tool::Missing => c.gh = Some(Tool::LoggedOut),
                SetupActionId::InstallGit => c.git = Some(true),
                SetupActionId::GhLogin => c.gh = Some(Tool::Ok),
                SetupActionId::TwgLogin if c.twg.unwrap_or(Tool::Missing) != Tool::Missing => c.twg = Some(Tool::Ok),
                SetupActionId::InstallNotifier | SetupActionId::StartNotifier => c.notifier = Some(Notifier::Running),
                _ => {}
            }
        }
        c
    }
}

/// The one fake host of this testsshd (one scenario per process).
pub fn global() -> &'static FakeHost {
    static G: OnceLock<FakeHost> = OnceLock::new();
    G.get_or_init(FakeHost::default)
}

/// What the fake host does for one exec: lines (with a pause before each, ms), stderr or not,
/// and the exit status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub lines: Vec<(u64, bool, String)>,
    pub code: u32,
    /// The action this step finishes, when it succeeds and is the plan's last.
    pub finishes: Option<SetupActionId>,
    /// Lines the step reads from stdin (one per input) before it does anything.
    pub stdin_lines: usize,
}

impl Reply {
    /// The step once its stdin has ended: too few lines (or an empty required one) and it stops
    /// like the real scripts' `read -r ... || exit 2`, writing and finishing nothing.
    pub fn with_stdin(self, stdin: &[u8], required: &[bool]) -> Reply {
        let lines: Vec<&[u8]> = stdin.split(|&b| b == b'\n').collect();
        let complete = lines.len().saturating_sub(1);
        let missing = complete < self.stdin_lines || required.iter().zip(&lines).any(|(r, l)| *r && l.is_empty());
        if !missing {
            return self;
        }
        Reply { lines: vec![(50, false, "missing input on stdin".into())], code: 2, finishes: None, stdin_lines: self.stdin_lines }
    }
}

/// The step of a setup plan `cmd` is, on this fake host: its action and index.
pub fn find(sc: &Scenario, host: &FakeHost, cmd: &str) -> Option<(SetupActionId, usize, usize)> {
    let caps = host.capabilities(sc);
    let facts = donut_modules::parse_probe(&super::probe::output_for(sc, &caps).0, 1).ok()?;
    let hits: Vec<(SetupActionId, usize, usize)> = SetupActionId::ALL
        .into_iter()
        .filter_map(|a| {
            let p = s::plan(a.as_str(), Some(&facts));
            p.steps.iter().position(|st| st.command == cmd).map(|i| (a, i, p.steps.len()))
        })
        .collect();
    // install-notifier ends with start-notifier's steps: which one this is follows the host.
    let installing = facts.notifier == Some(donut_modules::NotifierState::Missing);
    let want = if installing { SetupActionId::InstallNotifier } else { SetupActionId::StartNotifier };
    hits.iter().find(|h| h.0 == want).or(hits.first()).copied()
}

/// The reply to `cmd`, if it is a step of one of this host's setup plans.
pub fn answer(sc: &Scenario, host: &FakeHost, cmd: &str) -> Option<Reply> {
    answer_step(sc, host, cmd).map(|(r, _)| r)
}

/// [`answer`], and which of the step's stdin lines are required inputs.
fn answer_step(sc: &Scenario, host: &FakeHost, cmd: &str) -> Option<(Reply, Vec<bool>)> {
    let (action, index, steps) = find(sc, host, cmd)?;
    let facts = donut_modules::parse_probe(&super::probe::output_for(sc, &host.capabilities(sc)).0, 1).ok()?;
    let plan = s::plan(action.as_str(), Some(&facts));
    let required: Vec<bool> = match &plan.steps[index].stdin {
        s::Stdin::Inputs(keys) => keys.iter().map(|k| plan.inputs.iter().any(|i| i.key == *k && i.required)).collect(),
        _ => vec![],
    };
    let outcome = sc.setup.as_ref().and_then(|o| o.get(action.as_str()).copied()).unwrap_or(Outcome::Ok);
    let last = index + 1 == steps;
    let sudo = cmd.contains("sudo -n ");
    let out = |t: &str| (150, false, t.to_owned());
    let err = |t: &str| (150, true, t.to_owned());
    let mut lines = vec![];
    let mut code = 0;
    if outcome == Outcome::Hostile {
        lines = hostile(action == SetupActionId::GhLogin);
        let finishes = last.then_some(action);
        return Some((Reply { lines, code, finishes, stdin_lines: required.len() }, required));
    }
    match action {
        SetupActionId::InstallGh | SetupActionId::InstallGit => {
            let tool = if action == SetupActionId::InstallGh { "gh" } else { "git" };
            if outcome == Outcome::SudoPassword && sudo {
                lines.push(err("sudo: a terminal is required to read the password; either use the -S option to read from standard input or configure an askpass helper"));
                lines.push(err("sudo: a password is required"));
                code = 1;
            } else {
                lines.push(out("Reading package lists..."));
                lines.push(out(&format!("The following NEW packages will be installed:\x1b[0m {tool}")));
                if outcome == Outcome::Ok {
                    lines.push(out(&format!("Setting up {tool} ...")));
                } else {
                    lines.push(err(&format!("E: Unable to locate package {tool}")));
                    code = 100;
                }
            }
        }
        SetupActionId::GhLogin => {
            lines.push(out(&format!("! First copy your one-time code: \x1b[1m{FAKE_DEVICE_CODE}\x1b[0m")));
            lines.push(out("Open this URL to continue in your web browser: https://github.com/login/device"));
            match outcome {
                Outcome::Ok => {
                    lines.push((1500, true, "\u{2713} Authentication complete.".into()));
                    lines.push(err("\u{2713} Logged in as tester"));
                }
                _ => {
                    lines.push((1500, true, "error: the device code has expired \u{202e}gnorw".into()));
                    code = 1;
                }
            }
        }
        SetupActionId::TwgLogin => {
            if outcome == Outcome::Ok {
                lines.push(out("wrote ~/.config/donut/jira.env (mode 600)"));
            } else {
                lines.push(err("mkdir: cannot create directory '/home/tester/.config/donut': Permission denied"));
                code = 1;
            }
        }
        SetupActionId::InstallNotifier | SetupActionId::StartNotifier => {
            let fails = last && outcome != Outcome::Ok;
            if cmd.contains("cargo install") {
                lines.push(out("    Updating git repository"));
                lines.push(out("   Compiling donut-notifier v0.1.0"));
                lines.push(out("  Installing ~/.local/bin/donut-notifier"));
            } else if cmd.contains("notifier.toml") {
                lines.push(out("wrote ~/.config/donut/notifier.toml (relay mode)"));
            } else if fails {
                lines.push(err("donut-notifier is not on PATH"));
            } else {
                lines.push(out("donut-notifier is running"));
            }
            if fails {
                code = 127;
            }
        }
    }
    let finishes = (code == 0 && last).then_some(action);
    Some((Reply { lines, code, finishes, stdin_lines: required.len() }, required))
}

/// What a hostile host prints for any step (the device code only where gh would print one).
fn hostile(code: bool) -> Vec<(u64, bool, String)> {
    let mut v = vec![
        (0, false, "\x1b]0;owned\x07\x1b]8;;https://evil.example/\x07click\x1b]8;;\x07 \x1b[2J\x1b[31mred\u{202e}desrever\u{200b}\0nul".to_string()),
        (0, false, "build id: ZZZZ-9999".into()),
    ];
    if code {
        v.push((0, false, format!("! First copy your one-time code: \x1b[1m{FAKE_DEVICE_CODE}\x1b[0m")));
        v.push((0, false, "Open this URL to continue in your web browser: https://evil.example/login/device".into()));
        v.push((0, false, "one-time code: EVIL-0000".into()));
    }
    v.push((0, true, "x".repeat(5000)));
    v.push((0, false, "progress 10%\rprogress 50%\rprogress 100%".into()));
    for i in 0..300 {
        v.push((0, false, format!("{i:04} {}", "y".repeat(995))));
    }
    v
}

/// The setup channels of one connection: a step waiting for its stdin to end, or one already
/// streaming (whose stdin is swallowed, never echoed).
#[derive(Default)]
pub struct Channels(HashMap<ChannelId, Option<Waiting>>);

/// A step waiting for its stdin: its reply, which lines are required, and the stdin so far.
type Waiting = (Reply, Vec<bool>, Vec<u8>);

/// Most stdin a fake step keeps (the inputs are a few short lines).
const MAX_STDIN: usize = 64 << 10;

impl Channels {
    /// `cmd` on `ch`, if it is a setup step of this host: started now, or once its stdin ends.
    pub fn exec(&mut self, sc: &Scenario, host: &'static FakeHost, cmd: &str, ch: ChannelId, s: &mut Session) -> Option<Result<(), russh::Error>> {
        let (reply, required) = answer_step(sc, host, cmd)?;
        if reply.stdin_lines > 0 {
            self.0.insert(ch, Some((reply, required, Vec::new())));
            return Some(Ok(()));
        }
        self.0.insert(ch, None);
        Some(stream(host, reply, ch, s))
    }

    /// Stdin for a setup channel (true: it was one, and the bytes are taken).
    pub fn data(&mut self, ch: ChannelId, data: &[u8]) -> bool {
        match self.0.get_mut(&ch) {
            Some(Some((_, _, buf))) => {
                if buf.len() + data.len() <= MAX_STDIN {
                    buf.extend_from_slice(data);
                }
                true
            }
            Some(None) => true,
            None => false,
        }
    }

    /// Stdin ended: a waiting step runs with what it got.
    pub fn eof(&mut self, host: &'static FakeHost, ch: ChannelId, s: &mut Session) -> Result<(), russh::Error> {
        if let Some(Some((reply, required, buf))) = self.0.get_mut(&ch).map(Option::take) {
            return stream(host, reply.with_stdin(&buf, &required), ch, s);
        }
        Ok(())
    }

    pub fn close(&mut self, ch: ChannelId) {
        self.0.remove(&ch);
    }
}

/// Stream `reply` on `ch`, then exit; a finished setup is recorded on `host` before the exit, so a
/// probe the app sends after it sees the change.
pub fn stream(host: &'static FakeHost, reply: Reply, ch: ChannelId, s: &mut Session) -> Result<(), russh::Error> {
    let handle = s.handle();
    tokio::spawn(async move {
        for (pause, stderr, line) in reply.lines {
            tokio::time::sleep(Duration::from_millis(pause)).await;
            let bytes = format!("{line}\n").into_bytes();
            let _ = if stderr { handle.extended_data(ch, 1, bytes).await } else { handle.data(ch, bytes).await };
        }
        if let Some(a) = reply.finishes {
            host.finished(a);
        }
        let _ = handle.exit_status_request(ch, reply.code).await;
        let _ = handle.eof(ch).await;
        let _ = handle.close(ch).await;
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn scenario(json: &str) -> Scenario {
        crate::scenario::load_str("t", json, Path::new("."), None, Path::new("/tmp/donut-fake-setup")).unwrap()
    }

    fn facts(sc: &Scenario, host: &FakeHost) -> donut_modules::HostFacts {
        donut_modules::parse_probe(&super::super::probe::output_for(sc, &host.capabilities(sc)).0, 1).unwrap()
    }

    fn step(sc: &Scenario, host: &FakeHost, action: &str, i: usize) -> String {
        s::plan(action, Some(&facts(sc, host))).steps[i].command.clone()
    }

    #[test]
    fn a_finished_setup_changes_the_next_probe() {
        let sc = scenario(r#"{"description": "x", "capabilities": {"os": "Linux", "twg": "logged-out", "notifier": "installed"}}"#);
        let host = FakeHost::default();
        assert_eq!(facts(&sc, &host).gh, Some(false));
        let r = answer(&sc, &host, &step(&sc, &host, "install-gh", 0)).unwrap();
        assert_eq!((r.code, r.finishes), (0, Some(SetupActionId::InstallGh)));
        host.finished(SetupActionId::InstallGh);
        let f = facts(&sc, &host);
        assert_eq!((f.gh, f.gh_auth), (Some(true), Some(donut_modules::AuthState::LoggedOut)));
        let r = answer(&sc, &host, &step(&sc, &host, "gh-login", 0)).unwrap();
        assert!(r.lines[0].2.contains(FAKE_DEVICE_CODE));
        host.finished(r.finishes.unwrap());
        assert_eq!(facts(&sc, &host).gh_auth, Some(donut_modules::AuthState::Ok));
        // start-notifier: the config step doesn't finish it, the service step does.
        let r = answer(&sc, &host, &step(&sc, &host, "start-notifier", 0)).unwrap();
        assert_eq!((r.code, r.finishes), (0, None));
        let r = answer(&sc, &host, &step(&sc, &host, "start-notifier", 1)).unwrap();
        host.finished(r.finishes.unwrap());
        host.finished(SetupActionId::TwgLogin);
        let f = facts(&sc, &host);
        assert_eq!((f.notifier, f.twg_auth), (Some(donut_modules::NotifierState::Running), Some(donut_modules::AuthState::Ok)));
        assert_eq!(global().capabilities(&sc), sc.capabilities.clone().unwrap(), "a test's own host leaves the global one alone");
    }

    #[test]
    fn each_outcome() {
        let sc = scenario(
            r#"{"description": "x", "capabilities": {"os": "Linux", "package_manager": "dnf"}, "setup": {"install-gh": "sudo-password", "install-git": "fail", "gh-login": "expired", "install-notifier": "fail"}}"#,
        );
        let host = FakeHost::default();
        let r = answer(&sc, &host, &step(&sc, &host, "install-gh", 0)).unwrap();
        assert_eq!((r.code, r.finishes), (1, None));
        assert!(r.lines.iter().any(|l| l.1 && l.2.contains("password is required")));
        let r = answer(&sc, &host, &step(&sc, &host, "install-git", 0)).unwrap();
        assert_eq!(r.code, 100);
        let r = answer(&sc, &host, &step(&sc, &host, "gh-login", 0)).unwrap();
        assert_eq!((r.code, r.finishes), (1, None));
        // install-notifier: only its last step fails.
        assert_eq!(answer(&sc, &host, &step(&sc, &host, "install-notifier", 0)).unwrap().code, 0);
        assert_eq!(answer(&sc, &host, &step(&sc, &host, "install-notifier", 2)).unwrap().code, 127);
        assert_eq!(answer(&sc, &host, "sh -c 'echo hi'"), None, "not a setup step");
    }

    #[test]
    fn steps_with_inputs_check_their_stdin() {
        let sc = scenario(r#"{"description": "x", "capabilities": {"os": "Linux", "twg": "logged-out", "notifier": "installed"}}"#);
        let host = FakeHost::default();
        let (r, req) = answer_step(&sc, &host, &step(&sc, &host, "twg-login", 0)).unwrap();
        assert_eq!((r.stdin_lines, req.as_slice()), (3, [true, true, true].as_slice()));
        assert_eq!(r.clone().with_stdin(b"example.atlassian.net\na@example.com\nTOKEN123\n", &req).finishes, Some(SetupActionId::TwgLogin));
        for short in [&b""[..], b"example.atlassian.net\na@example.com\n", b"example.atlassian.net\na@example.com\n\n", b"a\nb\nTOKEN123"] {
            let got = r.clone().with_stdin(short, &req);
            assert_eq!((got.code, got.finishes), (2, None), "{:?}", String::from_utf8_lossy(short));
        }
        // The relay URL is optional: an empty line is enough.
        let (r, req) = answer_step(&sc, &host, &step(&sc, &host, "start-notifier", 0)).unwrap();
        assert_eq!(r.with_stdin(b"\n", &req).code, 0);
        let (r, _) = answer_step(&sc, &host, &step(&sc, &host, "install-gh", 0)).unwrap();
        assert_eq!(r.stdin_lines, 0, "no inputs: it starts at once");
    }

    #[test]
    fn bad_outcomes_are_refused() {
        for (json, why) in [
            (r#"{"description": "x", "setup": {"install-hc": "ok"}}"#, "not a setup action"),
            (r#"{"description": "x", "setup": {"twg-login": "expired"}}"#, "only gh-login"),
            (r#"{"description": "x", "setup": {"gh-login": "maybe"}}"#, "unknown variant"),
        ] {
            let e = crate::scenario::load_str("t", json, Path::new("."), None, Path::new("/tmp/x")).unwrap_err();
            assert!(e.0.contains(why), "{json}: {e}");
        }
    }
}
