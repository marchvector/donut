//! The host capability probe: one fixed, bounded shell script run once per connect over SSH,
//! printing `key=value` facts, and the strict parser for what comes back.
//!
//! Nothing is ever interpolated into [`PROBE_COMMAND`]: it is a constant. The script prints only
//! enumerated words (`yes`, `no`, `ok`, `locked`, …) plus three short strings (the OS name, hc's
//! version, hc's method names), never a CLI's raw output: no token, account name or path leaves
//! the host. The output is still untrusted (a hostile `hc` on PATH, a shell profile that prints
//! junk): [`parse_probe`] caps sizes, strips control and bidi characters, takes only known keys
//! with known values, and treats anything else as not known.

use serde::{Deserialize, Serialize};

/// Most bytes of probe output read; the rest is dropped (the client stops reading).
pub const MAX_PROBE_OUTPUT: usize = 64 << 10;
/// How long the whole probe may take, from opening the channel to its last byte.
pub const PROBE_TIMEOUT_MS: u64 = 20_000;
/// Facts older than this are probed again (in the background; the cached ones show meanwhile).
pub const PROBE_TTL_MS: u64 = 15 * 60 * 1000;
/// The first line of the probe's output, and the protocol version it names.
pub const PROBE_HEADER: &str = "donut-probe 1";
const MAX_LINES: usize = 256;
const MAX_LINE: usize = 4096;
const MAX_METHODS: usize = 64;

