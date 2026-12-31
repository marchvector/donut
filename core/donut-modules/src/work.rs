//! What the Work modules (GitHub #76, Jira #77) share: how a host CLI is run and how its answer
//! comes back, the problems a CLI can report, and the cleaning every piece of its output gets.
//!
//! A CLI runs as one fixed command (`sh -c '<script>'`, no single quote inside, nothing ever
//! interpolated). Its input (a GraphQL request, twg's argv) goes on **stdin**, never into the
//! command line. The script answers with a small frame, so stdout and stderr can't mix on the one
//! SSH channel:
//!
//! ```text
//! donut-work 1
//! exit=<code>
//! keychain=locked|unlocked|        (macOS, only checked when the CLI failed)
//! err=<stderr, one line, at most 2 KiB>
//! --
//! <stdout, at most 4 MiB>
//! ```
//!
//! Everything in the frame is untrusted: [`parse_frame`] caps it and [`clean_line`] /
//! [`clean_text`] strip escapes, control, bidi and zero-width characters from anything shown.

use crate::probe::{clean, is_hidden};

pub const FRAME_HEADER: &str = "donut-work 1";
/// Most bytes read back from one CLI run (the client drops the channel past it).
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024 + 8 * 1024;
/// How long one CLI run may take.
pub const TIMEOUT_MS: u64 = 30_000;
const MAX_ERR: usize = 2048;

/// A CLI's answer, split out of its frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub exit: i32,
    /// macOS only, and only looked at when the CLI failed.
    pub keychain_locked: Option<bool>,
    /// stderr, cleaned, one line.
    pub err: String,
    pub stdout: Vec<u8>,
    /// The output hit the client's cap: stdout is cut short.
    pub cut: bool,
}

/// Why a Work module can't show its list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The CLI isn't installed (or not on any PATH donut looks at).
    Missing,
    /// The CLI isn't signed in.
    LoggedOut,
    /// gh's login sits in a locked macOS keychain (or an unreachable secret service).
    KeychainLocked,
    /// The CLI is below the version it needs.
    Upgrade,
    /// Watched view with no watched repos.
    NoRepos,
    /// Anything else, as one cleaned line.
    Failed(String),
}

/// Split a CLI's frame. `cut`: the client stopped reading at its cap. Err when the output isn't a
/// frame at all (the script didn't run).
pub fn parse_frame(out: &[u8], cut: bool) -> Result<Frame, Problem> {
    let not_a_frame = || Problem::Failed("The host answered with something donut didn't expect.".into());
    let start = find(out, FRAME_HEADER.as_bytes()).ok_or_else(not_a_frame)?;
    let rest = &out[start + FRAME_HEADER.len()..];
    let rest = rest.strip_prefix(b"\r\n").or_else(|| rest.strip_prefix(b"\n")).ok_or_else(not_a_frame)?;
    let mut exit = None;
    let mut keychain_locked = None;
    let mut err = String::new();
    let mut at = 0;
    loop {
        let Some(nl) = rest[at..].iter().position(|&b| b == b'\n') else { return Err(not_a_frame()) };
        let line = String::from_utf8_lossy(&rest[at..at + nl]);
        let line = line.trim_end_matches('\r');
        at += nl + 1;
        if line == "--" {
            break;
        }
        if let Some(v) = line.strip_prefix("exit=") {
            exit = v.parse::<i32>().ok().filter(|c| (0..=255).contains(c));
        } else if let Some(v) = line.strip_prefix("keychain=") {
            keychain_locked = match v {
                "locked" => Some(true),
                "unlocked" => Some(false),
                _ => None,
            };
        } else if let Some(v) = line.strip_prefix("err=") {
            err = clean_line(v, MAX_ERR);
        } else if at > 16 * 1024 {
            return Err(not_a_frame());
        }
    }
    let exit = exit.ok_or_else(not_a_frame)?;
    Ok(Frame { exit, keychain_locked, err, stdout: rest[at..].to_vec(), cut })
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    // The header must start a line (a login shell may print lines first).
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if (i == 0 || hay[i - 1] == b'\n') && hay[i..].starts_with(needle) {
            return Some(i);
        }
        i += 1;
        if i > 64 * 1024 {
            return None;
        }
    }
    None
}

