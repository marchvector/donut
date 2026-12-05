//! herdr-teams `teams/spend.json` (version 1): per member, per local day, token totals. Port of
//! teams-spend `parseSpend` / teams-rollup's token sums (herdr-mobile `SpendDoc`), held to the same
//! golden answers. The file comes from the host, so it is parsed with caps: anything that isn't
//! the expected shape or is implausibly large is refused; unknown fields are ignored and garbage
//! counts read as zero.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::TeamsDoc;

pub const SPEND_VERSION: u64 = 1;
/// Bytes read from the host at most.
pub const MAX_SPEND_BYTES: usize = 8 << 20;
/// Members with a record at most.
pub const MAX_SPEND_MEMBERS: usize = 10_000;
/// Day records per member at most (herdr-teams prunes long before this).
pub const MAX_SPEND_DAYS: usize = 2_000;
/// One day's counter is clamped here (well above any real day; keeps sums far from overflow).
const MAX_COUNT: f64 = 1e15;
const MAX_ID: usize = 256;
pub const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendDoc {
    /// When herdr-teams last wrote it (as written; display only).
    pub at: Option<String>,
    /// member -> day ("YYYY-MM-DD") -> input + output + cache read + cache write.
    pub days: BTreeMap<String, BTreeMap<String, u64>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemberTokens {
    pub today: u64,
    pub week: u64,
    /// The member has a record in spend.json.
    pub known: bool,
}

/// Token sums over a set of agents. Remote agents spend on another machine's ledger, so they are
/// counted in `remote` and left out of the sums.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub today: u64,
    pub week: u64,
    pub counted: u32,
    pub remote: u32,
}

/// The local days a spend view covers: today and the 7 days ending today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub today: String,
    pub week: [String; 7],
}

impl Window {
    /// `now_ms` since the epoch, `offset_min` the device's current UTC offset in minutes.
    pub fn at(now_ms: i64, offset_min: i32) -> Window {
        Window { today: day_key(now_ms, offset_min), week: std::array::from_fn(|i| day_key(now_ms - i as i64 * DAY_MS, offset_min)) }
    }
}

