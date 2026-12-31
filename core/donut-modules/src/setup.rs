//! Guided host setup (#78): the setup actions the probe names (`ModuleStatus::setup`) as plans of
//! exact commands the person sees before anything runs, and the strict handling of what those
//! commands print back.
//!
//! Sans IO, like the rest of this crate: donut-ffi runs a step over SSH (`run_setup_step`).
//!
//! **Security.**
//! - Every command is a constant, or a constant picked by a fact the probe only reports from an
//!   enumerated set (the package manager, the OS). Nothing the person types and nothing a host
//!   printed is ever put into a command: inputs (a Jira token, a relay URL) go on the step's stdin,
//!   one validated line each, and the script reads them with `read -r`.
//! - Each command is `sh -c '<script>'` with no single quote inside (a test checks), so the login
//!   shell hands it to `sh` whole.
//! - `sudo` is only ever `sudo -n`: it never waits for a password. donut never asks for one; a
//!   host whose sudo wants one is told to run the command in its Shell.
//! - Secrets are written on the host only (umask 077, then mode 600) and are never kept on the
//!   phone: the apps drop the field once the step has run.
//! - Output is untrusted: [`OutputFilter`] caps it, cuts it into lines, strips escapes, control,
//!   bidi and zero-width characters, and only takes a device code of the exact `XXXX-XXXX` shape.
//!   The page to open is always [`GH_DEVICE_URL`], never a URL the host printed.

use crate::probe::{clean, HostFacts, NotifierState};
use crate::registry::{Capability, ModuleId};
use crate::status::{ModuleState, ModuleStatus};

/// Where a GitHub device code is entered (the only URL the gh login step opens).
pub const GH_DEVICE_URL: &str = "https://github.com/login/device";
/// The push relay a new notifier points at. None until the publisher's relay is deployed
/// (relay/README.md, deploy step 7); the person types it meanwhile.
pub const DEFAULT_RELAY_URL: Option<&str> = None;
/// Where `cargo install` builds donut-notifier from. None until it is published; the person
/// types the repository's https URL meanwhile.
pub const DEFAULT_NOTIFIER_SOURCE: Option<&str> = None;
/// The Jira login file the twg-login step writes (dotenv: `TWG_SITE`, `TWG_USER`, `TWG_TOKEN`).
/// The Jira module reads it as data (the three keys only, never sourced) before it runs twg:
/// see [`crate::jira::TWG_COMMAND`].
pub const JIRA_ENV_PATH: &str = "~/.config/donut/jira.env";

/// Most output bytes passed on to the app for one step (the rest is read and dropped).
pub const MAX_STEP_OUTPUT: usize = 256 << 10;
/// Longest line passed on (longer ones are cut, with an ellipsis).
pub const MAX_OUTPUT_LINE: usize = 1000;
/// Longest value an input takes.
pub const MAX_INPUT: usize = 512;

/// hc's usual homes first, then the rest; plain ASCII errors.
const PATH_PREFIX: &str = r#"PATH="$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"; export PATH LC_ALL=C"#;

/// The setup actions donut can run. The ids are `ModuleStatus::setup`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupActionId {
    InstallGh,
    InstallGit,
    GhLogin,
    /// The Jira module's login: twg with a site, email and API token (written on the host only).
    TwgLogin,
    InstallNotifier,
    StartNotifier,
}