/// One line of untrusted text, safe to show: escapes, control, bidi and zero-width characters
/// gone, runs of space folded, at most `max` bytes (on a character boundary).
pub fn clean_line(s: &str, max: usize) -> String {
    let c = clean(&s.replace(['\n', '\r', '\t'], " "));
    let mut out = String::with_capacity(c.len().min(max));
    let mut space = false;
    for ch in c.chars() {
        if ch.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            space = true;
            continue;
        }
        space = false;
        if out.len() + ch.len_utf8() > max {
            break;
        }
        out.push(ch);
    }
    out.trim_end().to_owned()
}

/// Multi-line untrusted text (a PR body): like [`clean_line`] but newlines are kept (CRLF folded,
/// at most two blank lines in a row), at most `max` bytes.
pub fn clean_text(s: &str, max: usize) -> String {
    let unified = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut blank = 0;
    for line in unified.split('\n') {
        let l = clean(&line.replace('\t', "    "));
        let l: String = l.chars().filter(|c| !is_hidden(*c)).collect();
        if l.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        if out.len() + l.len() + 1 > max {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&l);
    }
    out.trim().to_owned()
}

/// A web link from outside: `https://host/...` only, no spaces or hidden characters, at most
/// 2 KiB. Anything else is None (the apps only ever open what this lets through).
pub fn safe_url(s: &str) -> Option<String> {
    let rest = s.strip_prefix("https://")?;
    let host_end = rest.find('/').unwrap_or(rest.len());
    let host = &rest[..host_end];
    let ok_host = !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let ok_rest = s.len() <= 2048 && s.chars().all(|c| c.is_ascii_graphic());
    (ok_host && ok_rest).then(|| s.to_owned())
}

