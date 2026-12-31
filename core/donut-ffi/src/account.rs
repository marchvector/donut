//! The Account module (#74) through UniFFI: the host's Claude accounts from cswap, their usage
//! and the account each herdr session uses (`SshSession::claude_accounts`), switching the
//! host's default login (`SshSession::switch_claude_account`), and what the card shows
//! (`claude_account_card`). Logic and parsing live in `donut_modules::account`.

use std::time::Duration;

use donut_modules::account as a;

use crate::changes::exec_bounded;
use crate::modules::now_ms;
use crate::{on_runtime, DonutError, SshSession};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageLevel {
    /// Under 50 %.
    Low,
    /// 50 % on.
    Medium,
    /// 75 % on.
    High,
    /// 90 % on.
    Critical,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsagePace {
    UsedUp,
    RunsOut,
    AheadOfPace,
    WillLast,
}

/// One limit, ready to draw.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ClaudeUsage {
    /// "5-hour limit", "7-day limit", "Fable · 7-day".
    pub label: String,
    /// 0–100.
    pub pct: u8,
    pub level: UsageLevel,
    pub resets_at_ms: Option<u64>,
    /// "4h 24m" (empty when cswap reported no reset).
    pub resets_in: String,
    /// cswap's reset clock ("21:00").
    pub clock: Option<String>,
    /// Where steady use would be by now (0–100): the tick on the bar.
    pub expected_pct: Option<f64>,
    pub pace: Option<UsagePace>,
    /// "used up", "runs out in 1d 4h", "ahead of pace", "will last".
    pub pace_text: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ClaudeSession {
    /// The hc terminal address.
    pub address: String,
    pub account: Option<u32>,
    /// Started with `cswap run`: keeps its account whatever the default is.
    pub pinned: bool,
    /// Claude Code's session name (may be empty).
    pub name: String,
    pub cwd: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ClaudeAccount {
    pub number: u32,
    /// Its alias, else its email, else "Account n".
    pub label: String,
    pub email: Option<String>,
    pub organization: Option<String>,
    /// The host's default login.
    pub active: bool,
    pub disabled: bool,
    pub usage_ok: bool,
    /// cswap's usage status (`ok`, `relogin_required`, …).
    pub usage_status: String,
    pub five_hour: Option<ClaudeUsage>,
    pub seven_day: Option<ClaudeUsage>,
    /// Per-model 7-day limits.
    pub scoped: Vec<ClaudeUsage>,
    /// The usage shown is the last good reading.
    pub usage_is_last_good: bool,
    /// "usage read 2m ago".
    pub usage_read: Option<String>,
    pub plan_label: Option<String>,
    /// "plan expired", "past_due", …
    pub plan_problem: Option<String>,
    pub login_expires_ms: Option<u64>,
    /// "sign-in expired", "sign-in good for 8d 4h".
    pub login_note: Option<String>,
    /// The sign-in ends within 3 days (or has).
    pub login_expiring: bool,
    /// The herdr sessions on it.
    pub sessions: Vec<ClaudeSession>,
}

/// What the accounts script found on the host.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ClaudeAccounts {
    /// cswap is on the host.
    pub cswap: bool,
    /// cswap listed accounts donut could read.
    pub listed: bool,
    /// The answer reached its end (not cut short).
    pub complete: bool,
    /// The default login's number.
    pub active: Option<u32>,
    pub accounts: Vec<ClaudeAccount>,
    pub sessions: Vec<ClaudeSession>,
    pub fetched_at_ms: u64,
}

/// What the account card shows.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct AccountCard {
    /// "This session" or "Claude account".
    pub title: String,
    pub account: Option<ClaudeAccount>,
    /// The focused session's address when the card follows it.
    pub session: Option<String>,
    pub pinned: bool,
    /// "pinned by cswap run · default is #8".
    pub note: Option<String>,
    /// Why no account is shown.
    pub empty: Option<String>,
    /// Accounts to switch between.
    pub total: u32,
}

fn usage(label: String, u: &a::Usage, now: u64) -> ClaudeUsage {
    let pace = u.pace();
    ClaudeUsage {
        label,
        pct: u.pct,
        level: match u.level() {
            a::Level::Low => UsageLevel::Low,
            a::Level::Medium => UsageLevel::Medium,
            a::Level::High => UsageLevel::High,
            a::Level::Critical => UsageLevel::Critical,
        },
        resets_at_ms: u.resets_at_ms,
        resets_in: u.resets_in(now),
        clock: u.clock.clone(),
        expected_pct: u.expected_pct,
        pace: pace.map(|p| match p {
            a::Pace::UsedUp => UsagePace::UsedUp,
            a::Pace::RunsOut(_) => UsagePace::RunsOut,
            a::Pace::AheadOfPace => UsagePace::AheadOfPace,
            a::Pace::WillLast => UsagePace::WillLast,
        }),
        pace_text: pace.map(|p| match p {
            a::Pace::UsedUp => "used up".into(),
            a::Pace::RunsOut(at) => format!("runs out in {}", a::time_left(at, now)),
            a::Pace::AheadOfPace => "ahead of pace".into(),
            a::Pace::WillLast => "will last".into(),
        }),
    }
}

