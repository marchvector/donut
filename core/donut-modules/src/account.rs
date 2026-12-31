//! The Account module (#74): the host's Claude accounts through `cswap`, with each account's
//! 5-hour and 7-day usage, its resets and plan, and which account each Claude Code session in a
//! herdr terminal uses. The functional spec is herdr-app's cswap mod (its probe and card).
//!
//! One fixed script ([`ACCOUNTS_COMMAND`]) gathers everything in one round trip as `@@`-marked
//! sections: `cswap list --json`, the process tree, hc's terminals (address, shell pid,
//! foreground pid) and the Claude Code session records (`~/.claude/sessions/<pid>.json`, and the
//! ones under a `cswap run <n>` profile). A session started plainly uses the host's default
//! login (cswap's active account); one under `~/.claude-swap-backup/sessions/<n>-…/` is pinned to
//! account n. Walking up the process tree from a record's pid to a terminal's pid says which
//! herdr terminal runs it. The script classifies each record's folder itself, so no profile path
//! (which names an email) is printed.
//!
//! [`switch_command`] changes the host's default login (`cswap switch <n>`); the number is a
//! `u32`, never text from the host. Everything the host prints is untrusted: sizes are capped,
//! JSON is read strictly (unknown shapes are dropped, not guessed), and every string is cleaned
//! of control, escape and bidi characters and cut to a short length. Sans IO; donut-ffi runs it.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::probe::clean;

/// The first line of the accounts script's output.
pub const ACCOUNTS_HEADER: &str = "donut-accounts 1";
/// Most bytes of the accounts script's output read.
pub const MAX_ACCOUNTS_OUTPUT: usize = 2 << 20;
/// `cswap list` asks Anthropic for usage, so it can be slow.
pub const ACCOUNTS_TIMEOUT_MS: u64 = 45_000;
/// How often the card polls while it is on screen.
pub const ACCOUNTS_POLL_MS: u64 = 60_000;
/// Most bytes of `cswap switch` output read.
pub const MAX_SWITCH_OUTPUT: usize = 64 << 10;
pub const SWITCH_TIMEOUT_MS: u64 = 60_000;

const MAX_ACCOUNTS: usize = 64;
const MAX_SCOPED: usize = 8;
const MAX_TERMINALS: usize = 4096;
const MAX_PROCESSES: usize = 100_000;
const MAX_RECORDS: usize = 400;
const MAX_TREE_WALK: usize = 40;

/// The script the app runs (no PTY) on the host. A constant: `sh -c` and a single-quoted script
/// with no single quote inside (a test checks). Sections come in a fixed order, the ones a
/// session record could imitate first (the parser keeps the first of each), records last.
pub const ACCOUNTS_COMMAND: &str = r##"sh -c 'PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
export PATH LC_ALL=C NO_COLOR=1
echo "donut-accounts 1"
if command -v cswap >/dev/null 2>&1; then
  echo "@@LIST"; cswap list --json </dev/null 2>/dev/null | head -c 262144; echo
else
  echo "@@NOCSWAP"
fi
echo "@@PS"; ps -A -o pid= -o ppid= </dev/null 2>/dev/null | head -n 100000
echo "@@TERMS"
if command -v hc >/dev/null 2>&1; then
  printf "%s\n" "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"terminal.list\",\"params\":{}}" | hc connect 2>/dev/null | head -c 1048576 | head -n 1