impl SetupActionId {
    pub const ALL: [SetupActionId; 6] = [
        SetupActionId::InstallGh,
        SetupActionId::InstallGit,
        SetupActionId::GhLogin,
        SetupActionId::TwgLogin,
        SetupActionId::InstallNotifier,
        SetupActionId::StartNotifier,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SetupActionId::InstallGh => "install-gh",
            SetupActionId::InstallGit => "install-git",
            SetupActionId::GhLogin => "gh-login",
            SetupActionId::TwgLogin => "twg-login",
            SetupActionId::InstallNotifier => "install-notifier",
            SetupActionId::StartNotifier => "start-notifier",
        }
    }

    pub fn parse(s: &str) -> Option<SetupActionId> {
        Self::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// What an input holds, and so how it is checked (and whether the app hides it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// An Atlassian site: `example`, `example.atlassian.net` or `https://example.atlassian.net/`.
    Site,
    Email,
    /// An API token: shown as dots, never stored on the phone.
    Secret,
    /// An https URL.
    Url,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupInput {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: InputKind,
    pub required: bool,
    pub default: Option<String>,
}

/// What a step gets on stdin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stdin {
    /// Nothing (stdin is closed at once).
    Nothing,
    /// A newline, left open (gh's "Press Enter to open github.com").
    Newline,
    /// These inputs' values, one line each, in this order, then closed.
    Inputs(Vec<&'static str>),
}

/// What the app watches a step's output for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    Plain,
    /// A GitHub device code: shown big, with a button that opens [`GH_DEVICE_URL`].
    DeviceCode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupStep {
    pub title: String,
    /// Exactly what is sent to the host, shown before it runs.
    pub command: String,
    /// The command uses sudo: the app asks a second time.
    pub sudo: bool,
    pub stdin: Stdin,
    pub watch: Watch,
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupPlan {
    pub action: String,
    pub title: String,
    pub summary: String,
    pub inputs: Vec<SetupInput>,
    pub steps: Vec<SetupStep>,
    /// Why this can't be done from the phone here (no steps then).
    pub unsupported: Option<String>,
}

impl SetupPlan {
    pub fn needs_sudo(&self) -> bool {
        self.steps.iter().any(|s| s.sudo)
    }

    fn refused(action: &str, title: &str, why: impl Into<String>) -> SetupPlan {
        SetupPlan { action: action.into(), title: title.into(), summary: String::new(), inputs: vec![], steps: vec![], unsupported: Some(why.into()) }
    }
}

/// Guided setup needs a key that runs a shell. A gate key (hc-gate) refuses `sh -c`, so its host
/// never answers the probe: no facts, no setup.
pub fn offered(facts: Option<&HostFacts>) -> bool {
    facts.is_some()
}

fn script(body: &str) -> String {
    debug_assert!(!body.contains('\''));
    format!("sh -c '{body}'")
}

fn title_of(action: &str) -> &'static str {
    match SetupActionId::parse(action) {
        Some(SetupActionId::InstallGh) => "Install the GitHub CLI",
        Some(SetupActionId::InstallGit) => "Install git",
        Some(SetupActionId::GhLogin) => "Sign in to GitHub",
        Some(SetupActionId::TwgLogin) => "Connect Jira",
        Some(SetupActionId::InstallNotifier) => "Install the notifier",
        Some(SetupActionId::StartNotifier) => "Start the notifier",
        None => match action {
            "install-hc" => "Install herdr",
            "update-hc" => "Update herdr",
            "unlock-keychain" => "Unlock the keychain",
            "install-twg" => "Install twg",
            "install-claude" => "Install Claude Code",
            _ => "Host setup",
        },
    }
}

/// The plan for `action` on a host with these facts.
pub fn plan(action: &str, facts: Option<&HostFacts>) -> SetupPlan {
    let title = title_of(action);
    let Some(f) = facts.filter(|_| offered(facts)) else {
        return SetupPlan::refused(
            action,
            title,
            "Guided setup needs a full-shell key, and this host hasn't answered the host check yet (a gate key can't run setup commands). Connect with the host's full-shell key, then Check again.",
        );
    };
    let Some(id) = SetupActionId::parse(action) else {
        let why = match action {
            "unlock-keychain" => "Unlock the login keychain on the host itself (log in at its screen, or run `security unlock-keychain` in its Shell), then Check again.",
            "install-hc" | "update-hc" => "Install or update herdr on the host by hand, then Check again.",
            "install-twg" => "Install Atlassian's twg CLI on the host by hand, then Check again.",
            "install-claude" => "Install Claude Code on the host by hand, then Check again.",
            _ => "donut has no guided setup for this.",
        };
        return SetupPlan::refused(action, title, why);
    };
    match id {
        SetupActionId::InstallGh => install(action, title, "gh", f, "the GitHub CLI", "https://cli.github.com"),
        SetupActionId::InstallGit => install(action, title, "git", f, "git", "https://git-scm.com"),
        SetupActionId::GhLogin => gh_login(action, title),
        SetupActionId::TwgLogin => twg_login(action, title),
        SetupActionId::InstallNotifier => notifier(action, title, f, true),
        SetupActionId::StartNotifier => notifier(action, title, f, false),
    }
}

/// A package's name under each package manager, and whether that manager needs root.
fn package_command(pm: &str, tool: &str) -> Option<(String, bool)> {
    let pkg = match (pm, tool) {
        ("pacman" | "apk", "gh") => "github-cli",
        _ => tool,
    };
    let cmd = match pm {
        "brew" => return Some((format!("brew install {pkg}"), false)),
        "apt" => format!("sudo -n apt-get update -q && sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q {pkg}"),
        "dnf" => format!("sudo -n dnf install -y {pkg}"),
        "yum" => format!("sudo -n yum install -y {pkg}"),
        "pacman" => format!("sudo -n pacman -S --noconfirm {pkg}"),
        "apk" => format!("sudo -n apk add {pkg}"),
        _ => return None,
    };
    Some((cmd, true))
}

fn install(action: &str, title: &str, tool: &'static str, f: &HostFacts, what: &str, site: &str) -> SetupPlan {
    let pm = f.package_manager.as_deref().unwrap_or("none");
    let Some((cmd, sudo)) = package_command(pm, tool) else {
        return SetupPlan::refused(action, title, format!("No package manager donut knows was found on this host. Install {what} by hand ({site}), then Check again."));
    };
    let pm_name = if pm == "apt" { "apt-get" } else { pm };
    SetupPlan {
        action: action.into(),
        title: title.into(),
        summary: format!("Installs {what} with {pm_name}{}.", if sudo { " (as root, through sudo)" } else { "" }),
        inputs: vec![],
        steps: vec![SetupStep {
            title: format!("{pm_name}: install {tool}"),
            command: script(&format!("{PATH_PREFIX}; {cmd}")),
            sudo,
            stdin: Stdin::Nothing,
            watch: Watch::Plain,
            timeout_ms: 15 * 60_000,
        }],
        unsupported: None,
    }
}

fn gh_login(action: &str, title: &str) -> SetupPlan {
    SetupPlan {
        action: action.into(),
        title: title.into(),
        summary: format!("Signs gh in on the host with a one-time code: open {GH_DEVICE_URL} on this phone and enter the code. The token stays on the host."),
        inputs: vec![],
        steps: vec![SetupStep {
            title: "gh auth login (device code)".into(),
            command: script(&format!(
                "{PATH_PREFIX} GH_NO_UPDATE_NOTIFIER=1 GH_BROWSER=true BROWSER=true NO_COLOR=1; gh auth login --hostname github.com --git-protocol https --web"
            )),
            sudo: false,
            stdin: Stdin::Newline,
            watch: Watch::DeviceCode,
            // GitHub's device codes last 15 minutes.
            timeout_ms: 16 * 60_000,
        }],
        unsupported: None,
    }
}

/// Reads site, email and token from stdin (one line each) and writes them to
/// [`JIRA_ENV_PATH`], created mode 600 and swapped in whole.
const JIRA_SCRIPT: &str = r#"umask 077; IFS= read -r site && IFS= read -r user && IFS= read -r token || { echo "missing site, email or token"; exit 2; }; d="$HOME/.config/donut"; mkdir -p "$d" && printf "TWG_SITE=%s\nTWG_USER=%s\nTWG_TOKEN=%s\n" "$site" "$user" "$token" > "$d/jira.env.tmp" && chmod 600 "$d/jira.env.tmp" && mv -f "$d/jira.env.tmp" "$d/jira.env" && echo "wrote ~/.config/donut/jira.env (mode 600)""#;

fn twg_login(action: &str, title: &str) -> SetupPlan {
    SetupPlan {
        action: action.into(),
        title: title.into(),
        summary: "Saves your Atlassian site, email and API token on the host for the Jira module (~/.config/donut/jira.env, readable only by you). The token goes to the host over SSH and is not kept on this phone.".into(),
        inputs: vec![
            SetupInput { key: "site", label: "Site", help: "yoursite.atlassian.net", kind: InputKind::Site, required: true, default: None },
            SetupInput { key: "email", label: "Email", help: "Your Atlassian account's email", kind: InputKind::Email, required: true, default: None },
            SetupInput {
                key: "token",
                label: "API token",
                help: "id.atlassian.com → Security → API tokens",
                kind: InputKind::Secret,
                required: true,
                default: None,
            },
        ],
        steps: vec![SetupStep {
            title: "Write ~/.config/donut/jira.env".into(),
            command: script(JIRA_SCRIPT),
            sudo: false,
            stdin: Stdin::Inputs(vec!["site", "email", "token"]),
            watch: Watch::Plain,
            timeout_ms: 30_000,
        }],
        unsupported: None,
    }
}

/// `cargo install` donut-notifier from the https URL on stdin into ~/.local/bin.
const NOTIFIER_BUILD_SCRIPT: &str = r#"IFS= read -r src || exit 2; command -v cargo >/dev/null 2>&1 || { echo "cargo (Rust) is needed to build donut-notifier: https://rustup.rs"; exit 127; }; cargo install --locked --root "$HOME/.local" --git "$src" donut-notifier"#;

/// Relay mode's notifier.toml with the URL on stdin, unless one is there already (relay or
/// direct mode: kept as it is).
const NOTIFIER_CONFIG_SCRIPT: &str = r#"umask 077; IFS= read -r url; d="$HOME/.config/donut"; f="$d/notifier.toml"; mkdir -p "$d" || exit 1; if [ -f "$f" ] && grep -qE "^\[(relay|apns|fcm)\]" "$f"; then echo "keeping the existing ~/.config/donut/notifier.toml"; exit 0; fi; [ -n "$url" ] || { echo "no notifier.toml yet: enter the push relay URL"; exit 2; }; printf "quiet_seconds = 60\n[relay]\nurl = \"%s\"\n" "$url" > "$f.tmp" && chmod 600 "$f.tmp" && mv -f "$f.tmp" "$f" && echo "wrote ~/.config/donut/notifier.toml (relay mode)""#;

/// The notifier's path, refused when it holds anything that would need escaping in a plist or
/// a unit file.
const NOTIFIER_FIND: &str = r#"b=$(command -v donut-notifier) || { echo "donut-notifier is not on PATH"; exit 127; }; case "$b" in *[!A-Za-z0-9._/-]*) echo "donut-notifier is at a path donut will not write into a service file"; exit 1;; esac"#;

/// The launchd agent of notifier/launchd/com.marchvector.donut.notifier.plist, loaded (again).
const NOTIFIER_LAUNCHD: &str = r#"case "$HOME" in *"&"*|*"<"*|*">"*) echo "HOME holds a character a plist cannot"; exit 1;; esac; l=com.marchvector.donut.notifier; p="$HOME/Library/LaunchAgents/$l.plist"; mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs" || exit 1; printf "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>%s</string>\n  <key>ProgramArguments</key><array><string>%s</string></array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n  <key>ThrottleInterval</key><integer>10</integer>\n  <key>StandardErrorPath</key><string>%s/Library/Logs/donut-notifier.log</string>\n</dict>\n</plist>\n" "$l" "$b" "$HOME" > "$p" || exit 1; launchctl unload "$p" 2>/dev/null; launchctl load -w "$p" || exit 1; sleep 2; if pgrep -x donut-notifier >/dev/null 2>&1; then echo "donut-notifier is running (launchd: $l)"; else echo "launchd has the notifier but it is not running: see ~/Library/Logs/donut-notifier.log"; exit 1; fi"#;

/// A systemd user unit, enabled and (re)started.
const NOTIFIER_SYSTEMD: &str = r#"command -v systemctl >/dev/null 2>&1 || { echo "no systemd on this host: start donut-notifier another way"; exit 127; }; u="$HOME/.config/systemd/user"; mkdir -p "$u" || exit 1; printf "[Unit]\nDescription=donut notifier: a push when an agent needs you\nAfter=network-online.target\n\n[Service]\nExecStart=%s\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n" "$b" > "$u/donut-notifier.service" || exit 1; systemctl --user daemon-reload && systemctl --user enable donut-notifier.service && systemctl --user restart donut-notifier.service || exit 1; sleep 2; systemctl --user is-active donut-notifier.service || exit 1; loginctl show-user "$(id -un)" -p Linger 2>/dev/null | grep -q yes || echo "note: without lingering the notifier stops when you log out (as root: loginctl enable-linger and your user name)"; echo "donut-notifier is running (systemd user unit)""#;

fn notifier(action: &str, title: &str, f: &HostFacts, build: bool) -> SetupPlan {
    let service = match f.os.as_deref() {
        Some("Darwin") => ("launchd: load the notifier agent", NOTIFIER_LAUNCHD),
        Some("Linux") => ("systemd: enable the notifier unit", NOTIFIER_SYSTEMD),
        _ => {
            return SetupPlan::refused(action, title, "donut sets the notifier up as a service on macOS (launchd) and Linux (systemd) only. See docs/PUSH.md to run it here.");
        }
    };
    if !build && f.notifier == Some(NotifierState::Running) {
        return SetupPlan::refused(action, title, "donut-notifier is already running.");
    }
    let mut inputs = vec![SetupInput {
        key: "relay",
        label: "Push relay URL",
        help: "https://… : kept if the host already has a notifier.toml",
        kind: InputKind::Url,
        required: false,
        default: DEFAULT_RELAY_URL.map(Into::into),
    }];
    let mut steps = vec![];
    if build {
        inputs.insert(
            0,
            SetupInput {
                key: "source",
                label: "Notifier source",
                help: "The donut repository's https git URL (cargo builds donut-notifier from it)",
                kind: InputKind::Url,
                required: true,
                default: DEFAULT_NOTIFIER_SOURCE.map(Into::into),
            },
        );
        steps.push(SetupStep {
            title: "cargo install donut-notifier".into(),
            command: script(&format!("{PATH_PREFIX}; {NOTIFIER_BUILD_SCRIPT}")),
            sudo: false,
            stdin: Stdin::Inputs(vec!["source"]),
            watch: Watch::Plain,
            timeout_ms: 30 * 60_000,
        });
    }
    steps.push(SetupStep {
        title: "Write ~/.config/donut/notifier.toml".into(),
        command: script(NOTIFIER_CONFIG_SCRIPT),
        sudo: false,
        stdin: Stdin::Inputs(vec!["relay"]),
        watch: Watch::Plain,
        timeout_ms: 30_000,
    });
    steps.push(SetupStep {
        title: service.0.into(),
        command: script(&format!("{PATH_PREFIX}; {NOTIFIER_FIND}; {}", service.1)),
        sudo: false,
        stdin: Stdin::Nothing,
        watch: Watch::Plain,
        timeout_ms: 60_000,
    });
    SetupPlan {
        action: action.into(),
        title: title.into(),
        summary: format!(
            "{}Points donut-notifier at the push relay and runs it as a {} service, so this phone gets a push when an agent needs you (docs/PUSH.md, relay mode).",
            if build { "Builds donut-notifier on the host (cargo). " } else { "" },
            if f.os.as_deref() == Some("Darwin") { "launchd" } else { "systemd user" }
        ),
        inputs,
        steps,
        unsupported: None,
    }
}

/// One thing Host setup offers to fix: an action, why, and the modules waiting on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub action: String,
    pub title: &'static str,
    pub reason: String,
    pub modules: Vec<ModuleId>,
}