/// An ISO 8601 time (`2026-12-01T10:22:33Z`, `…33.123+0000`, `…33+01:00`) as Unix ms.
pub fn parse_iso_ms(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok())?
    };
    let (y, mo, d, h, mi, se) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    let mut ms = 0i64;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let frac = s.get(st..i)?;
        if frac.is_empty() {
            return None;
        }
        ms = format!("{:0<3}", &frac[..frac.len().min(3)]).parse().ok()?;
    }
    let offset_min: i64 = match s.get(i..)? {
        "Z" | "" => 0,
        tz => {
            let sign = match tz.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = tz[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            sign * (digits[..2].parse::<i64>().ok()? * 60 + digits[2..].parse::<i64>().ok()?)
        }
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let (yy, m) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + se - offset_min * 60;
    u64::try_from(secs * 1000 + ms).ok()
}

/// How long ago, the way the panels say it: `5m`, `3h`, `2d`.
pub fn age(then_ms: u64, now_ms: u64) -> String {
    let m = now_ms.saturating_sub(then_ms) as f64 / 60_000.0;
    if m < 60.0 {
        format!("{}m", m.round() as u64)
    } else if m < 1440.0 {
        format!("{}h", (m / 60.0).round() as u64)
    } else {
        format!("{}d", (m / 1440.0).round() as u64)
    }
}

/// gh's or twg's stderr says its token store is locked (macOS keychain, a Linux secret service).
pub fn names_locked_keychain(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    ["interaction is not allowed", "keychain is locked", "-25308", "secret service", "org.freedesktop.secrets", "dbus"]
        .iter()
        .any(|n| e.contains(n))
}

/// Test support: run a fixed command's script under `/bin/sh` with a scratch HOME (holding fake
/// CLIs in `~/.local/bin`, and files named `~/…`), `stdin` on its stdin, and parse the frame it
/// prints.
#[cfg(test)]
pub(crate) fn run_script_for_test(command: &str, fakes: &[(&str, &str)], stdin: &[u8]) -> (Frame, std::path::PathBuf) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let script = command.strip_prefix("sh -c '").and_then(|s| s.strip_suffix('\'')).expect("sh -c '…'");
    let home = std::env::temp_dir().join(format!("donut-work-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let bin = home.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, body) in fakes {
        // `~/…` is a plain file under the scratch HOME; anything else is a fake CLI.
        if let Some(rel) = name.strip_prefix("~/") {
            let p = home.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            continue;
        }
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", script])
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("SHELL", "/bin/sh")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    let f = parse_frame(&out.stdout, false).unwrap_or_else(|_| panic!("not a frame: {}", String::from_utf8_lossy(&out.stdout)));
    (f, home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(exit: i32, kc: &str, err: &str, out: &str) -> Vec<u8> {
        format!("{FRAME_HEADER}\nexit={exit}\nkeychain={kc}\nerr={err}\n--\n{out}").into_bytes()
    }

    #[test]
    fn frames_split_and_noise_before_the_header_is_skipped() {
        let mut out = b"Last login: yesterday\nwelcome\n".to_vec();
        out.extend(frame(0, "", "", "{\"data\":1}\n--\nexit=9\n"));
        let f = parse_frame(&out, false).unwrap();
        assert_eq!((f.exit, f.keychain_locked, f.err.as_str()), (0, None, ""));
        assert_eq!(f.stdout, b"{\"data\":1}\n--\nexit=9\n", "stdout is everything after the first --");
        let f = parse_frame(&frame(1, "locked", "boom\u{1b}[31m red\u{202e}", ""), true).unwrap();
        assert_eq!((f.exit, f.keychain_locked, f.err.as_str(), f.cut), (1, Some(true), "boom red", true));
    }

    #[test]
    fn what_is_not_a_frame_is_refused() {
        for bad in [&b""[..], b"exec: gh\n", b"donut-work 1\nexit=0\n", b"donut-work 1\nexit=999\n--\n", b"xdonut-work 1\nexit=0\n--\n"] {
            assert!(parse_frame(bad, false).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn cleaning_strips_hidden_characters_and_caps() {
        assert_eq!(clean_line("a\u{1b}]0;title\u{7}b\u{200b}c\u{202e}d\n\n e", 100), "abcd e");
        assert_eq!(clean_line(&"é".repeat(100), 5), "éé");
        assert_eq!(clean_text("one\r\n\r\n\r\n\r\ntwo\u{0}\u{2066}x\n", 100), "one\n\ntwox");
        assert!(clean_text(&"line\n".repeat(10_000), 64).len() <= 64);
    }

    #[test]
    fn only_https_links_pass() {
        assert_eq!(safe_url("https://github.com/o/r/pull/1").as_deref(), Some("https://github.com/o/r/pull/1"));
        for bad in ["http://x.y", "javascript:alert(1)", "https://", "https://a b", "https://x.y/\u{202e}", "file:///etc", "https://user@x"] {
            assert_eq!(safe_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn iso_times_parse() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("2026-12-30T12:00:00Z"), Some(1_798_632_000_000));
        assert_eq!(parse_iso_ms("2026-12-30T13:00:00.250+0100"), Some(1_798_632_000_250));
        assert_eq!(parse_iso_ms("2026-12-30T07:00:00-05:00"), Some(1_798_632_000_000));
        for bad in ["", "yesterday", "2026-13-01T00:00:00Z", "2026-12-30T12:00:00+1", "2026-12-30T12:00:00.Z"] {
            assert_eq!(parse_iso_ms(bad), None, "{bad}");
        }
        assert_eq!((age(0, 5 * 60_000), age(0, 3 * 3_600_000), age(0, 2 * 86_400_000), age(10, 0)), ("5m".into(), "3h".into(), "2d".into(), "0m".into()));
    }
}