fn session(s: &a::Session) -> ClaudeSession {
    ClaudeSession { address: s.address.clone(), account: s.account, pinned: s.pinned, name: s.name.clone(), cwd: s.cwd.clone() }
}

const DAY_MS: u64 = 86_400_000;

fn accounts_record(x: &a::Accounts, now: u64) -> ClaudeAccounts {
    let accounts = x
        .accounts
        .iter()
        .map(|acc| ClaudeAccount {
            number: acc.number,
            label: acc.label(),
            email: acc.email.clone(),
            organization: acc.organization.clone(),
            active: acc.active,
            disabled: acc.disabled,
            usage_ok: acc.usage_ok(),
            usage_status: acc.usage_status.clone(),
            five_hour: acc.five_hour.as_ref().map(|u| usage("5-hour limit".into(), u, now)),
            seven_day: acc.seven_day.as_ref().map(|u| usage("7-day limit".into(), u, now)),
            scoped: acc.scoped.iter().map(|s| usage(format!("{} · 7-day", s.name), &s.usage, now)).collect(),
            usage_is_last_good: acc.usage_is_last_good,
            usage_read: acc.usage_age_seconds.map(|s| {
                if s < 90.0 {
                    format!("usage read {}s ago", s.round() as u64)
                } else {
                    format!("usage read {} ago", a::time_left((s * 1000.0) as u64, 0))
                }
            }),
            plan_label: acc.plan_label.clone(),
            plan_problem: acc.plan_problem.clone(),
            login_expires_ms: acc.login_expires_ms,
            login_note: acc.login_expires_ms.map(|at| {
                if at <= now {
                    "sign-in expired".into()
                } else {
                    format!("sign-in good for {}", a::time_left(at, now))
                }
            }),
            login_expiring: acc.login_expires_ms.is_some_and(|at| at < now + 3 * DAY_MS),
            sessions: x.sessions_on(acc.number).into_iter().map(session).collect(),
        })
        .collect();
    ClaudeAccounts {
        cswap: x.cswap,
        listed: x.listed,
        complete: x.complete,
        active: x.active,
        accounts,
        sessions: x.sessions.iter().map(session).collect(),
        fetched_at_ms: now,
    }
}

/// Back to the core's shape, for the card (only what it looks at).
fn core_accounts(x: &ClaudeAccounts) -> a::Accounts {
    a::Accounts {
        cswap: x.cswap,
        listed: x.listed,
        complete: x.complete,
        active: x.active,
        accounts: x
            .accounts
            .iter()
            .map(|c| a::Account {
                number: c.number,
                email: None,
                alias: None,
                organization: None,
                active: c.active,
                disabled: c.disabled,
                usage_status: c.usage_status.clone(),
                five_hour: None,
                seven_day: None,
                scoped: Vec::new(),
                usage_is_last_good: false,
                usage_age_seconds: None,
                plan_label: None,
                plan_problem: None,
                login_expires_ms: None,
            })
            .collect(),
        sessions: x
            .sessions
            .iter()
            .map(|s| a::Session { address: s.address.clone(), account: s.account, pinned: s.pinned, name: s.name.clone(), cwd: s.cwd.clone() })
            .collect(),
    }
}

/// The card for an `account_card` setting (`session` or `local`) and the phone's focused
/// terminal, if any: that session's account when the card follows it, else the default login.
#[uniffi::export]
pub fn claude_account_card(accounts: ClaudeAccounts, mode: String, focused: Option<String>) -> AccountCard {
    let c = a::card(&core_accounts(&accounts), a::CardMode::parse(&mode), focused.as_deref());
    AccountCard {
        title: c.title,
        account: c.account.and_then(|n| accounts.accounts.iter().find(|x| x.number == n).cloned()),
        session: c.session,
        pinned: c.pinned,
        note: c.note,
        empty: c.empty,
        total: c.total,
    }
}

/// How often the card polls while it is on screen (ms).
#[uniffi::export]
pub fn claude_accounts_poll_ms() -> u64 {
    a::ACCOUNTS_POLL_MS
}

pub(crate) async fn fetch(session: &donut_ssh::Session) -> Result<ClaudeAccounts, DonutError> {
    let (out, _cut) =
        exec_bounded(session, a::ACCOUNTS_COMMAND, a::MAX_ACCOUNTS_OUTPUT, Duration::from_millis(a::ACCOUNTS_TIMEOUT_MS)).await?;
    let parsed =
        a::parse_accounts(&out).map_err(|_| DonutError::Network { detail: "the host's account check printed something unexpected".into() })?;
    Ok(accounts_record(&parsed, now_ms()))
}