/// What Host setup lists for a host: each setup action an unavailable module names (once, in the
/// modules' order, with every module it would help), then the notifier, which no module needs but
/// push does. `unavailable`: (module, hint, setup action) of each module that is on but can't work.
pub fn suggestions<'a>(unavailable: impl IntoIterator<Item = (ModuleId, Option<&'a str>, Option<&'a str>)>, facts: Option<&HostFacts>) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = Vec::new();
    for (id, hint, setup) in unavailable {
        let Some(action) = setup else { continue };
        match out.iter_mut().find(|x| x.action == action) {
            Some(x) => x.modules.push(id),
            None => out.push(Suggestion { action: action.into(), title: title_of(action), reason: hint.unwrap_or_default().into(), modules: vec![id] }),
        }
    }
    if let Some(f) = facts {
        if Capability::Notifier.met(f) == Some(false) {
            if let (reason, Some(action)) = Capability::Notifier.missing(f) {
                out.push(Suggestion { action: action.into(), title: title_of(action), reason, modules: vec![] });
            }
        }
    }
    out
}

/// [`suggestions`] for the core's own statuses.
pub fn suggestions_for(statuses: &[ModuleStatus], facts: Option<&HostFacts>) -> Vec<Suggestion> {
    suggestions(statuses.iter().filter(|s| s.state == ModuleState::Unavailable).map(|s| (s.id, s.hint.as_deref(), s.setup)), facts)
}