fi
B="$HOME/.claude-swap-backup/sessions"
n=0
for f in "$HOME"/.claude/sessions/*.json "$B"/*/sessions/*.json; do
  [ -f "$f" ] || continue
  n=$((n+1)); [ "$n" -gt 400 ] && break
  case "$f" in
    "$B"/*) d=${f#"$B"/}; a=${d%%-*}; case "$a" in ""|*[!0-9]*) continue;; esac; echo "@@REC pinned $a";;
    *) echo "@@REC default";;
  esac
  head -c 16384 "$f"; echo
done
echo "@@END"'"##;

/// The accounts script's output was not its (no header): a shell that never ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAccounts;

/// One limit (the 5-hour or 7-day window, or a model's 7-day).
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    /// Percent used, 0–100.
    pub pct: u8,
    /// When it resets (ms since the epoch).
    pub resets_at_ms: Option<u64>,
    /// cswap's own "2h 10m", used when the reset time is missing.
    pub countdown: Option<String>,
    /// cswap's reset clock ("21:00", "Jan 3 06:00").
    pub clock: Option<String>,
    /// Where steady use would be by now, 0–100.
    pub expected_pct: Option<f64>,
    pub ahead_of_pace: Option<bool>,
    pub will_last_to_reset: Option<bool>,
    pub projected_exhaustion_ms: Option<u64>,
}

/// How full a limit is: green under 50 %, yellow, orange from 75 %, red from 90 %.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Low,
    Medium,
    High,
    Critical,
}

/// Whether a limit will last to its reset (cswap's projection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    UsedUp,
    /// It runs out before the reset, at the time given.
    RunsOut(u64),
    AheadOfPace,
    WillLast,
}

impl Usage {
    pub fn level(&self) -> Level {
        match self.pct {
            90.. => Level::Critical,
            75.. => Level::High,
            50.. => Level::Medium,
            _ => Level::Low,
        }
    }

    /// The mod's order: used up, runs out (with a time), ahead of pace, will last; else unknown.
    pub fn pace(&self) -> Option<Pace> {
        if self.pct >= 100 {
            return Some(Pace::UsedUp);
        }
        if self.will_last_to_reset == Some(false) {
            if let Some(at) = self.projected_exhaustion_ms {
                return Some(Pace::RunsOut(at));
            }
        }
        if self.ahead_of_pace == Some(true) {
            return Some(Pace::AheadOfPace);
        }
        if self.will_last_to_reset == Some(true) || self.ahead_of_pace == Some(false) {
            return Some(Pace::WillLast);
        }
        None
    }

    /// "4h 24m" until the reset, else cswap's countdown, else empty.
    pub fn resets_in(&self, now_ms: u64) -> String {
        match self.resets_at_ms {
            Some(at) => time_left(at, now_ms),
            None => self.countdown.clone().unwrap_or_default(),
        }
    }
}

/// Time from `now_ms` to `at_ms` as "42m", "4h 24m" or "6d 20h" (0m once passed).
pub fn time_left(at_ms: u64, now_ms: u64) -> String {
    let m = (at_ms.saturating_sub(now_ms) + 30_000) / 60_000;
    if m < 60 {
        format!("{m}m")
    } else if m < 1440 {
        format!("{}h {}m", m / 60, m % 60)
    } else {
        format!("{}d {}h", m / 1440, (m % 1440) / 60)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScopedUsage {
    /// The model's name ("Fable").
    pub name: String,
    pub usage: Usage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub number: u32,
    pub email: Option<String>,
    pub alias: Option<String>,
    pub organization: Option<String>,
    /// The host's default login.
    pub active: bool,
    /// Held out of cswap's auto-rotation.
    pub disabled: bool,
    /// cswap's usage status: `ok`, or why usage couldn't be read (`relogin_required`, …).
    pub usage_status: String,
    pub five_hour: Option<Usage>,
    pub seven_day: Option<Usage>,
    pub scoped: Vec<ScopedUsage>,
    /// The usage shown is the last good reading (the current one failed).
    pub usage_is_last_good: bool,
    /// Seconds since that reading.
    pub usage_age_seconds: Option<f64>,
    pub plan_label: Option<String>,
    /// The plan has expired or its subscription isn't active: what to say.
    pub plan_problem: Option<String>,
    pub login_expires_ms: Option<u64>,
}

impl Account {
    /// What people call it: its alias, else its email, else "Account n".
    pub fn label(&self) -> String {
        self.alias.clone().or_else(|| self.email.clone()).unwrap_or_else(|| format!("Account {}", self.number))
    }

    pub fn usage_ok(&self) -> bool {
        self.usage_status == "ok"
    }
}

/// A Claude Code session in one of the host's herdr terminals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The hc terminal address it runs in.
    pub address: String,
    /// The account it uses (None: no default login and not pinned).
    pub account: Option<u32>,
    /// Started with `cswap run <n>`: keeps its account whatever the default is.
    pub pinned: bool,
    /// Claude Code's session name (may be empty).
    pub name: String,
    pub cwd: String,
}

/// What the accounts script found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accounts {
    /// cswap is on the host (false: the script found none).
    pub cswap: bool,
    /// cswap answered with a list it could read.
    pub listed: bool,
    /// The default login's number.
    pub active: Option<u32>,
    pub accounts: Vec<Account>,
    /// By terminal address.
    pub sessions: Vec<Session>,
    /// The output reached its end marker (not cut short).
    pub complete: bool,
}

impl Accounts {
    pub fn account(&self, number: u32) -> Option<&Account> {
        self.accounts.iter().find(|a| a.number == number)
    }

    pub fn session(&self, address: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.address == address)
    }

    /// The sessions on account `number`.
    pub fn sessions_on(&self, number: u32) -> Vec<&Session> {
        self.sessions.iter().filter(|s| s.account == Some(number)).collect()
    }
}

// ---------------------------------------------------------------- the card

/// The `account_card` setting: the focused session's account, or always the host's default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMode {
    Session,
    Local,
}

impl CardMode {
    pub fn parse(s: &str) -> CardMode {
        if s == "local" {
            CardMode::Local
        } else {
            CardMode::Session
        }
    }
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// "This session" or "Claude account".
    pub title: String,
    /// The account shown, if any.
    pub account: Option<u32>,
    /// The focused session's address when the card follows it.
    pub session: Option<String>,
    pub pinned: bool,
    /// "pinned by cswap run · default is #8".
    pub note: Option<String>,
    /// Why no account is shown.
    pub empty: Option<String>,
    /// How many accounts there are to switch between.
    pub total: u32,
}

/// The card: with `Session` and a focused terminal running a Claude session the probe saw, that
/// session's account; otherwise the host's default login.
pub fn card(a: &Accounts, mode: CardMode, focused: Option<&str>) -> Card {
    let session = match mode {
        CardMode::Session => focused.and_then(|f| a.session(f)),
        CardMode::Local => None,
    };
    let number = match session {
        Some(s) => s.account,
        None => a.active,
    };
    let account = number.and_then(|n| a.account(n));
    let empty = match (account, a.cswap, a.listed) {
        (Some(_), _, _) => None,
        (None, false, _) => Some("cswap isn't installed on this host.".into()),
        (None, true, false) => Some("cswap didn't list any accounts.".into()),
        (None, true, true) if a.accounts.is_empty() => Some("No accounts. Run cswap add on the host.".into()),
        (None, true, true) => Some("No active account. Pick one with Switch.".into()),
    };
    let pinned = session.is_some_and(|s| s.pinned);
    let note = match (pinned, a.active, account) {
        (true, Some(d), Some(acc)) if d != acc.number => Some(format!("pinned by cswap run · default is #{d}")),
        (true, _, _) => Some("pinned by cswap run".into()),
        _ => None,
    };
    Card {
        title: if session.is_some() { "This session" } else { "Claude account" }.into(),
        account: account.map(|x| x.number),
        session: session.map(|s| s.address.clone()),
        pinned,
        note,
        empty,
        total: a.accounts.len() as u32,
    }
}

// ---------------------------------------------------------------- parsing

/// Parse what [`ACCOUNTS_COMMAND`] printed. Lines before the header are skipped; the list, the
/// process tree and the terminals are each read from their first section only; records are
/// matched to live terminals through the process tree.
pub fn parse_accounts(out: &[u8]) -> Result<Accounts, NotAccounts> {
    let out = &out[..out.len().min(MAX_ACCOUNTS_OUTPUT)];
    let text = String::from_utf8_lossy(out);
    let mut lines = text.split('\n');
    if !lines.by_ref().any(|l| l.trim_end_matches('\r') == ACCOUNTS_HEADER) {
        return Err(NotAccounts);
    }

    #[derive(PartialEq)]
    enum Sec {
        None,
        List,
        Ps,
        Terms,
        Rec(Option<u32>),
    }
    let mut r = Accounts::default();
    let (mut list, mut ps, mut terms): (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut recs: Recs = Vec::new();
    let mut sec = Sec::None;
    let mut body = String::new();
    type Recs = Vec<(Option<u32>, String)>;
    fn flush(sec: &Sec, body: &mut String, list: &mut Option<String>, ps: &mut Option<String>, terms: &mut Option<String>, recs: &mut Recs) {
        let b = std::mem::take(body);
        match sec {
            Sec::List if list.is_none() => *list = Some(b),
            Sec::Ps if ps.is_none() => *ps = Some(b),
            Sec::Terms if terms.is_none() => *terms = Some(b),
            Sec::Rec(p) if recs.len() < MAX_RECORDS => recs.push((*p, b)),
            _ => {}
        }
    }
    let mut seen_cswap = false;
    for line in lines {
        let line = line.trim_end_matches('\r');
        if let Some(marker) = line.strip_prefix("@@") {
            let next = match marker {
                "LIST" => Some(Sec::List),
                "NOCSWAP" => Some(Sec::None),
                "PS" => Some(Sec::Ps),
                "TERMS" => Some(Sec::Terms),
                "REC default" => Some(Sec::Rec(None)),
                "END" => Some(Sec::None),
                m => m.strip_prefix("REC pinned ").and_then(account_number).map(|n| Sec::Rec(Some(n))),
            };
            if let Some(next) = next {
                flush(&sec, &mut body, &mut list, &mut ps, &mut terms, &mut recs);
                if !seen_cswap && (marker == "LIST" || marker == "NOCSWAP") {
                    seen_cswap = true;
                    r.cswap = marker == "LIST";
                }
                if marker == "END" {
                    r.complete = true;
                    break;
                }
                sec = next;
                continue;
            }
        }
        if sec != Sec::None {
            body.push_str(line);
            body.push('\n');
        }
    }
    flush(&sec, &mut body, &mut list, &mut ps, &mut terms, &mut recs);

    if let Some(v) = list.as_deref().and_then(|l| serde_json::from_str::<Value>(l.trim()).ok()) {
        if let Some((active, accounts)) = read_list(&v) {
            r.listed = true;
            r.active = active;
            r.accounts = accounts;
        }
    }
    let parents = ps.as_deref().map(read_ps).unwrap_or_default();
    let terminals = terms.as_deref().map(read_terminals).unwrap_or_default();
    let mut sessions: BTreeMap<String, Session> = BTreeMap::new();
    for (pinned, body) in &recs {
        let Ok(rec) = serde_json::from_str::<Value>(body.trim()) else { continue };
        let Some(pid) = rec.get("pid").and_then(Value::as_u64).filter(|&p| p > 1 && p <= u32::MAX as u64) else { continue };
        // Its process is gone: a record left behind.
        if !parents.contains_key(&pid) {
            continue;
        }
        let Some(address) = terminal_of(pid, &parents, &terminals) else { continue };
        sessions.insert(
            address.clone(),
            Session {
                address,
                account: pinned.or(r.active),
                pinned: pinned.is_some(),
                name: str_field(rec.get("name"), 80).unwrap_or_default(),
                cwd: str_field(rec.get("cwd"), 512).unwrap_or_default(),
            },
        );
    }
    r.sessions = sessions.into_values().collect();
    Ok(r)
}

/// An account number as cswap prints them: 1–99999, digits only.
fn account_number(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 5 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|&n| n > 0)
}

fn number_value(v: Option<&Value>) -> Option<u32> {
    v.and_then(Value::as_u64).filter(|&n| (1..=99_999).contains(&n)).map(|n| n as u32)
}

/// A string field, cleaned and cut to `max` chars; None when missing, not a string or empty.
fn str_field(v: Option<&Value>, max: usize) -> Option<String> {
    let s = clean(v?.as_str()?);
    let s: String = s.chars().take(max).collect();
    let s = s.trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn read_list(v: &Value) -> Option<(Option<u32>, Vec<Account>)> {
    let arr = v.get("accounts")?.as_array()?;
    let mut accounts: Vec<Account> = Vec::new();
    for a in arr.iter().take(MAX_ACCOUNTS) {
        let Some(acc) = read_account(a) else { continue };
        if accounts.iter().any(|x| x.number == acc.number) {
            continue;
        }
        accounts.push(acc);
    }
    let named = number_value(v.get("activeAccountNumber")).filter(|n| accounts.iter().any(|a| a.number == *n));
    let active = named.or_else(|| accounts.iter().find(|a| a.active).map(|a| a.number));
    for a in &mut accounts {
        a.active = Some(a.number) == active;
    }
    Some((active, accounts))
}

fn read_account(a: &Value) -> Option<Account> {
    let number = number_value(a.get("number"))?;
    let usage_status = str_field(a.get("usageStatus"), 40)
        .filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ')))
        .unwrap_or_else(|| "ok".into());
    let (usage, last_good) = match a.get("usage").filter(|u| u.is_object()) {
        Some(u) => (Some(u), false),
        None => (a.get("lastGoodUsage").filter(|u| u.is_object()), true),
    };
    let scoped = usage
        .and_then(|u| u.get("scoped"))
        .and_then(Value::as_array)
        .map(|s| {
            s.iter()
                .take(MAX_SCOPED)
                .filter_map(|x| Some(ScopedUsage { name: str_field(x.get("name"), 40).unwrap_or_else(|| "Model".into()), usage: read_usage(x)? }))
                .collect()
        })
        .unwrap_or_default();
    let five_hour = usage.and_then(|u| u.get("fiveHour")).and_then(read_usage);
    let seven_day = usage.and_then(|u| u.get("sevenDay")).and_then(read_usage);
    let age_key = if last_good { "lastGoodAgeSeconds" } else { "usageAgeSeconds" };
    let plan = a.get("plan").filter(|p| p.is_object());
    let plan_problem = plan.and_then(|p| {
        if p.get("expired").and_then(Value::as_bool) == Some(true) {
            return Some("plan expired".to_string());
        }
        str_field(p.get("subscriptionStatus"), 32).filter(|s| s != "active")
    });
    Some(Account {
        number,
        email: str_field(a.get("email"), 128),
        alias: str_field(a.get("alias"), 64),
        organization: str_field(a.get("organizationName"), 96),
        active: a.get("active").and_then(Value::as_bool) == Some(true),
        disabled: a.get("disabled").and_then(Value::as_bool) == Some(true),
        usage_is_last_good: last_good && (five_hour.is_some() || seven_day.is_some()),
        usage_status,
        five_hour,
        seven_day,
        scoped,
        usage_age_seconds: a.get(age_key).and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.0 && *s < 1e10),
        plan_label: plan.and_then(|p| str_field(p.get("label"), 32)),
        plan_problem,
        login_expires_ms: a.get("loginExpiresAt").and_then(Value::as_str).and_then(parse_time),
    })
}

fn read_usage(u: &Value) -> Option<Usage> {
    if !u.is_object() {
        return None;
    }
    let pct = u.get("pct").and_then(Value::as_f64).filter(|p| p.is_finite())?;
    Some(Usage {
        pct: pct.round().clamp(0.0, 100.0) as u8,
        resets_at_ms: u.get("resetsAt").and_then(Value::as_str).and_then(parse_time),
        countdown: str_field(u.get("countdown"), 24),
        clock: str_field(u.get("clock"), 24),
        expected_pct: u.get("expectedPct").and_then(Value::as_f64).filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 100.0)),
        ahead_of_pace: u.get("aheadOfPace").and_then(Value::as_bool),
        will_last_to_reset: u.get("willLastToReset").and_then(Value::as_bool),
        projected_exhaustion_ms: u.get("projectedExhaustionAt").and_then(Value::as_str).and_then(parse_time),
    })
}

/// pid → parent pid, from `ps -A -o pid= -o ppid=`.
fn read_ps(body: &str) -> HashMap<u64, u64> {
    let mut m = HashMap::new();
    for l in body.lines().take(MAX_PROCESSES) {
        let mut it = l.split_whitespace();
        let (Some(a), Some(b), None) = (it.next(), it.next(), it.next()) else { continue };
        if let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>()) {
            if a > 0 {
                m.insert(a, b);
            }
        }
    }
    m
}

/// pid → terminal address, for each live terminal's shell and its foreground process. Only this
/// host's terminals: another machine's (`machine/t12`) pids are that machine's, and one equal to
/// a local pid would put a local session in a remote terminal.
fn read_terminals(body: &str) -> HashMap<u64, String> {
    let mut m = HashMap::new();
    let Some(v) = body.lines().find(|l| !l.trim().is_empty()).and_then(|l| serde_json::from_str::<Value>(l).ok()) else { return m };
    let Some(ts) = v.pointer("/result/terminals").and_then(Value::as_array) else { return m };
    for t in ts.iter().take(MAX_TERMINALS) {
        let Some(address) = t.get("address").and_then(Value::as_str).filter(|a| is_address(a) && !a.contains('/')) else { continue };
        if t.get("state").and_then(Value::as_str).is_some_and(|s| s != "live") {
            continue;
        }
        for pid in [t.get("pid"), t.pointer("/foreground/pid")].into_iter().flatten().filter_map(Value::as_u64) {
            if pid > 1 {
                m.entry(pid).or_insert_with(|| address.to_owned());
            }
        }
    }
    m
}

/// hc addresses: `t12` or `machine/t12` (as donut-hc's `is_address`).
pub fn is_address(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 128
        && a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
        && !a.starts_with(['-', '/', '.'])
}

/// The terminal a process runs in: walk up its parents to a terminal's pid.
fn terminal_of(pid: u64, parents: &HashMap<u64, u64>, terminals: &HashMap<u64, String>) -> Option<String> {
    let mut p = pid;
    for _ in 0..MAX_TREE_WALK {
        if let Some(a) = terminals.get(&p) {
            return Some(a.clone());
        }
        match parents.get(&p) {
            Some(&q) if q > 1 && q != p => p = q,
            _ => return None,
        }
    }
    None
}

/// An RFC 3339 time (`2026-12-31T05:00:00+00:00`, `…Z`, with or without fractions) as ms since
/// the epoch. Anything else is None.
pub fn parse_time(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20 || b.len() > 40 {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        t.bytes().all(|c| c.is_ascii_digit()).then(|| t.parse().ok())?
    };
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (y, mo, d, h, mi, sec) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    let mut ms = 0i64;
    if b[i] == b'.' {
        let start = i + 1;
        i = start;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let frac = &s[start..i.min(start + 3)];
        ms = frac.parse::<i64>().ok()? * 10i64.pow(3 - frac.len() as u32);
    }
    let offset_min = match &s[i..] {
        "Z" | "z" => 0,
        tz if tz.len() == 6 && matches!(tz.as_bytes()[0], b'+' | b'-') && tz.as_bytes()[3] == b':' => {
            let oh = num(i + 1..i + 3)?;
            let om = num(i + 4..i + 6)?;
            if oh > 23 || om > 59 {
                return None;
            }
            let o = oh * 60 + om;
            if tz.starts_with('-') {
                -o
            } else {
                o
            }
        }
        _ => return None,
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset_min * 60;
    u64::try_from(secs * 1000 + ms).ok()
}

// ---------------------------------------------------------------- switching

/// `cswap switch <n>` on the host: the default login becomes account n. Sessions started with
/// `cswap run` keep theirs. The exit status is printed last as `@@EXIT <code>`.
pub fn switch_command(number: u32) -> String {
    format!(
        "sh -c 'PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH\"\nexport PATH LC_ALL=C NO_COLOR=1\n\
         o=$(cswap switch {number} --json </dev/null 2>&1); r=$?\nprintf \"%s\\n\" \"$o\" | head -c 65536\necho\necho \"@@EXIT $r\"'"
    )
}

/// The account number in a [`switch_command`] (testsshd answers it).
pub fn parse_switch_command(cmd: &str) -> Option<u32> {
    let rest = cmd.split_once("cswap switch ")?.1;
    let n = account_number(rest.split(' ').next()?)?;
    (switch_command(n) == cmd).then_some(n)
}

/// Whether the switch worked, from its output: the last `@@EXIT` line's status; on failure the
/// reason (cswap's JSON `error`, else its last line), cleaned and short.
pub fn parse_switch(out: &[u8]) -> Result<(), String> {
    let out = &out[..out.len().min(MAX_SWITCH_OUTPUT + 64)];
    let text = String::from_utf8_lossy(out);
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let Some(at) = lines.iter().rposition(|l| l.starts_with("@@EXIT ")) else {
        return Err("cswap didn't finish".into());
    };
    let code: Option<i32> = lines[at]["@@EXIT ".len()..].trim().parse().ok();
    if code == Some(0) {
        return Ok(());
    }
    let body = lines[..at].join("\n");
    let reason = serde_json::from_str::<Value>(body.trim())
        .ok()
        .and_then(|v| text_of_error(&v))
        .or_else(|| lines[..at].iter().rev().map(|l| clean(l)).find(|l| !l.is_empty()))
        .map(|s| s.chars().take(200).collect::<String>())
        .unwrap_or_else(|| match code {
            Some(127) => "cswap isn't installed on this host".into(),
            Some(c) => format!("cswap exited {c}"),
            None => "cswap failed".into(),
        });
    Err(reason)
}

fn text_of_error(v: &Value) -> Option<String> {
    str_field(v.get("error"), 200).or_else(|| str_field(v.pointer("/error/message"), 200))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"{
  "schemaVersion": 1,
  "activeAccountNumber": 8,
  "accounts": [
    {"number": 3, "email": "three@example.com", "active": false, "usageStatus": "relogin_required", "usage": null,
     "lastGoodUsage": {"fiveHour": {"pct": 0.0}, "sevenDay": {"pct": 12.4, "resetsAt": "2026-12-27T20:00:00+00:00", "countdown": "0m", "clock": "Dec 27 12:00"}},
     "lastGoodAgeSeconds": 812511.6, "plan": {"label": "Team", "subscriptionStatus": "active", "expired": false}},
    {"number": 8, "email": "eight@example.com", "alias": "work", "active": true, "usageStatus": "ok",
     "usage": {"fiveHour": {"pct": 8.0, "resetsAt": "2026-12-31T05:00:00+00:00", "countdown": "2h 10m", "clock": "21:00"},
               "sevenDay": {"pct": 17.0, "resetsAt": "2027-01-03T14:00:00+00:00", "expectedPct": 50.5, "aheadOfPace": false, "willLastToReset": true},
               "scoped": [{"pct": 0.0, "resetsAt": "2027-01-03T14:00:00+00:00", "name": "Fable"}]},
     "usageAgeSeconds": 124.1, "loginExpiresAt": "2027-01-08T04:59:22Z", "plan": {"label": "Max", "subscriptionStatus": "active"}},
    {"number": 9, "email": "nine@example.com", "active": false, "disabled": true, "usageStatus": "ok",
     "usage": {"fiveHour": {"pct": 96.0}, "sevenDay": {"pct": 80, "willLastToReset": false, "projectedExhaustionAt": "2027-01-01T00:00:00Z"}},
     "plan": {"label": "Pro", "expired": true}}
  ]
}"#;

    fn terms(list: &[(&str, u64, Option<u64>)]) -> String {
        let ts: Vec<Value> = list
            .iter()
            .map(|(a, pid, fg)| {
                let mut t = serde_json::json!({"address": a, "pid": pid, "state": "live"});
                if let Some(fg) = fg {
                    t["foreground"] = serde_json::json!({"pid": fg});
                }
                t
            })
            .collect();
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {"terminals": ts}}).to_string()
    }

    fn output() -> String {
        format!(
            "banner from a profile\n{ACCOUNTS_HEADER}\n@@LIST\n{LIST}\n@@PS\n  100     1\n  200   100\n  201   200\n  300     1\n  301   300\n  302   301\n  400     1\n  401   400\n@@TERMS\n{}\n\
             @@REC default\n{{\"pid\": 201, \"name\": \"fix-login\", \"cwd\": \"/srv/app\"}}\n\
             @@REC pinned 3\n{{\"pid\": 302, \"name\": \"docs\\u202e\", \"cwd\": \"/srv/docs\"}}\n\
             @@REC default\n{{\"pid\": 999, \"name\": \"gone\"}}\n\
             @@REC default\n{{\"pid\": 5000, \"name\": \"stale: a terminal pid ps doesn't list\"}}\n\
             @@REC default\n{{\"pid\": 401, \"name\": \"not herdr\"}}\n@@END\n",
            terms(&[("t1", 100, Some(201)), ("t2", 300, None), ("m1/t9", 5000, None)])
        )
    }

    #[test]
    fn reads_accounts_usage_and_sessions() {
        let a = parse_accounts(output().as_bytes()).unwrap();
        assert!(a.cswap && a.listed && a.complete);
        assert_eq!(a.active, Some(8));
        assert_eq!(a.accounts.iter().map(|x| x.number).collect::<Vec<_>>(), [3, 8, 9]);
        let eight = a.account(8).unwrap();
        assert!(eight.active && eight.usage_ok() && !eight.usage_is_last_good);
        assert_eq!(eight.label(), "work");
        let five = eight.five_hour.as_ref().unwrap();
        assert_eq!((five.pct, five.resets_at_ms), (8, Some(parse_time("2026-12-31T05:00:00Z").unwrap())));
        assert_eq!(five.clock.as_deref(), Some("21:00"));
        let seven = eight.seven_day.as_ref().unwrap();
        assert_eq!((seven.pace(), seven.expected_pct), (Some(Pace::WillLast), Some(50.5)));
        assert_eq!(eight.scoped[0].name, "Fable");
        assert_eq!(eight.plan_label.as_deref(), Some("Max"));
        assert_eq!(eight.login_expires_ms, parse_time("2027-01-08T04:59:22+00:00"));
        let three = a.account(3).unwrap();
        assert!(!three.usage_ok() && three.usage_is_last_good, "the last good reading stands in");
        assert_eq!(three.seven_day.as_ref().unwrap().pct, 12);
        assert_eq!(three.usage_age_seconds, Some(812511.6));
        let nine = a.account(9).unwrap();
        assert!(nine.disabled);
        assert_eq!(nine.plan_problem.as_deref(), Some("plan expired"));
        assert_eq!(nine.five_hour.as_ref().unwrap().level(), Level::Critical);
        assert_eq!(nine.seven_day.as_ref().unwrap().pace(), Some(Pace::RunsOut(parse_time("2027-01-01T00:00:00Z").unwrap())));

        assert_eq!(a.sessions.len(), 2, "{:#?}", a.sessions);
        let t1 = a.session("t1").unwrap();
        assert_eq!((t1.account, t1.pinned, t1.name.as_str(), t1.cwd.as_str()), (Some(8), false, "fix-login", "/srv/app"));
        let t2 = a.session("t2").unwrap();
        assert_eq!((t2.account, t2.pinned, t2.name.as_str()), (Some(3), true, "docs"), "pinned, through two parents, bidi stripped");
        assert_eq!(a.sessions_on(8).len(), 1);
    }

    #[test]
    fn the_card_follows_the_setting() {
        let a = parse_accounts(output().as_bytes()).unwrap();
        let c = card(&a, CardMode::Session, Some("t2"));
        assert_eq!((c.title.as_str(), c.account, c.pinned, c.total), ("This session", Some(3), true, 3));
        assert_eq!(c.note.as_deref(), Some("pinned by cswap run · default is #8"));
        let c = card(&a, CardMode::Local, Some("t2"));
        assert_eq!((c.title.as_str(), c.account, c.session, c.note), ("Claude account", Some(8), None, None));
        let c = card(&a, CardMode::Session, Some("t7"));
        assert_eq!((c.title.as_str(), c.account), ("Claude account", Some(8)), "a terminal with no session: the default");
        let c = card(&a, CardMode::Session, None);
        assert_eq!(c.account, Some(8));
        assert_eq!(CardMode::parse("local"), CardMode::Local);
        assert_eq!(CardMode::parse("nonsense"), CardMode::Session);

        let none = parse_accounts(format!("{ACCOUNTS_HEADER}\n@@NOCSWAP\n@@PS\n@@TERMS\n@@END\n").as_bytes()).unwrap();
        assert!(!none.cswap && none.complete);
        assert_eq!(card(&none, CardMode::Session, None).empty.as_deref(), Some("cswap isn't installed on this host."));
        let empty = parse_accounts(format!("{ACCOUNTS_HEADER}\n@@LIST\n{{\"accounts\": []}}\n@@END\n").as_bytes()).unwrap();
        assert!(card(&empty, CardMode::Session, None).empty.unwrap().contains("cswap add"));
        let no_active = parse_accounts(format!("{ACCOUNTS_HEADER}\n@@LIST\n{{\"accounts\": [{{\"number\": 2}}]}}\n@@END\n").as_bytes()).unwrap();
        assert_eq!(no_active.active, None);
        assert!(card(&no_active, CardMode::Session, None).empty.unwrap().contains("Switch"));
        let junk = parse_accounts(format!("{ACCOUNTS_HEADER}\n@@LIST\nError: not json\n@@END\n").as_bytes()).unwrap();
        assert!(junk.cswap && !junk.listed);
        assert!(card(&junk, CardMode::Session, None).empty.unwrap().contains("didn't list"));
    }

    #[test]
    fn hostile_output_is_bounded_and_cleaned() {
        assert_eq!(parse_accounts(b"no header here\n@@LIST\n{}\n"), Err(NotAccounts));
        let evil_list = r#"{"activeAccountNumber": 77, "accounts": [
            {"number": 1, "email": "a\u001b]8;;http://x\u0007b@example.com\u202e", "alias": "\u0000", "usageStatus": "ok; rm -rf",
             "usage": {"fiveHour": {"pct": 1e300, "resetsAt": "tomorrow"}, "sevenDay": {"pct": -5, "expectedPct": "NaN"}}, "plan": {"label": "x"}},
            {"number": 1, "email": "dupe@example.com"},
            {"number": 0}, {"number": -2}, {"number": "4"}, {"number": 123456},
            {"number": 2, "active": true, "email": 42}
        ]}"#;
        // A record that forges a later LIST and PS section, and a pinned marker with a non-number.
        let out = format!(
            "{ACCOUNTS_HEADER}\n@@LIST\n{evil_list}\n@@PS\n10 1\n11 10\n@@TERMS\n{}\n@@REC default\n{{\"pid\": 11}}\n@@LIST\n{{\"accounts\": [{{\"number\": 5, \"active\": true}}]}}\n@@PS\n12 10\n@@REC pinned 3x\n{{\"pid\": 12}}\n@@REC pinned 99999999\n{{\"pid\": 12}}\n",
            terms(&[("t1", 10, None), ("-bad", 11, None), ("t$(id)", 12, None)])
        );
        let a = parse_accounts(out.as_bytes()).unwrap();
        assert!(!a.complete, "no end marker");
        assert_eq!(a.accounts.iter().map(|x| x.number).collect::<Vec<_>>(), [1, 2], "the first list only, valid numbers once");
        assert_eq!(a.active, Some(2), "77 isn't listed: the one marked active");
        let one = a.account(1).unwrap();
        assert_eq!(one.email.as_deref(), Some("ab@example.com"));
        assert_eq!((one.alias.clone(), one.usage_status.as_str()), (None, "ok"));
        assert_eq!(one.five_hour.as_ref().map(|u| (u.pct, u.resets_at_ms)), Some((100, None)));
        assert_eq!(one.seven_day.as_ref().map(|u| (u.pct, u.expected_pct)), Some((0, None)));
        assert_eq!(a.account(2).unwrap().email, None);
        assert_eq!(a.sessions.len(), 1, "pid 12 isn't in the first PS section");
        assert_eq!(a.session("t1").unwrap().account, Some(2));

        // Sizes: a huge output is cut, a process loop ends.
        let mut big = format!("{ACCOUNTS_HEADER}\n@@PS\n");
        while big.len() < MAX_ACCOUNTS_OUTPUT + 10 {
            big.push_str("1 2\n");
        }
        assert!(parse_accounts(big.as_bytes()).is_ok());
        let looped = format!("{ACCOUNTS_HEADER}\n@@PS\n20 21\n21 20\n@@TERMS\n{}\n@@REC default\n{{\"pid\": 20}}\n@@END\n", terms(&[("t1", 5, None)]));
        assert!(parse_accounts(looped.as_bytes()).unwrap().sessions.is_empty());
    }

    /// Another machine's terminal whose pid happens to be a local process's ancestor, and a
    /// finished terminal whose pid was reused, place no session.
    #[test]
    fn only_this_hosts_live_terminals_place_sessions() {
        let mut ts: Value = serde_json::from_str(&terms(&[("gamestation/t3", 70, None), ("t4", 80, None)])).unwrap();
        ts["result"]["terminals"][1]["state"] = "finished".into();
        let out = format!(
            "{ACCOUNTS_HEADER}\n@@LIST\n{{\"accounts\": [{{\"number\": 1, \"active\": true}}]}}\n@@PS\n70 1\n71 70\n80 1\n81 80\n@@TERMS\n{ts}\n\
             @@REC default\n{{\"pid\": 71}}\n@@REC default\n{{\"pid\": 81}}\n@@END\n"
        );
        let a = parse_accounts(out.as_bytes()).unwrap();
        assert!(a.sessions.is_empty(), "{:#?}", a.sessions);
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-31T05:00:00+00:00"), Some(1_798_693_200_000));
        assert_eq!(parse_time("2026-12-30T21:00:00-08:00"), parse_time("2026-12-31T05:00:00Z"));
        assert_eq!(parse_time("2026-12-31T05:00:00.25Z"), Some(1_798_693_200_250));
        for bad in ["", "tomorrow", "2026-13-01T00:00:00Z", "2026-12-31T05:00:00", "2026-12-31T05:00:00+0000", "２026-12-31T05:00:00Z", "2026-12-31T05:00:00.Z"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        assert_eq!(time_left(60_000 * 42, 0), "42m");
        assert_eq!(time_left(60_000 * (4 * 60 + 24), 0), "4h 24m");
        assert_eq!(time_left(60_000 * (6 * 1440 + 20 * 60), 0), "6d 20h");
        assert_eq!(time_left(0, 5), "0m");
        let u = Usage { pct: 50, resets_at_ms: None, countdown: Some("2h".into()), clock: None, expected_pct: None, ahead_of_pace: Some(true), will_last_to_reset: None, projected_exhaustion_ms: None };
        assert_eq!((u.resets_in(0), u.level(), u.pace()), ("2h".to_string(), Level::Medium, Some(Pace::AheadOfPace)));
        assert_eq!(Usage { pct: 100, ..u.clone() }.pace(), Some(Pace::UsedUp));
        assert_eq!(Usage { pct: 75, ahead_of_pace: None, ..u.clone() }.pace(), None);
        assert_eq!(Usage { pct: 75, ..u }.level(), Level::High);
    }

    #[test]
    fn switching() {
        let cmd = switch_command(7);
        assert!(cmd.contains("cswap switch 7 --json"));
        assert_eq!(parse_switch_command(&cmd), Some(7));
        assert_eq!(parse_switch_command(&cmd.replace("switch 7", "switch 7;id")), None);
        assert_eq!(parse_switch_command("cswap switch 7"), None);
        assert_eq!(parse_switch(b"{\"ok\": true}\n\n@@EXIT 0\n"), Ok(()));
        assert_eq!(parse_switch(b"{\"error\": \"no such account\\u001b[31m\"}\n\n@@EXIT 1\n"), Err("no such account".into()));
        assert_eq!(parse_switch(b"@@EXIT 0\nboom\n\n@@EXIT 2\n"), Err("boom".into()), "the last status counts");
        assert_eq!(parse_switch(b"sh: cswap: not found\n\n@@EXIT 127\n"), Err("sh: cswap: not found".into()));
        assert_eq!(parse_switch(b"\n@@EXIT 127\n"), Err("cswap isn't installed on this host".into()));
        assert_eq!(parse_switch(b"half"), Err("cswap didn't finish".into()));
    }

    /// The command is a constant with no single quote inside its quoted script.
    #[test]
    fn commands_are_single_quoted_scripts() {
        for c in [ACCOUNTS_COMMAND.to_string(), switch_command(12)] {
            let inner = c.strip_prefix("sh -c '").and_then(|s| s.strip_suffix('\'')).expect("sh -c '<script>'");
            assert!(!inner.contains('\''), "a single quote inside: {c}");
        }
    }

    /// The real script under sh with a scratch HOME, fake cswap, ps, hc on PATH and session
    /// records (including a pinned profile whose folder names an email that must not be printed).
    #[test]
    fn the_real_script_runs() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("donut-accounts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(home.join(".claude/sessions")).unwrap();
        let pinned = home.join(".claude-swap-backup/sessions/3-secret@example.com/sessions");
        std::fs::create_dir_all(&pinned).unwrap();
        let me = std::process::id();
        std::fs::write(home.join(".claude/sessions/1.json"), format!("{{\"pid\": {me}, \"name\": \"a\"}}")).unwrap();
        std::fs::write(pinned.join("2.json"), "{\"pid\": 2, \"name\": \"b\"}").unwrap();
        let script = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        script("cswap", r#"echo '{"activeAccountNumber": 1, "accounts": [{"number": 1, "active": true}]}'"#);
        script("hc", &format!("cat >/dev/null; echo '{}'", terms(&[("t5", me as u64, None)])));
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(ACCOUNTS_COMMAND.strip_prefix("sh -c '").unwrap().strip_suffix('\'').unwrap())
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!text.contains("secret@example.com"), "{text}");
        assert!(text.contains("@@REC pinned 3"), "{text}");
        let a = parse_accounts(&out.stdout).unwrap();
        assert!(a.complete && a.cswap && a.listed, "{text}");
        assert_eq!(a.active, Some(1));
        let s = a.session("t5").unwrap_or_else(|| panic!("{text}"));
        assert_eq!((s.account, s.pinned, s.name.as_str()), (Some(1), false, "a"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