/// "YYYY-MM-DD" of the local day `ms` falls in, at a fixed UTC offset.
pub fn day_key(ms: i64, offset_min: i32) -> String {
    let local = ms.saturating_add(offset_min.clamp(-24 * 60, 24 * 60) as i64 * 60_000);
    let (y, m, d) = civil_from_days(local.div_euclid(DAY_MS));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-from-epoch to proleptic Gregorian date.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn is_day_key(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// input + output + cacheRead + cacheWrite, each floored; negative, non-numeric or missing is 0.
fn day_total(t: &Value) -> u64 {
    let Some(o) = t.as_object() else { return 0 };
    ["input", "output", "cacheRead", "cacheWrite"]
        .iter()
        .filter_map(|k| o.get(*k).and_then(Value::as_f64))
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| n.min(MAX_COUNT).floor() as u64)
        .sum()
}

impl SpendDoc {
    /// Parse a spend.json. `None` when it isn't version 1 of the expected shape or exceeds a cap;
    /// a member record or day that is malformed on its own is skipped.
    pub fn parse(text: &str) -> Option<SpendDoc> {
        if text.len() > MAX_SPEND_BYTES {
            return None;
        }
        let v: Value = serde_json::from_str(text).ok()?;
        let o = v.as_object()?;
        if o.get("v").and_then(Value::as_u64) != Some(SPEND_VERSION) {
            return None;
        }
        let members = match o.get("members") {
            None | Some(Value::Null) => return Some(SpendDoc { at: at_of(o), days: BTreeMap::new() }),
            Some(m) => m.as_object()?,
        };
        if members.len() > MAX_SPEND_MEMBERS {
            return None;
        }
        let mut days = BTreeMap::new();
        for (member, rec) in members {
            if member.is_empty() || member.len() > MAX_ID {
                continue;
            }
            let Some(ds) = rec.get("days").and_then(Value::as_object) else { continue };
            if ds.len() > MAX_SPEND_DAYS {
                return None;
            }
            let per: BTreeMap<String, u64> = ds.iter().filter(|(d, _)| is_day_key(d)).map(|(d, t)| (d.clone(), day_total(t))).collect();
            days.insert(member.clone(), per);
        }
        Some(SpendDoc { at: at_of(o), days })
    }

    /// A member's tokens today and over the week window.
    pub fn member_tokens(&self, member: &str, w: &Window) -> MemberTokens {
        let Some(per) = self.days.get(member) else { return MemberTokens::default() };
        let today = per.get(&w.today).copied().unwrap_or(0);
        let week = w.week.iter().filter_map(|d| per.get(d)).fold(0u64, |a, n| a.saturating_add(*n));
        MemberTokens { today, week, known: true }
    }
}

fn at_of(o: &serde_json::Map<String, Value>) -> Option<String> {
    o.get("at").and_then(Value::as_str).filter(|s| s.len() <= 64).map(str::to_owned)
}

impl TeamsDoc {
    /// Token sums over the live agents of `teams` (each team's own members, not its subtree).
    pub fn tokens(&self, teams: &[&str], spend: &SpendDoc, w: &Window) -> Tokens {
        let mut t = Tokens::default();
        for team in teams {
            for id in self.members_of(team, Some("agent")) {
                if self.is_remote(id) {
                    t.remote += 1;
                    continue;
                }
                let m = spend.member_tokens(id, w);
                t.counted += u32::from(m.known);
                t.today = t.today.saturating_add(m.today);
                t.week = t.week.saturating_add(m.week);
            }
        }
        t
    }
}

/// Compact token count: "950", "1.2k", "12k", "3.5M", "12M" (herdr-teams `shortTokens`).
pub fn short_tokens(n: f64) -> String {
    if n.is_nan() || n <= 0.0 {
        return "0".into();
    }
    let round = |x: f64| format!("{}", (x + 0.5).floor());
    if n < 1e3 {
        round(n)
    } else if n < 1e6 {
        if n < 1e4 { format!("{:.1}k", n / 1e3) } else { format!("{}k", round(n / 1e3)) }
    } else if n < 1e7 {
        format!("{:.1}M", n / 1e6)
    } else {
        format!("{}M", round(n / 1e6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_keys() {
        assert_eq!(day_key(0, 0), "1970-01-01");
        assert_eq!(day_key(-1, 0), "1969-12-31");
        // 2026-11-22T20:00Z is the 23rd in Auckland (+13h) and still the 22nd in LA (-8h).
        let now = 1_795_377_600_000;
        assert_eq!(day_key(now, 0), "2026-11-22");
        assert_eq!(day_key(now, 13 * 60), "2026-11-23");
        assert_eq!(day_key(now, -8 * 60), "2026-11-22");
        assert_eq!(day_key(951_782_400_000, 0), "2000-02-29");
        let w = Window::at(now, 0);
        assert_eq!(w.week[0], "2026-11-22");
        assert_eq!(w.week[6], "2026-11-16");
        let _ = (day_key(i64::MAX, i32::MAX), day_key(i64::MIN, i32::MIN)); // no panic at the edges
    }

    #[test]
    fn garbage_counts_read_as_zero() {
        let d = SpendDoc::parse(r#"{"v":1,"members":{"a":{"days":{"2026-01-01":{"input":"9","output":-1,"cacheRead":2.9,"extra":5}}}}}"#).unwrap();
        assert_eq!(d.days["a"]["2026-01-01"], 2);
    }

    #[test]
    fn refuses_wrong_shape_and_caps() {
        assert!(SpendDoc::parse("[]").is_none());
        assert!(SpendDoc::parse(r#"{"v":2,"members":{}}"#).is_none());
        assert!(SpendDoc::parse(r#"{"members":{}}"#).is_none());
        assert!(SpendDoc::parse(r#"{"v":1,"members":[]}"#).is_none());
        assert!(SpendDoc::parse("not json").is_none());
        let many: serde_json::Map<String, Value> = (0..=MAX_SPEND_MEMBERS).map(|i| (format!("m{i}"), serde_json::json!({}))).collect();
        assert!(SpendDoc::parse(&serde_json::json!({"v": 1, "members": many}).to_string()).is_none());
        assert!(SpendDoc::parse(&" ".repeat(MAX_SPEND_BYTES + 1)).is_none());
    }

    #[test]
    fn tolerates_missing_and_unknown_fields() {
        let d = SpendDoc::parse(r#"{"v":1,"new":true,"members":{"a":{"session":"x"},"b":7,"c":{"days":{"bad-day":{"input":5},"2026-01-02":{}}}}}"#).unwrap();
        assert!(!d.days.contains_key("a") && !d.days.contains_key("b"));
        assert_eq!(d.days["c"].len(), 1);
        assert_eq!(d.days["c"]["2026-01-02"], 0);
        assert_eq!(SpendDoc::parse(r#"{"v":1}"#).unwrap(), SpendDoc::default());
    }

    #[test]
    fn huge_counts_do_not_overflow() {
        let d = SpendDoc::parse(r#"{"v":1,"members":{"a":{"days":{"2026-01-01":{"input":1e300,"output":1e300,"cacheRead":1e300,"cacheWrite":1e300}}}}}"#).unwrap();
        let w = Window::at(1_767_225_600_000, 0); // 2026-01-01
        assert_eq!(d.member_tokens("a", &w).today, 4e15 as u64);
    }
}