// ---------------------------------------------------------------- inputs

/// An input the person gave that the plan won't take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadInput {
    pub key: String,
    pub why: String,
}

/// Check and normalise the person's inputs for `plan`: every input the plan has, by key
/// (missing optional ones are ""). Unknown keys are refused.
pub fn check_inputs(plan: &SetupPlan, given: &[(String, String)]) -> Result<Vec<(&'static str, String)>, BadInput> {
    for (k, _) in given {
        if !plan.inputs.iter().any(|i| i.key == k) {
            return Err(BadInput { key: k.clone(), why: "not an input of this setup".into() });
        }
    }
    let mut out = Vec::new();
    for i in &plan.inputs {
        let raw = given.iter().find(|(k, _)| k == i.key).map(|(_, v)| v.as_str()).unwrap_or("");
        let bad = |why: &str| BadInput { key: i.key.into(), why: why.into() };
        let raw = raw.trim();
        if raw.is_empty() {
            if i.required {
                return Err(bad("required"));
            }
            out.push((i.key, String::new()));
            continue;
        }
        if raw.len() > MAX_INPUT {
            return Err(bad("too long"));
        }
        let v = match i.kind {
            InputKind::Site => site(raw).ok_or_else(|| bad("an Atlassian site, like yoursite.atlassian.net"))?,
            InputKind::Email => email(raw).ok_or_else(|| bad("an email address"))?,
            InputKind::Secret => token(raw).ok_or_else(|| bad("an API token (letters, digits and - _ = + / .)"))?,
            InputKind::Url => https_url(raw).ok_or_else(|| bad("an https:// URL"))?,
        };
        out.push((i.key, v));
    }
    Ok(out)
}