pub(crate) async fn switch(session: &donut_ssh::Session, number: u32) -> Result<(), DonutError> {
    let (out, _cut) =
        exec_bounded(session, &a::switch_command(number), a::MAX_SWITCH_OUTPUT + 64, Duration::from_millis(a::SWITCH_TIMEOUT_MS)).await?;
    a::parse_switch(&out).map_err(|detail| DonutError::Network { detail })
}

#[uniffi::export]
impl SshSession {
    /// The host's Claude accounts (`cswap list --json`), their 5-hour and 7-day usage, resets and
    /// plan, and the account each Claude Code session in a herdr terminal uses. One bounded exec
    /// of a fixed script (45 s, 2 MiB).
    pub async fn claude_accounts(&self) -> Result<ClaudeAccounts, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move { fetch(&s).await }).await
    }

    /// Make account `number` the host's default login (`cswap switch <n>`). Sessions started with
    /// `cswap run` keep theirs. Ask the person first: it changes the host for every new session.
    pub async fn switch_claude_account(&self, number: u32) -> Result<(), DonutError> {
        let s = self.inner.clone();
        on_runtime(async move { switch(&s, number).await }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ClaudeAccounts {
        let list = r#"{"activeAccountNumber": 2, "accounts": [
            {"number": 1, "email": "one@example.com", "usageStatus": "ok", "loginExpiresAt": "1970-01-01T00:00:00Z",
             "usage": {"fiveHour": {"pct": 91, "resetsAt": "2100-01-01T00:00:00Z"}, "sevenDay": {"pct": 100}, "scoped": [{"name": "Fable", "pct": 3}]},
             "usageAgeSeconds": 30},
            {"number": 2, "alias": "main", "active": true, "usageStatus": "ok", "usage": {"sevenDay": {"pct": 40, "willLastToReset": false, "projectedExhaustionAt": "2100-01-01T00:00:00Z"}},
             "usageAgeSeconds": 7200}]}"#;
        let terms = r#"{"result": {"terminals": [{"address": "t1", "pid": 50}, {"address": "t2", "pid": 60}]}}"#;
        let out = format!(
            "{}\n@@LIST\n{list}\n@@PS\n50 1\n51 50\n60 1\n61 60\n@@TERMS\n{terms}\n@@REC default\n{{\"pid\": 51}}\n@@REC pinned 1\n{{\"pid\": 61, \"name\": \"x\"}}\n@@END\n",
            a::ACCOUNTS_HEADER
        );
        accounts_record(&a::parse_accounts(out.as_bytes()).unwrap(), 1_000)
    }

    #[test]
    fn records_carry_what_the_apps_draw() {
        let x = sample();
        let one = &x.accounts[0];
        assert_eq!((one.label.as_str(), one.login_note.as_deref(), one.login_expiring), ("one@example.com", Some("sign-in expired"), true));
        let five = one.five_hour.as_ref().unwrap();
        assert_eq!((five.level, five.label.as_str()), (UsageLevel::Critical, "5-hour limit"));
        assert!(five.resets_in.ends_with('h'), "{}", five.resets_in);
        assert_eq!(one.seven_day.as_ref().unwrap().pace_text.as_deref(), Some("used up"));
        assert_eq!(one.scoped[0].label, "Fable · 7-day");
        assert_eq!(one.usage_read.as_deref(), Some("usage read 30s ago"));
        assert_eq!(one.sessions.iter().map(|s| s.address.as_str()).collect::<Vec<_>>(), ["t2"]);
        let two = &x.accounts[1];
        assert_eq!((two.label.as_str(), two.active), ("main", true));
        assert_eq!(two.usage_read.as_deref(), Some("usage read 2h 0m ago"));
        assert!(two.seven_day.as_ref().unwrap().pace_text.as_deref().unwrap().starts_with("runs out in "));
        assert_eq!((two.login_note.clone(), two.login_expiring), (None, false));
    }

    #[test]
    fn the_card_through_ffi() {
        let x = sample();
        let c = claude_account_card(x.clone(), "session".into(), Some("t2".into()));
        assert_eq!((c.title.as_str(), c.account.as_ref().map(|a| a.number), c.pinned), ("This session", Some(1), true));
        assert_eq!(c.note.as_deref(), Some("pinned by cswap run · default is #2"));
        let c = claude_account_card(x.clone(), "local".into(), Some("t2".into()));
        assert_eq!((c.title.as_str(), c.account.map(|a| a.number)), ("Claude account", Some(2)));
        let c = claude_account_card(x, "session".into(), Some("t1".into()));
        assert_eq!((c.account.map(|a| a.number), c.pinned, c.total), (Some(2), false, 2));
        assert_eq!(claude_accounts_poll_ms(), 60_000);
    }
}