/// The command the app runs (no PTY) on the host. A fixed string: `sh -c` and a single-quoted
/// script with no single quote inside (a test checks), so the login shell, whatever it is
/// (bash, zsh, fish), hands the whole script to `sh` untouched.
///
/// - PATH: hc's usual homes, then whatever the login shell's PATH adds (brew, nvm, ~/.local).
/// - Every CLI gets `</dev/null`, so none can wait on input; the client's timeout bounds the rest.
/// - The slow, network-bound checks (`gh auth status`, twg in a login shell) come last, so a
///   probe cut short still reports everything before them.
/// - gh: `locked` when it fails and the macOS login keychain is locked (`security
///   show-keychain-info` fails, which is what an SSH session sees until it's unlocked), or its
///   error names a locked keychain / unreachable secret service.
/// - twg: present and logged in are looked up in a login shell (it lives under a node manager).
///   Logged in means `twg auth profile list -o json` lists a profile, or guided setup (#78) has
///   written the Jira login file (`~/.config/donut/jira.env`).
pub const PROBE_COMMAND: &str = r##"sh -c 'PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
lsh="${SHELL:-/bin/sh}"
lp=$("$lsh" -lc "printf %s \"\$PATH\"" </dev/null 2>/dev/null | tr -d "\n" | head -c 4096)
case "$lp" in /*) PATH="$PATH:$lp";; esac
export PATH LC_ALL=C NO_COLOR=1 GH_PROMPT_DISABLED=1 GH_NO_UPDATE_NOTIFIER=1 GIT_TERMINAL_PROMPT=0
has() { command -v "$1" >/dev/null 2>&1; }
echo "donut-probe 1"
os=$(uname -s 2>/dev/null | head -c 32)
echo "os=$os"
pm=none
for p in brew apt-get dnf yum pacman apk; do if has "$p"; then pm=$p; break; fi; done
echo "pm=$pm"
if has hc; then
  echo "hc=yes"
  echo "hc_version=$(hc --version </dev/null 2>/dev/null | head -n 1 | head -c 64)"
  s=$(hc schema </dev/null 2>/dev/null | head -c 2000000 | grep -o "\"name\": *\"[a-z_.]*\"" | sed "s/.*\"\([a-z_.]*\)\"$/\1/" | sort -u)
  echo "hc_methods=$(printf "%s\n" "$s" | grep "\." | head -n 64 | tr "\n" " ")"
  if printf "%s\n" "$s" | grep -qx docs; then echo "hc_events_docs=yes"; else echo "hc_events_docs=no"; fi
  if printf "%s\n" "$s" | grep -qx "doc\.get" && printf "%s\n" "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"doc.get\",\"params\":{\"name\":\"herdr-app\"}}" | hc connect 2>/dev/null | head -c 4096 | grep -q "\"value\": *{"; then echo "herdr_app_doc=yes"; else echo "herdr_app_doc=no"; fi
else
  echo "hc=no"
fi
if has git; then echo "git=yes"; else echo "git=no"; fi
if has cswap; then echo "cswap=yes"; else echo "cswap=no"; fi
if has claude || [ -x "$HOME/.claude/local/claude" ]; then echo "claude=yes"; else echo "claude=no"; fi
if pgrep -x donut-notifier >/dev/null 2>&1; then echo "notifier=running"; elif has donut-notifier; then echo "notifier=installed"; else echo "notifier=no"; fi
kc=
if [ "$os" = Darwin ] && has security; then
  if security show-keychain-info </dev/null >/dev/null 2>&1; then kc=unlocked; else kc=locked; fi
  echo "keychain=$kc"
fi
if has gh; then
  echo "gh=yes"
  o=$(gh auth status </dev/null 2>&1); r=$?
  if [ "$r" -eq 0 ]; then echo "gh_auth=ok"
  elif [ "$kc" = locked ] || printf "%s" "$o" | head -c 8192 | grep -qiE "interaction is not allowed|keychain is locked|-25308|secret service|org\.freedesktop\.secrets|dbus"; then echo "gh_auth=locked"
  else echo "gh_auth=logged-out"; fi
else
  echo "gh=no"
fi
if "$lsh" -lc "command -v twg" </dev/null >/dev/null 2>&1; then
  echo "twg=yes"
  if [ -s "$HOME/.config/donut/jira.env" ] || "$lsh" -lc "twg auth profile list -o json" </dev/null 2>/dev/null | head -c 65536 | grep -q "\"defaultName\""; then echo "twg_auth=ok"; else echo "twg_auth=logged-out"; fi
else
  echo "twg=no"
fi
echo end'"##;

/// Whether a CLI's login works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthState {
    Ok,
    LoggedOut,
    /// gh failed because the keychain holding its token is locked (or the secret service is
    /// unreachable): signing in again isn't the fix, unlocking is.
    KeychainLocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotifierState {
    Running,
    Installed,
    Missing,
}

/// What one probe said. Every fact is optional: None means not known (the probe was cut short
/// before it, or the line was garbled), which is not the same as absent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostFacts {
    /// When it was probed (ms since the Unix epoch, the phone's clock).
    pub probed_at_ms: u64,
    /// The probe ran to its end (a timeout or the size cap leaves later facts unknown).
    pub complete: bool,
    /// `uname -s`: Darwin, Linux, …
    pub os: Option<String>,
    /// brew, apt, dnf, yum, pacman, apk, or none.
    pub package_manager: Option<String>,
    pub hc: Option<bool>,
    pub hc_version: Option<String>,
    /// hc's API methods (`doc.get`, `machine.exec`, …) from `hc schema`.
    pub hc_methods: Option<Vec<String>>,
    pub hc_events_docs: Option<bool>,
    pub herdr_app_doc: Option<bool>,
    pub git: Option<bool>,
    pub gh: Option<bool>,
    pub gh_auth: Option<AuthState>,
    /// macOS only: the login keychain is locked for this SSH session.
    pub keychain_locked: Option<bool>,
    pub twg: Option<bool>,
    pub twg_auth: Option<AuthState>,
    pub cswap: Option<bool>,
    pub claude: Option<bool>,
    pub notifier: Option<NotifierState>,
}

impl HostFacts {
    /// Facts this old (or from the future: a clock that jumped) are probed again.
    pub fn is_stale(&self, now_ms: u64) -> bool {
        now_ms < self.probed_at_ms || now_ms - self.probed_at_ms >= PROBE_TTL_MS || !self.complete
    }

    /// The cached form the apps keep in their per-host store.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("facts serialise")
    }

    /// A cached form back. Anything unreadable is None (probe again); strings are cleaned again,
    /// since the store is only as trustworthy as whatever wrote it.
    pub fn from_json(s: &str) -> Option<HostFacts> {
        if s.len() > MAX_PROBE_OUTPUT {
            return None;
        }
        let mut f: HostFacts = serde_json::from_str(s).ok()?;
        f.os = f.os.as_deref().and_then(os_name);
        f.package_manager = f.package_manager.as_deref().and_then(package_manager);
        f.hc_version = f.hc_version.as_deref().and_then(version);
        f.hc_methods = f.hc_methods.map(|v| v.iter().filter_map(|m| method(m)).take(MAX_METHODS).collect());
        Some(f)
    }
}

/// The probe's output was not a probe's (no header line): a shell that never ran the script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAProbe;

/// Parse what [`PROBE_COMMAND`] printed. Lines before the header are skipped (a shell profile
/// that prints a banner); only the first [`MAX_PROBE_OUTPUT`] bytes and [`MAX_LINES`] lines are
/// read; a known key's first well-formed value wins; anything else is ignored.
pub fn parse_probe(out: &[u8], now_ms: u64) -> Result<HostFacts, NotAProbe> {
    let out = &out[..out.len().min(MAX_PROBE_OUTPUT)];
    let text = String::from_utf8_lossy(out);
    let mut lines = text.split('\n').take(MAX_LINES).map(|l| clean(&l[..floor_char(l, MAX_LINE)]));
    if !lines.by_ref().any(|l| l == PROBE_HEADER) {
        return Err(NotAProbe);
    }
    let mut f = HostFacts { probed_at_ms: now_ms, ..Default::default() };
    for line in lines {
        if line == "end" {
            f.complete = true;
            break;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        fn first<T>(slot: &mut Option<T>, v: Option<T>) {
            if slot.is_none() {
                *slot = v;
            }
        }
        match k.trim() {
            "os" => first(&mut f.os, os_name(v)),
            "pm" => first(&mut f.package_manager, package_manager(v)),
            "hc" => first(&mut f.hc, yes_no(v)),
            "hc_version" => first(&mut f.hc_version, version(v)),
            "hc_methods" => first(&mut f.hc_methods, Some(v.split(' ').filter_map(method).take(MAX_METHODS).collect())),
            "hc_events_docs" => first(&mut f.hc_events_docs, yes_no(v)),
            "herdr_app_doc" => first(&mut f.herdr_app_doc, yes_no(v)),
            "git" => first(&mut f.git, yes_no(v)),
            "gh" => first(&mut f.gh, yes_no(v)),
            "gh_auth" => first(&mut f.gh_auth, auth(v)),
            "keychain" => first(
                &mut f.keychain_locked,
                match v {
                    "locked" => Some(true),
                    "unlocked" => Some(false),
                    _ => None,
                },
            ),
            "twg" => first(&mut f.twg, yes_no(v)),
            "twg_auth" => first(&mut f.twg_auth, auth(v)),
            "cswap" => first(&mut f.cswap, yes_no(v)),
            "claude" => first(&mut f.claude, yes_no(v)),
            "notifier" => first(
                &mut f.notifier,
                match v {
                    "running" => Some(NotifierState::Running),
                    "installed" => Some(NotifierState::Installed),
                    "no" => Some(NotifierState::Missing),
                    _ => None,
                },
            ),
            _ => {}
        }
    }
    // Facts that can only be true with their tool: a garbled line can't claim more than that.
    if f.hc == Some(false) {
        f.hc_version = None;
        f.hc_methods = None;
        f.hc_events_docs = None;
        f.herdr_app_doc = None;
    }
    if f.gh == Some(false) {
        f.gh_auth = None;
    }
    if f.twg == Some(false) {
        f.twg_auth = None;
    }
    Ok(f)
}

/// The largest index <= `max` on a char boundary of `s`.
fn floor_char(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    (0..=max).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
}

/// Untrusted text made safe to show: terminal escape sequences (CSI, OSC) and every other
/// control character (C0, DEL, C1), bidi overrides and isolates, and zero-width characters are
/// dropped; surrounding space trimmed.
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.peek() {
                // CSI: parameters up to a final byte in @..~.
                Some('[') => {
                    it.next();
                    for d in it.by_ref() {
                        if ('@'..='~').contains(&d) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ST (ESC \\).
                Some(']') => {
                    it.next();
                    while let Some(d) = it.next() {
                        if d == '\u{7}' || (d == '\u{1b}' && it.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {
                    it.next();
                }
            }
            continue;
        }
        if !is_hidden(c) {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

/// A character that must never reach the screen from host output.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
}

fn yes_no(v: &str) -> Option<bool> {
    match v {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

fn auth(v: &str) -> Option<AuthState> {
    match v {
        "ok" => Some(AuthState::Ok),
        "logged-out" => Some(AuthState::LoggedOut),
        "locked" => Some(AuthState::KeychainLocked),
        _ => None,
    }
}

fn os_name(v: &str) -> Option<String> {
    let v = clean(v);
    (!v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then_some(v)
}

fn package_manager(v: &str) -> Option<String> {
    let v = clean(v);
    let name = match v.as_str() {
        "apt-get" | "apt" => "apt",
        "brew" | "dnf" | "yum" | "pacman" | "apk" | "none" => v.as_str(),
        _ => return None,
    };
    Some(name.to_owned())
}

/// A version line (`hc 0.1.23`): printable ASCII from a small set, at most 64 characters.
fn version(v: &str) -> Option<String> {
    let v = clean(v);
    let ok = !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._+-()".contains(&b));
    ok.then_some(v)
}

/// An hc method name: `area.verb` in lowercase letters and underscores, at most 48 bytes.
fn method(m: &str) -> Option<String> {
    let ok = m.len() <= 48
        && m.contains('.')
        && m.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    ok.then(|| m.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = "donut-probe 1\nos=Darwin\npm=brew\nhc=yes\nhc_version=hc 0.1.23\n\
        hc_methods=doc.get doc.set events.subscribe machine.exec terminal.run \nhc_events_docs=yes\nherdr_app_doc=yes\n\
        git=yes\ncswap=yes\nclaude=yes\nnotifier=running\nkeychain=unlocked\ngh=yes\ngh_auth=ok\ntwg=yes\ntwg_auth=ok\nend\n";

    #[test]
    fn parses_a_full_probe() {
        let f = parse_probe(FULL.as_bytes(), 42).unwrap();
        assert!(f.complete);
        assert_eq!(f.probed_at_ms, 42);
        assert_eq!(f.os.as_deref(), Some("Darwin"));
        assert_eq!(f.package_manager.as_deref(), Some("brew"));
        assert_eq!(f.hc, Some(true));
        assert_eq!(f.hc_version.as_deref(), Some("hc 0.1.23"));
        assert_eq!(f.hc_methods.as_ref().unwrap(), &["doc.get", "doc.set", "events.subscribe", "machine.exec", "terminal.run"]);
        assert_eq!((f.hc_events_docs, f.herdr_app_doc, f.git, f.cswap, f.claude), (Some(true), Some(true), Some(true), Some(true), Some(true)));
        assert_eq!(f.notifier, Some(NotifierState::Running));
        assert_eq!((f.gh, f.gh_auth, f.keychain_locked), (Some(true), Some(AuthState::Ok), Some(false)));
        assert_eq!((f.twg, f.twg_auth), (Some(true), Some(AuthState::Ok)));
    }

    #[test]
    fn a_bare_host_and_a_locked_keychain() {
        let bare = "donut-probe 1\nos=Linux\npm=apt-get\nhc=no\ngit=no\ncswap=no\nclaude=no\nnotifier=no\ngh=no\ntwg=no\nend\n";
        let f = parse_probe(bare.as_bytes(), 1).unwrap();
        assert_eq!(f.package_manager.as_deref(), Some("apt"), "apt-get is apt");
        assert_eq!((f.hc, f.hc_methods.clone(), f.gh, f.twg), (Some(false), None, Some(false), Some(false)));
        assert_eq!(f.notifier, Some(NotifierState::Missing));
        assert_eq!(f.keychain_locked, None, "not macOS: no keychain line");
        let locked = "donut-probe 1\nkeychain=locked\ngh=yes\ngh_auth=locked\ntwg=yes\ntwg_auth=logged-out\nend";
        let f = parse_probe(locked.as_bytes(), 1).unwrap();
        assert_eq!((f.gh_auth, f.keychain_locked, f.twg_auth), (Some(AuthState::KeychainLocked), Some(true), Some(AuthState::LoggedOut)));
    }

    #[test]
    fn a_probe_cut_short_knows_only_what_came_back() {
        let cut = "donut-probe 1\nos=Darwin\nhc=yes\nhc_version=0.1.2";
        let f = parse_probe(cut.as_bytes(), 1).unwrap();
        assert!(!f.complete);
        assert_eq!(f.hc, Some(true));
        assert_eq!(f.hc_version.as_deref(), Some("0.1.2"));
        assert_eq!((f.git, f.gh, f.gh_auth, f.twg), (None, None, None, None), "unknown, not absent");
        assert!(f.is_stale(2), "an incomplete probe is tried again at once");
    }

    #[test]
    fn not_a_probe() {
        assert_eq!(parse_probe(b"", 1), Err(NotAProbe));
        assert_eq!(parse_probe(b"sh: 1: Syntax error\n", 1), Err(NotAProbe));
        assert_eq!(parse_probe(b"donut-probe 2\nhc=yes\nend\n", 1), Err(NotAProbe), "a future protocol isn't read as this one");
        // A profile's banner before the header is skipped.
        let f = parse_probe(b"Welcome to box!\n\x1b[31mmotd\x1b[0m\ndonut-probe 1\ngit=yes\nend\n", 1).unwrap();
        assert_eq!(f.git, Some(true));
    }

    #[test]
    fn hostile_output_is_cleaned_or_refused() {
        // Control characters, ANSI, bidi overrides and zero-width characters vanish; values that are
        // still not what the key takes are unknown, never passed through.
        let evil = "donut-probe 1\r\nos=Dar\u{202E}win\x1b[2J\r\npm=brew; rm -rf ~\r\nhc=yes\r\n\
            hc_version=hc 0.1\u{2066}.9\u{2069}\x07 \u{200B}\r\nhc_methods=doc.get DOC.SET ../../x machine.exec$(id) a. .b ok_one.two\r\n\
            git=YES\r\ngh=yes\u{0000}\r\ngh_auth=ok\u{0085}\r\ntwg=maybe\r\ncswap=no\r\ncswap=yes\r\nend\r\n";
        let f = parse_probe(evil.as_bytes(), 1).unwrap();
        assert!(f.complete);
        assert_eq!(f.os.as_deref(), Some("Darwin"));
        assert_eq!(f.package_manager, None, "not a package manager name");
        assert_eq!(f.hc_version.as_deref(), Some("hc 0.1.9"));
        assert_eq!(f.hc_methods.as_ref().unwrap(), &["doc.get", "ok_one.two"]);
        assert_eq!(f.git, None, "only yes/no");
        assert_eq!((f.gh, f.gh_auth), (Some(true), Some(AuthState::Ok)), "a NUL and a C1 control are stripped");
        assert_eq!(f.twg, None);
        assert_eq!(f.cswap, Some(false), "the first value wins");
        // A version full of shell metacharacters or too long is refused.
        let f = parse_probe(b"donut-probe 1\nhc=yes\nhc_version=$(reboot)`x`\nend\n", 1).unwrap();
        assert_eq!(f.hc_version, None);
        let f = parse_probe(format!("donut-probe 1\nhc=yes\nhc_version={}\nend\n", "9".repeat(65)).as_bytes(), 1).unwrap();
        assert_eq!(f.hc_version, None);
        // A tool reported missing can't carry facts that need it.
        let f = parse_probe(b"donut-probe 1\nhc=no\nhc_methods=doc.get\nherdr_app_doc=yes\ngh=no\ngh_auth=ok\nend\n", 1).unwrap();
        assert_eq!((f.hc_methods, f.herdr_app_doc, f.gh_auth), (None, None, None));
    }

    #[test]
    fn clean_drops_escape_sequences_whole() {
        assert_eq!(clean("a\u{1b}]0;title\u{7}b\u{1b}[1;31mc\u{1b}]8;;http://x\u{1b}\\d\u{1b}Me"), "abcde");
        assert_eq!(clean("  \u{202e}x\u{2066}y\u{feff}  "), "xy");
        assert_eq!(clean("\u{1b}["), "", "an unfinished sequence takes the rest");
    }

    #[test]
    fn output_is_bounded() {
        // A 10 MB line, then ten thousand lines, then the end: only what fits is read.
        let mut big = String::from("donut-probe 1\nos=Linux\n");
        big.push_str(&"x".repeat(10 << 20));
        big.push('\n');
        for _ in 0..10_000 {
            big.push_str("git=yes\n");
        }
        big.push_str("end\n");
        let f = parse_probe(big.as_bytes(), 1).unwrap();
        assert_eq!(f.os.as_deref(), Some("Linux"));
        assert!(!f.complete, "the end is past the cap");
        assert_eq!(f.git, None);
        // A multi-byte character astride the line cap doesn't panic.
        let mut s = String::from("donut-probe 1\nos=");
        s.push_str(&"é".repeat(MAX_LINE));
        parse_probe(s.as_bytes(), 1).unwrap();
        // Many methods are capped.
        let many: Vec<String> = (0..500).map(|i| format!("a.m{}", "x".repeat(i % 20))).collect();
        let f = parse_probe(format!("donut-probe 1\nhc=yes\nhc_methods={}\nend\n", many.join(" ")).as_bytes(), 1).unwrap();
        assert_eq!(f.hc_methods.unwrap().len(), MAX_METHODS);
        // Invalid UTF-8 is read lossily.
        let f = parse_probe(b"donut-probe 1\nos=Lin\xffux\ngit=yes\nend\n", 1).unwrap();
        assert_eq!((f.os, f.git), (None, Some(true)));
    }

    #[test]
    fn cached_facts_round_trip_and_are_rechecked() {
        let f = parse_probe(FULL.as_bytes(), 1_000).unwrap();
        assert_eq!(HostFacts::from_json(&f.to_json()), Some(f.clone()));
        assert!(!f.is_stale(1_000 + PROBE_TTL_MS - 1));
        assert!(f.is_stale(1_000 + PROBE_TTL_MS));
        assert!(f.is_stale(999), "a clock that went back");
        assert_eq!(HostFacts::from_json("not json"), None);
        assert_eq!(HostFacts::from_json(&"x".repeat(MAX_PROBE_OUTPUT + 1)), None);
        // An older app's cache (fewer fields) reads with the rest unknown; a tampered one is cleaned.
        let old = HostFacts::from_json(r#"{"probed_at_ms":5,"complete":true,"git":true}"#).unwrap();
        assert_eq!((old.git, old.gh), (Some(true), None));
        let bad = HostFacts::from_json("{\"hc_version\":\"\\u202e1.0\",\"hc_methods\":[\"doc.get\",\"$(x)\"],\"os\":\"a b\"}").unwrap();
        assert_eq!(bad.hc_version.as_deref(), Some("1.0"));
        assert_eq!(bad.hc_methods.unwrap(), ["doc.get"]);
        assert_eq!(bad.os, None);
    }

    #[test]
    fn the_command_is_one_single_quoted_sh_script() {
        let script = PROBE_COMMAND.strip_prefix("sh -c '").and_then(|s| s.strip_suffix('\'')).expect("sh -c '…'");
        assert!(!script.contains('\''), "a single quote would end the script early");
        assert!(script.starts_with("PATH=") && script.ends_with("echo end"));
        assert!(script.contains("echo \"donut-probe 1\"") && PROBE_HEADER == "donut-probe 1");
    }

    /// Guided setup's Jira login file (#78) counts as a twg login: run for real with a stand-in
    /// twg that has no profile, first without the file, then with it.
    #[test]
    fn the_jira_login_file_counts_as_a_twg_login() {
        use std::os::unix::fs::PermissionsExt;
        let script = PROBE_COMMAND.strip_prefix("sh -c '").unwrap().strip_suffix('\'').unwrap();
        let home = std::env::temp_dir().join(format!("donut-probe-jira-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let twg = home.join(".local/bin/twg");
        std::fs::write(&twg, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&twg, std::fs::Permissions::from_mode(0o755)).unwrap();
        let probe = || {
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .env_clear()
                .env("HOME", &home)
                .env("PATH", "/usr/bin:/bin")
                .env("SHELL", "/bin/sh")
                .output()
                .unwrap();
            parse_probe(&out.stdout, 7).unwrap()
        };
        let f = probe();
        assert_eq!((f.twg, f.twg_auth), (Some(true), Some(AuthState::LoggedOut)));
        std::fs::create_dir_all(home.join(".config/donut")).unwrap();
        std::fs::write(home.join(".config/donut/jira.env"), "TWG_SITE=example.atlassian.net\n").unwrap();
        assert_eq!(probe().twg_auth, Some(AuthState::Ok));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The script is valid sh (`sh -n`), and run for real on this machine (a scratch HOME, a
    /// plain sh as the login shell, nothing but the system PATH), it prints a probe that parses
    /// to the end. Reads only; touches nothing outside the scratch HOME.
    #[test]
    fn the_script_runs_under_sh() {
        let script = PROBE_COMMAND.strip_prefix("sh -c '").unwrap().strip_suffix('\'').unwrap();
        let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", script]).status().unwrap();
        assert!(ok.success(), "sh -n refuses the probe script");
        let home = std::env::temp_dir().join(format!("donut-probe-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/sh")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&home);
        let f = parse_probe(&out.stdout, 7).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stdout)));
        assert!(f.complete, "{}", String::from_utf8_lossy(&out.stdout));
        assert!(f.os.is_some() && f.package_manager.is_some() && f.hc.is_some() && f.git.is_some());
        assert!(f.gh.is_some() && f.twg.is_some() && f.cswap.is_some() && f.claude.is_some() && f.notifier.is_some());
    }
}