/// What a step gets on stdin, from the checked inputs.
pub fn stdin_bytes(step: &SetupStep, inputs: &[(&'static str, String)]) -> Vec<u8> {
    match &step.stdin {
        Stdin::Nothing => Vec::new(),
        Stdin::Newline => b"\n".to_vec(),
        Stdin::Inputs(keys) => {
            let mut b = Vec::new();
            for k in keys {
                let v = inputs.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str()).unwrap_or("");
                b.extend_from_slice(v.as_bytes());
                b.push(b'\n');
            }
            b
        }
    }
}

fn hostname(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// An Atlassian site as a hostname: `example` → `example.atlassian.net`; a scheme and a trailing
/// slash are dropped.
fn site(v: &str) -> Option<String> {
    let v = v.strip_prefix("https://").unwrap_or(v).trim_end_matches('/').to_ascii_lowercase();
    let host = if v.contains('.') { v } else { format!("{v}.atlassian.net") };
    hostname(&host).then_some(host)
}

fn email(v: &str) -> Option<String> {
    let (local, domain) = v.split_once('@')?;
    let ok = !local.is_empty()
        && local.len() <= 64
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(&b))
        && domain.contains('.')
        && hostname(domain);
    ok.then(|| v.to_owned())
}

fn token(v: &str) -> Option<String> {
    (v.len() >= 8 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_=+/.".contains(&b))).then(|| v.to_owned())
}

/// `https://host[:port][/path]`, path characters from a small set (no quotes, spaces, `$`,
/// backslashes, query or fragment).
fn https_url(v: &str) -> Option<String> {
    let rest = v.strip_prefix("https://")?;
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let (host, port) = authority.rsplit_once(':').map_or((authority, None), |(h, p)| (h, Some(p)));
    if !hostname(host) || port.is_some_and(|p| !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().map_or(true, |n| n == 0)) {
        return None;
    }
    path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b)).then(|| v.to_owned())
}

// ---------------------------------------------------------------- output

/// A step's output made safe to show, line by line, plus what the app watches it for.
#[derive(Debug, Default)]
pub struct OutputFilter {
    watch_code: bool,
    pending: Vec<u8>,
    after_cr: bool,
    passed: usize,
    pub truncated: bool,
    pub device_code: Option<String>,
    /// sudo said it needs a password (or a terminal) it will never get.
    pub sudo_wants_password: bool,
}

impl OutputFilter {
    pub fn new(watch: Watch) -> Self {
        OutputFilter { watch_code: watch == Watch::DeviceCode, ..Default::default() }
    }

