//! The Wall layout over FFI (#4): `HcHub.wall_tail(address, lines)` gives a wall card the last
//! lines of its terminal's screen, reading hc (`terminal.read`) at most once per terminal per
//! 2 s however often cards ask (`donut_layout::wall::Throttle`); `wall_columns(width)` picks 2, 3
//! or 4 columns. Cards ask again when their item's status or turn changes, and after
//! `retry_after_ms` when the throttle held a change back. Read-only: nothing here writes to a
//! terminal.

use std::sync::Arc;
use std::time::{Duration, Instant};

use donut_layout::wall::{self, Decision, Revision};

use crate::hub::HcHub;
use crate::{on_runtime, DonutError};

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct WallTail {
    /// The last lines of the screen, oldest first: printable text only, each line bounded.
    pub lines: Vec<String>,
    /// Read from hc just now (false: from the cache).
    pub fresh: bool,
    /// How old `lines` is.
    pub age_ms: u64,
    /// Call again after this long: a change was held back by the throttle, or a working agent is
    /// due a refresh. None: the card is current until its item changes.
    pub retry_after_ms: Option<u64>,
    /// Why the last read failed (`lines` is then the screen from before).
    pub problem: Option<String>,
}

/// Columns for a wall `width` points (iOS) or dp (Android) wide: 2, 3 or 4.
#[uniffi::export]
pub fn wall_columns(width: f64) -> u32 {
    wall::columns(width)
}

fn ms(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128) as u64
}

pub(crate) fn cached(lines: Vec<String>, problem: Option<String>, age: Duration, retry_in: Option<Duration>) -> WallTail {
    WallTail { lines, fresh: false, age_ms: ms(age), retry_after_ms: retry_in.map(ms), problem }
}

#[uniffi::export]
impl HcHub {
    /// The last `lines` (1-50) screen lines of a wall card's terminal, throttled to one
    /// `terminal.read` per terminal per 2 s.
    pub async fn wall_tail(self: Arc<Self>, address: String, lines: u32) -> Result<WallTail, DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { message: "bad terminal address".into() });
        }
        let lines = lines.clamp(1, donut_layout::MAX_TAIL_LINES);
        let revision = {
            let table = self.table.lock().unwrap();
            let rev = table.terminals.get(&address).map(Revision::of);
            // Forget cards whose terminal is gone, while the table is at hand.
            self.wall.lock().unwrap().retain(|a| table.terminals.contains_key(a));
            rev
        }
        .ok_or_else(|| DonutError::Network { message: "no such terminal".into() })?;
        let decision = self.wall.lock().unwrap().decide(&address, &revision, lines, Instant::now());
        match decision {
            Decision::Cached { lines, problem, age, retry_in } => Ok(cached(lines, problem, age, retry_in)),
            Decision::Read => {
                // On the core runtime, so a card that goes away mid-read still reports back and
                // doesn't leave the terminal reserved.
                let hub = self.clone();
                on_runtime(async move {
                    let res = hub.read_screen(address.clone(), wall::read_lines(lines)).await;
                    let mut th = hub.wall.lock().unwrap();
                    match res {
                        Ok(text) => {
                            let lines = th.finish(&address, Ok(&text), Instant::now()).unwrap_or_else(|| wall::tail(&text, lines));
                            Ok(WallTail { lines, fresh: true, age_ms: 0, retry_after_ms: None, problem: None })
                        }
                        Err(e) => {
                            th.finish(&address, Err(e.to_string()), Instant::now());
                            Err(e)
                        }
                    }
                })
                .await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_over_ffi() {
        assert_eq!([wall_columns(390.0), wall_columns(700.0), wall_columns(1024.0)], [2, 3, 4]);
    }

    #[test]
    fn cached_records_carry_the_retry() {
        let t = cached(vec!["a".into()], None, Duration::from_millis(1500), Some(Duration::from_millis(500)));
        assert_eq!((t.fresh, t.age_ms, t.retry_after_ms), (false, 1500, Some(500)));
        assert_eq!(cached(vec![], Some("x".into()), Duration::MAX, None).age_ms, u64::MAX);
    }

    #[test]
    fn revision_follows_the_fixture_table() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/list.json")).unwrap()).unwrap();
        let mut table = donut_hc::Table::default();
        table.snapshot(1, v["result"]["terminals"].as_array().unwrap());
        let blocked = table.terminals.values().find(|t| t.is_blocked()).expect("a blocked agent in the fixture");
        let r = Revision::of(blocked);
        assert_eq!(r.state, "blocked");
        let mut th = wall::Throttle::default();
        let now = Instant::now();
        assert_eq!(th.decide(&blocked.address, &r, 8, now), Decision::Read);
        th.finish(&blocked.address, Ok("Allow Bash(ls)?\n❯ 1. Yes\n  2. No\n\n"), now);
        match th.decide(&blocked.address, &r, 8, now) {
            Decision::Cached { lines, retry_in: None, .. } => assert_eq!(lines, ["Allow Bash(ls)?", "❯ 1. Yes", "  2. No"]),
            d => panic!("{d:?}"),
        }
    }
}