    /// More bytes: the complete lines among them, cleaned (empty lines kept, as blank).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        for &b in bytes {
            let after_cr = std::mem::replace(&mut self.after_cr, b == b'\r');
            if b == b'\n' || b == b'\r' {
                if b == b'\n' && after_cr {
                    continue; // CRLF is one line end
                }
                let line = std::mem::take(&mut self.pending);
                self.line(&line, &mut out);
            } else if self.pending.len() < MAX_OUTPUT_LINE * 4 {
                self.pending.push(b);
            }
        }
        out
    }

    /// The last line, if it had no newline.
    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            self.line(&line, &mut out);
        }
        out
    }

    fn line(&mut self, raw: &[u8], out: &mut Vec<String>) {
        let mut l = clean(&String::from_utf8_lossy(raw));
        if l.chars().count() > MAX_OUTPUT_LINE {
            l = l.chars().take(MAX_OUTPUT_LINE).collect::<String>() + "…";
        }
        let lower = l.to_ascii_lowercase();
        if lower.contains("sudo") && (lower.contains("password is required") || lower.contains("terminal is required")) {
            self.sudo_wants_password = true;
        }
        if self.watch_code && self.device_code.is_none() {
            self.device_code = device_code(&l);
        }
        if self.truncated {
            return;
        }
        if self.passed + l.len() > MAX_STEP_OUTPUT {
            self.truncated = true;
            out.push("… (more output not shown)".into());
            return;
        }
        self.passed += l.len() + 1;
        out.push(l);
    }
}

/// A GitHub device code on a line that talks about a code: `XXXX-XXXX`, capitals and digits.
pub fn device_code(line: &str) -> Option<String> {
    if !line.to_ascii_lowercase().contains("code") {
        return None;
    }
    line.split(|c: char| c.is_whitespace() || c == ':' || c == '"')
        .find(|w| {
            let b = w.as_bytes();
            b.len() == 9 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_uppercase() || c.is_ascii_digit())
        })
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::parse_probe;

    fn facts(lines: &str) -> HostFacts {
        parse_probe(format!("donut-probe 1\n{lines}\nend\n").as_bytes(), 1).unwrap()
    }

    fn mac() -> HostFacts {
        facts("os=Darwin\npm=brew\ngh=no\nnotifier=no")
    }

    fn linux(pm: &str) -> HostFacts {
        facts(&format!("os=Linux\npm={pm}\ngh=no\nnotifier=installed"))
    }

    fn every_plan() -> Vec<SetupPlan> {
        let mut v = vec![];
        for f in [mac(), linux("apt-get"), linux("dnf"), linux("yum"), linux("pacman"), linux("apk")] {
            for a in SetupActionId::ALL {
                v.push(plan(a.as_str(), Some(&f)));
            }
        }
        v
    }

    #[test]
    fn ids_round_trip_and_match_the_probe_actions() {
        for a in SetupActionId::ALL {
            assert_eq!(SetupActionId::parse(a.as_str()), Some(a));
        }
        assert_eq!(SetupActionId::parse("install-hc"), None);
        // Every action the capabilities name that donut runs is one of ours.
        for id in ["install-gh", "install-git", "gh-login", "twg-login", "install-notifier", "start-notifier"] {
            assert!(SetupActionId::parse(id).is_some(), "{id}");
        }
    }

    #[test]
    fn only_full_shell_hosts_get_setup() {
        let p = plan("install-gh", None);
        assert!(p.steps.is_empty());
        assert!(p.unsupported.unwrap().contains("full-shell key"));
        assert!(!offered(None));
        assert!(offered(Some(&mac())));
    }

    #[test]
    fn install_picks_the_package_manager() {
        let p = plan("install-gh", Some(&mac()));
        assert_eq!(p.steps.len(), 1);
        assert!(!p.needs_sudo(), "brew never runs as root");
        assert!(p.steps[0].command.ends_with("; brew install gh'"), "{}", p.steps[0].command);
        let cases = [
            ("apt-get", "sudo -n apt-get update -q && sudo -n env DEBIAN_FRONTEND=noninteractive apt-get install -y -q gh'"),
            ("dnf", "sudo -n dnf install -y gh'"),
            ("yum", "sudo -n yum install -y gh'"),
            ("pacman", "sudo -n pacman -S --noconfirm github-cli'"),
            ("apk", "sudo -n apk add github-cli'"),
        ];
        for (pm, tail) in cases {
            let p = plan("install-gh", Some(&linux(pm)));
            assert!(p.needs_sudo(), "{pm}");
            assert!(p.steps[0].command.ends_with(tail), "{pm}: {}", p.steps[0].command);
        }
        assert!(plan("install-git", Some(&linux("pacman"))).steps[0].command.ends_with("pacman -S --noconfirm git'"));
        let none = plan("install-gh", Some(&facts("os=Linux\npm=none")));
        assert!(none.steps.is_empty() && none.unsupported.unwrap().contains("cli.github.com"));
        let unknown = plan("install-gh", Some(&facts("os=Linux")));
        assert!(unknown.steps.is_empty(), "no package manager known: nothing to run");
    }

    #[test]
    fn sudo_is_never_interactive() {
        for p in every_plan() {
            for s in &p.steps {
                let n = s.command.matches("sudo ").count();
                assert_eq!(n, s.command.matches("sudo -n ").count(), "{}: {}", p.action, s.command);
                assert_eq!(s.sudo, n > 0, "{}: the sudo flag follows the command", p.action);
            }
        }
    }

    #[test]
    fn every_command_is_one_single_quoted_sh_script_that_parses() {
        for p in every_plan() {
            for s in &p.steps {
                let body = s.command.strip_prefix("sh -c '").and_then(|b| b.strip_suffix('\'')).unwrap_or_else(|| panic!("{}", s.command));
                assert!(!body.contains('\''), "{}: a single quote would end the script", p.action);
                let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", body]).status().unwrap();
                assert!(ok.success(), "sh -n refuses {}'s step {:?}", p.action, s.title);
            }
        }
    }

    #[test]
    fn unsupported_actions_say_what_to_do() {
        for a in ["install-hc", "update-hc", "unlock-keychain", "install-twg", "install-claude", "bogus"] {
            let p = plan(a, Some(&mac()));
            assert!(p.steps.is_empty() && p.unsupported.is_some(), "{a}");
        }
        let running = facts("os=Linux\npm=apt-get\nnotifier=running");
        assert!(plan("start-notifier", Some(&running)).unsupported.is_some());
        assert!(plan("install-notifier", Some(&facts("os=FreeBSD"))).unsupported.unwrap().contains("launchd"));
    }

    #[test]
    fn gh_login_watches_for_a_device_code() {
        let p = plan("gh-login", Some(&mac()));
        let s = &p.steps[0];
        assert_eq!((s.watch, &s.stdin), (Watch::DeviceCode, &Stdin::Newline));
        assert!(s.command.contains("gh auth login --hostname github.com --git-protocol https --web"));
        assert!(s.command.contains("GH_BROWSER=true"), "never opens a browser on the host");
    }

    #[test]
    fn notifier_plans_follow_the_os() {
        let p = plan("install-notifier", Some(&mac()));
        assert_eq!(p.inputs.iter().map(|i| i.key).collect::<Vec<_>>(), ["source", "relay"]);
        assert_eq!(p.steps.len(), 3);
        assert!(p.steps[0].command.contains("cargo install --locked --root \"$HOME/.local\" --git \"$src\" donut-notifier"));
        assert!(p.steps[2].command.contains("launchctl load -w"));
        let p = plan("start-notifier", Some(&linux("apt-get")));
        assert_eq!(p.inputs.iter().map(|i| i.key).collect::<Vec<_>>(), ["relay"]);
        assert_eq!(p.steps.len(), 2);
        assert!(p.steps[1].command.contains("systemctl --user enable donut-notifier.service"));
        assert!(!p.needs_sudo());
    }

    #[test]
    fn inputs_are_checked_and_normalised() {
        let p = plan("twg-login", Some(&mac()));
        let given = |s: &str, e: &str, t: &str| vec![("site".to_string(), s.to_string()), ("email".into(), e.into()), ("token".into(), t.into())];
        let ok = check_inputs(&p, &given("https://Example.atlassian.net/", "a.b+c@example.com", "ATATT3xF_fGF0-abc=")).unwrap();
        assert_eq!(ok[0], ("site", "example.atlassian.net".into()));
        assert_eq!(check_inputs(&p, &given("example", "a@example.com", "abcdefgh1")).unwrap()[0].1, "example.atlassian.net");
        for (s, e, t, key) in [
            ("", "a@example.com", "abcdefgh1", "site"),
            ("ex ample", "a@example.com", "abcdefgh1", "site"),
            ("example", "a@example.com\nTWG_TOKEN=x", "abcdefgh1", "email"),
            ("example", "not-an-email", "abcdefgh1", "email"),
            ("example", "a@example.com", "abc$(id)xyz", "token"),
            ("example", "a@example.com", "abc\ndefgh", "token"),
            ("example", "a@example.com", "short", "token"),
            ("example", "a@example.com", "", "token"),
        ] {
            assert_eq!(check_inputs(&p, &given(s, e, t)).unwrap_err().key, key, "{s:?} {e:?} {t:?}");
        }
        assert_eq!(check_inputs(&p, &[("bogus".into(), "x".into())]).unwrap_err().key, "bogus");
        let n = plan("start-notifier", Some(&linux("apt-get")));
        assert_eq!(check_inputs(&n, &[]).unwrap(), vec![("relay", String::new())], "the relay URL is optional");
        for bad in ["http://relay.example.org", "https://relay.example.org/a\"b", "https://re lay.example.org", "https://x.org/$(id)", "https://x.org/?q=1", "https://x.org:99999/"] {
            assert!(check_inputs(&n, &[("relay".into(), bad.into())]).is_err(), "{bad}");
        }
        assert!(check_inputs(&n, &[("relay".into(), "https://push.example.org:8443/v1".into())]).is_ok());
    }

    #[test]
    fn secrets_go_on_stdin_never_in_the_command() {
        let p = plan("twg-login", Some(&mac()));
        let token = "SECRETtoken123";
        let inputs = check_inputs(&p, &[("site".into(), "example".into()), ("email".into(), "a@example.com".into()), ("token".into(), token.into())]).unwrap();
        let s = &p.steps[0];
        assert!(!s.command.contains(token));
        assert_eq!(stdin_bytes(s, &inputs), b"example.atlassian.net\na@example.com\nSECRETtoken123\n");
        assert_eq!(stdin_bytes(&plan("gh-login", Some(&mac())).steps[0], &[]), b"\n");
    }

    /// The Jira and notifier-config scripts run for real under sh in a scratch HOME: the files
    /// they write, their modes, and a second run keeping an existing notifier.toml.
    #[test]
    fn the_config_scripts_write_private_files() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("donut-setup-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let run = |step: &SetupStep, stdin: &[u8]| {
            let body = step.command.strip_prefix("sh -c '").unwrap().strip_suffix('\'').unwrap();
            let mut c = std::process::Command::new("/bin/sh")
                .args(["-c", body])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(stdin).unwrap();
            let o = c.wait_with_output().unwrap();
            (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned())
        };
        let jira = plan("twg-login", Some(&mac()));
        let (code, out) = run(&jira.steps[0], b"example.atlassian.net\na@example.com\nTOKEN12345\n");
        assert_eq!(code, Some(0), "{out}");
        let env = home.join(".config/donut/jira.env");
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "TWG_SITE=example.atlassian.net\nTWG_USER=a@example.com\nTWG_TOKEN=TOKEN12345\n");
        assert_eq!(std::fs::metadata(&env).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!out.contains("TOKEN12345"), "the token is never echoed");
        let (code, _) = run(&jira.steps[0], b"example.atlassian.net\n");
        assert_eq!(code, Some(2), "a short stdin writes nothing");
        assert!(std::fs::read_to_string(&env).unwrap().contains("TOKEN12345"), "and keeps the old file");

        let n = plan("start-notifier", Some(&linux("apt-get")));
        let (code, out) = run(&n.steps[0], b"\n");
        assert_eq!(code, Some(2), "no relay and no config: {out}");
        let (code, out) = run(&n.steps[0], b"https://push.example.org\n");
        assert_eq!(code, Some(0), "{out}");
        let toml = home.join(".config/donut/notifier.toml");
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), "quiet_seconds = 60\n[relay]\nurl = \"https://push.example.org\"\n");
        assert_eq!(std::fs::metadata(&toml).unwrap().permissions().mode() & 0o777, 0o600);
        let (code, out) = run(&n.steps[0], b"https://other.example.org\n");
        assert_eq!(code, Some(0));
        assert!(out.contains("keeping"), "{out}");
        assert!(std::fs::read_to_string(&toml).unwrap().contains("push.example.org"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn suggestions_list_each_action_once_and_the_notifier() {
        let f = facts("os=Linux\npm=apt-get\nhc=no\ngit=no\ngh=no\ntwg=yes\ntwg_auth=logged-out\ncswap=no\nnotifier=installed");
        let st = crate::status::statuses(&crate::settings::HostSettings::defaults(), Some(&f));
        let s = suggestions_for(&st, Some(&f));
        let acts: Vec<&str> = s.iter().map(|x| x.action.as_str()).collect();
        assert_eq!(acts, ["install-hc", "install-git", "install-gh", "twg-login", "start-notifier"]);
        assert_eq!(s[0].modules, [ModuleId::Spaces, ModuleId::Agents, ModuleId::Tabs, ModuleId::Panes]);
        assert!(s[4].modules.is_empty() && s[4].reason.contains("not running"));
        let mut off = crate::settings::HostSettings::defaults();
        off.set_enabled(ModuleId::Changes, false);
        let s = suggestions_for(&crate::status::statuses(&off, Some(&f)), Some(&f));
        assert!(!s.iter().any(|x| x.action == "install-git"), "a module that's off asks for nothing");
        let running = facts("os=Linux\nnotifier=running");
        assert!(suggestions_for(&[], Some(&running)).is_empty());
        assert!(suggestions_for(&[], None).is_empty());
    }

    #[test]
    fn output_is_cleaned_into_lines() {
        let mut f = OutputFilter::new(Watch::Plain);
        let mut lines = f.feed(b"one\r\ntw");
        lines.extend(f.feed(b"o\x1b[31m red\x1b[0m\n\xe2\x80\xaeevil\n"));
        lines.extend(f.feed(b"tail"));
        lines.extend(f.finish());
        assert_eq!(lines, ["one", "two red", "evil", "tail"]);
        let mut f = OutputFilter::new(Watch::Plain);
        let long = vec![b'x'; MAX_OUTPUT_LINE * 10];
        let l = f.feed(&[long.as_slice(), b"\n"].concat());
        assert_eq!(l[0].chars().count(), MAX_OUTPUT_LINE + 1);
    }

    #[test]
    fn output_is_capped() {
        let mut f = OutputFilter::new(Watch::Plain);
        let line = [vec![b'y'; 999], vec![b'\n']].concat();
        let mut n = 0;
        let mut last = String::new();
        for _ in 0..1000 {
            for l in f.feed(&line) {
                n += l.len();
                last = l;
            }
        }
        assert!(f.truncated && n <= MAX_STEP_OUTPUT + 100);
        assert!(last.contains("not shown"));
    }

    #[test]
    fn device_codes_and_sudo() {
        let mut f = OutputFilter::new(Watch::DeviceCode);
        f.feed(b"! First copy your one-time code: \x1b[1mAB12-CD34\x1b[0m\nOpen this URL to continue in your web browser: https://evil.example/login\n");
        assert_eq!(f.device_code.as_deref(), Some("AB12-CD34"));
        assert_eq!(device_code("code: ab12-cd34"), None, "capitals and digits only");
        assert_eq!(device_code("AB12-CD34"), None, "only on a line about a code");
        assert_eq!(device_code("one-time code: AB12-CD345"), None);
        let mut p = OutputFilter::new(Watch::Plain);
        p.feed(b"no code: AB12-CD34\n");
        assert_eq!(p.device_code, None, "only watched steps look");
        p.feed(b"sudo: a password is required\n");
        assert!(p.sudo_wants_password);
    }
}
