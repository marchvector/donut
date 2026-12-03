//! The Wall layout (#4): a grid of live mini-screens, like a security-camera wall.
//!
//! What both apps share lives here, sans IO:
//! - [`columns`]: 2, 3 or 4 columns by the width the wall has.
//! - [`Throttle`]: when a card may read its terminal's screen (`terminal.read`). A card asks again
//!   on every status/turn change, but hc is read **at most once per terminal per
//!   [`MIN_READ_INTERVAL`]**; a change inside that window is answered from the cache with a
//!   `retry_in`, so the change is picked up by one trailing read and never lost.
//! - [`tail`]: the last lines of untrusted screen text, made safe to draw.
//!
//! The wall is read-only: nothing here, nor in the renderers, writes to a terminal.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use donut_hc::HcTerminal;

use crate::eval::status_word;
use crate::spec::{printable, MAX_TAIL_LINES};

/// At most one `terminal.read` per terminal in this window.
pub const MIN_READ_INTERVAL: Duration = Duration::from_secs(2);
/// A working agent's screen changes without hc events; its card is re-read this often.
pub const WORKING_MAX_AGE: Duration = Duration::from_secs(15);
/// A read that never reported back (its task died) stops blocking new reads after this.
pub const IN_FLIGHT_TIMEOUT: Duration = Duration::from_secs(30);
/// Terminals remembered; past this the oldest read is forgotten.
pub const MAX_ENTRIES: usize = 512;
/// Lines a wall card shows when the layout doesn't say.
pub const WALL_LINES: u32 = 8;
/// Characters kept per screen line.
pub const MAX_LINE_CHARS: usize = 300;
/// Extra lines read below the tail, so blank rows under the prompt don't leave a card empty.
pub const READ_SLACK: u32 = 32;

/// Width (points on iOS, dp on Android) below which the wall has 2 columns.
pub const THREE_COLUMNS_FROM: f64 = 600.0;
/// Width from which the wall has 4 columns.
pub const FOUR_COLUMNS_FROM: f64 = 900.0;

/// Columns for a wall this wide: 2 on a phone, 3 on a phone in landscape or a small tablet,
/// 4 on a tablet. Garbage widths (NaN, negative) get 2.
pub fn columns(width: f64) -> u32 {
    if width.is_nan() || width < THREE_COLUMNS_FROM {
        2
    } else if width < FOUR_COLUMNS_FROM {
        3
    } else {
        4
    }
}

/// Lines to ask hc for when a card shows `lines`.
pub fn read_lines(lines: u32) -> u32 {
    lines.clamp(1, MAX_TAIL_LINES) + READ_SLACK
}

/// What makes a card stale: hc's status word, the turn and the status time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub state: String,
    pub turn: u64,
    pub status_ms: Option<u64>,
}

impl Revision {
    pub fn of(t: &HcTerminal) -> Revision {
        Revision { state: status_word(t), turn: t.turn, status_ms: t.status_ms }
    }

    fn working(&self) -> bool {
        self.state == "working"
    }
}

/// The last `n` non-blank-trailing lines of screen text from hc, safe to draw: no control,
/// escape, bidi or zero-width characters (tabs become a space), each line at most
/// [`MAX_LINE_CHARS`] characters, trailing spaces and trailing blank lines dropped.
pub fn tail(text: &str, n: u32) -> Vec<String> {
    let n = n.clamp(1, MAX_TAIL_LINES) as usize;
    // From the end, so a huge reply costs only the lines that are kept (plus trailing blanks).
    let mut lines: Vec<String> = Vec::with_capacity(n);
    for raw in text.rsplit('\n') {
        let mut line: String = raw
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|&c| printable(c))
            .take(MAX_LINE_CHARS)
            .collect();
        line.truncate(line.trim_end().len());
        if lines.is_empty() && line.is_empty() {
            continue; // trailing blank rows under the prompt
        }
        lines.push(line);
        if lines.len() == n {
            break;
        }
    }
    lines.reverse();
    lines
}

/// What a card should do now.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Read the screen, then report with [`Throttle::finish`].
    Read,
    /// Use what was read before. `retry_in`: ask again after this to pick up a change the
    /// throttle held back (or a working agent's next refresh); None when the cache is current.
    Cached { lines: Vec<String>, problem: Option<String>, age: Duration, retry_in: Option<Duration> },
}

#[derive(Debug)]
struct Entry {
    /// Revision and line count the last read was started for.
    revision: Revision,
    lines: u32,
    started: Instant,
    in_flight: bool,
    text: Vec<String>,
    problem: Option<String>,
    /// When the last read finished (the age of `text`).
    read_at: Option<Instant>,
}

/// Per-terminal read throttle and cache for wall cards. Time is passed in, so it is tested
/// without sleeping.
#[derive(Debug)]
pub struct Throttle {
    min_interval: Duration,
    working_max_age: Duration,
    entries: HashMap<String, Entry>,
}

impl Default for Throttle {
    fn default() -> Self {
        Throttle::new(MIN_READ_INTERVAL, WORKING_MAX_AGE)
    }
}

impl Throttle {
    pub fn new(min_interval: Duration, working_max_age: Duration) -> Throttle {
        Throttle { min_interval, working_max_age: working_max_age.max(min_interval), entries: HashMap::new() }
    }

    /// Terminals remembered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// May the card for `address`, now at `revision` showing `lines`, read the screen? A
    /// [`Decision::Read`] reserves the read: until [`finish`](Self::finish) (or
    /// [`IN_FLIGHT_TIMEOUT`]) and for `min_interval` after it started, no other read of this
    /// terminal is allowed.
    pub fn decide(&mut self, address: &str, revision: &Revision, lines: u32, now: Instant) -> Decision {
        let Some(e) = self.entries.get_mut(address) else {
            self.make_room(now);
            self.entries.insert(
                address.to_owned(),
                Entry { revision: revision.clone(), lines, started: now, in_flight: true, text: vec![], problem: None, read_at: None },
            );
            return Decision::Read;
        };
        if e.in_flight && now.saturating_duration_since(e.started) >= IN_FLIGHT_TIMEOUT {
            e.in_flight = false;
            e.problem.get_or_insert_with(|| "The screen read timed out.".into());
        }
        let since = now.saturating_duration_since(e.started);
        let age = e.read_at.map_or(since, |r| now.saturating_duration_since(r));
        let refresh_working = revision.working() && since >= self.working_max_age;
        let stale = e.revision != *revision || e.lines != lines || e.problem.is_some() || e.read_at.is_none();
        if (stale || refresh_working) && !e.in_flight && since >= self.min_interval {
            *e = Entry { revision: revision.clone(), lines, started: now, in_flight: true, text: std::mem::take(&mut e.text), problem: None, read_at: e.read_at };
            return Decision::Read;
        }
        let retry_in = if stale || e.in_flight {
            // Held back: try again once the window (or the read in flight) is over.
            Some(self.min_interval.saturating_sub(since).max(Duration::from_millis(250)))
        } else if revision.working() {
            Some(self.working_max_age.saturating_sub(since).max(self.min_interval))
        } else {
            None
        };
        Decision::Cached { lines: e.text.clone(), problem: e.problem.clone(), age, retry_in }
    }

    /// Report the read [`decide`](Self::decide) allowed: the screen text, or why it failed (the
    /// old text is kept and shown with the problem).
    pub fn finish(&mut self, address: &str, result: Result<&str, String>, now: Instant) -> Option<Vec<String>> {
        let e = self.entries.get_mut(address)?;
        e.in_flight = false;
        match result {
            Ok(text) => {
                e.text = tail(text, e.lines);
                e.problem = None;
                e.read_at = Some(now);
            }
            Err(p) => e.problem = Some(p.chars().filter(|&c| printable(c)).take(200).collect()),
        }
        Some(e.text.clone())
    }

    /// Forget terminals that are gone.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.entries.retain(|a, _| keep(a));
    }

    /// Before adding an entry at the cap, forget the one read longest ago.
    fn make_room(&mut self, now: Instant) {
        while self.entries.len() >= MAX_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, e)| (e.in_flight && now.saturating_duration_since(e.started) < IN_FLIGHT_TIMEOUT, e.started))
                .map(|(a, _)| a.clone());
            match oldest {
                Some(a) => self.entries.remove(&a),
                None => break,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rev(state: &str, turn: u64) -> Revision {
        Revision { state: state.into(), turn, status_ms: Some(turn * 1000) }
    }

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn columns_by_width() {
        assert_eq!(columns(320.0), 2);
        assert_eq!(columns(390.0), 2, "phone portrait");
        assert_eq!(columns(599.9), 2);
        assert_eq!(columns(600.0), 3);
        assert_eq!(columns(844.0), 3, "phone landscape");
        assert_eq!(columns(900.0), 4);
        assert_eq!(columns(1366.0), 4, "big iPad");
        assert_eq!(columns(f64::INFINITY), 4);
        assert_eq!(columns(f64::NAN), 2);
        assert_eq!(columns(-5.0), 2);
    }

    #[test]
    fn tail_is_safe_and_bounded() {
        let text = "one\n\u{1b}[31mred\u{1b}[0m\r\nbidi \u{202E}evil\u{200B}\nx\ty   \n\n   \n";
        assert_eq!(tail(text, 8), ["one", "[31mred[0m", "bidi evil", "x y"]);
        assert_eq!(tail(text, 2), ["bidi evil", "x y"]);
        assert_eq!(tail("", 8), Vec::<String>::new());
        assert_eq!(tail("a\n\nb", 0), ["b"], "0 lines means 1");
        let long = "z".repeat(5000);
        assert_eq!(tail(&long, 8)[0].len(), MAX_LINE_CHARS);
        let many: String = (0..10_000).map(|i| format!("{i}\n")).collect();
        assert_eq!(tail(&many, 3), ["9997", "9998", "9999"]);
        assert_eq!(tail(&many, 99).len(), MAX_TAIL_LINES as usize, "capped at 50");
    }

    #[test]
    fn read_lines_has_slack_and_bounds() {
        assert_eq!(read_lines(8), 40);
        assert_eq!(read_lines(0), 1 + READ_SLACK);
        assert_eq!(read_lines(u32::MAX), MAX_TAIL_LINES + READ_SLACK);
    }

    #[test]
    fn at_most_one_read_per_terminal_per_two_seconds() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        let mut reads = 0;
        // A burst of status/turn changes every 100 ms for 10 s, one card asking on each.
        for i in 0..100u64 {
            let now = t0 + secs(i as f64 * 0.1);
            if th.decide("t1", &rev("idle", i), 8, now) == Decision::Read {
                reads += 1;
                th.finish("t1", Ok("screen"), now);
            }
        }
        assert_eq!(reads, 5, "one read per 2 s window over 10 s");
    }

    #[test]
    fn held_back_change_is_picked_up_by_a_trailing_read() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        assert_eq!(th.decide("t1", &rev("working", 1), 8, t0), Decision::Read);
        th.finish("t1", Ok("a\nb"), t0 + secs(0.2));
        // A turn change 0.5 s later is held back, with the old screen and a retry time.
        match th.decide("t1", &rev("done", 2), 8, t0 + secs(0.5)) {
            Decision::Cached { lines, retry_in, problem, age } => {
                assert_eq!(lines, ["a", "b"]);
                assert_eq!(retry_in, Some(secs(1.5)));
                assert_eq!(problem, None);
                assert_eq!(age, secs(0.3));
            }
            d => panic!("{d:?}"),
        }
        assert_eq!(th.decide("t1", &rev("done", 2), 8, t0 + secs(2.0)), Decision::Read, "trailing read");
        th.finish("t1", Ok("c"), t0 + secs(2.1));
        // Unchanged and not working: cached, nothing to retry.
        match th.decide("t1", &rev("done", 2), 8, t0 + secs(60.0)) {
            Decision::Cached { lines, retry_in: None, .. } => assert_eq!(lines, ["c"]),
            d => panic!("{d:?}"),
        }
    }

    #[test]
    fn terminals_are_throttled_independently() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        assert_eq!(th.decide("t1", &rev("idle", 1), 8, t0), Decision::Read);
        assert_eq!(th.decide("lab-box/t9", &rev("idle", 1), 8, t0), Decision::Read);
        assert!(matches!(th.decide("t1", &rev("idle", 2), 8, t0 + secs(0.1)), Decision::Cached { .. }));
    }

    #[test]
    fn a_read_in_flight_blocks_others_until_it_finishes() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        assert_eq!(th.decide("t1", &rev("idle", 1), 8, t0), Decision::Read);
        // Two cards (or a re-render) ask while the first read is still going, even after 2 s.
        assert!(matches!(th.decide("t1", &rev("idle", 1), 8, t0 + secs(0.1)), Decision::Cached { retry_in: Some(_), .. }));
        assert!(matches!(th.decide("t1", &rev("idle", 2), 8, t0 + secs(3.0)), Decision::Cached { retry_in: Some(_), .. }));
        th.finish("t1", Ok("x"), t0 + secs(3.1));
        assert_eq!(th.decide("t1", &rev("idle", 2), 8, t0 + secs(3.2)), Decision::Read, "the change is read once it's free");
    }

    #[test]
    fn a_lost_read_stops_blocking_after_the_timeout() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        assert_eq!(th.decide("t1", &rev("idle", 1), 8, t0), Decision::Read);
        assert!(matches!(th.decide("t1", &rev("idle", 1), 8, t0 + secs(29.0)), Decision::Cached { .. }));
        assert_eq!(th.decide("t1", &rev("idle", 1), 8, t0 + IN_FLIGHT_TIMEOUT), Decision::Read);
    }

    #[test]
    fn a_failed_read_keeps_the_old_screen_and_retries_after_the_window() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        th.decide("t1", &rev("idle", 1), 8, t0);
        th.finish("t1", Ok("ok"), t0);
        assert_eq!(th.decide("t1", &rev("idle", 2), 8, t0 + secs(2.0)), Decision::Read);
        th.finish("t1", Err("closed\u{7}".into()), t0 + secs(2.1));
        match th.decide("t1", &rev("idle", 2), 8, t0 + secs(2.5)) {
            Decision::Cached { lines, problem, retry_in: Some(_), .. } => {
                assert_eq!(lines, ["ok"]);
                assert_eq!(problem.as_deref(), Some("closed"), "control characters stripped");
            }
            d => panic!("{d:?}"),
        }
        assert_eq!(th.decide("t1", &rev("idle", 2), 8, t0 + secs(4.0)), Decision::Read);
    }

    #[test]
    fn working_agents_refresh_without_events() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        th.decide("t1", &rev("working", 1), 8, t0);
        th.finish("t1", Ok("x"), t0);
        match th.decide("t1", &rev("working", 1), 8, t0 + secs(5.0)) {
            Decision::Cached { retry_in, .. } => assert_eq!(retry_in, Some(secs(10.0))),
            d => panic!("{d:?}"),
        }
        assert_eq!(th.decide("t1", &rev("working", 1), 8, t0 + WORKING_MAX_AGE), Decision::Read);
    }

    #[test]
    fn more_lines_is_a_change() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        th.decide("t1", &rev("idle", 1), 4, t0);
        th.finish("t1", Ok("1\n2\n3\n4\n5\n6"), t0);
        assert_eq!(th.decide("t1", &rev("idle", 1), 6, t0 + secs(2.0)), Decision::Read);
        assert_eq!(th.finish("t1", Ok("1\n2\n3\n4\n5\n6"), t0).unwrap().len(), 6);
    }

    #[test]
    fn bounded_and_prunable() {
        let mut th = Throttle::default();
        let t0 = Instant::now();
        for i in 0..MAX_ENTRIES + 10 {
            let a = format!("t{i}");
            th.decide(&a, &rev("idle", 1), 8, t0 + secs(i as f64));
            th.finish(&a, Ok("x"), t0 + secs(i as f64));
        }
        assert_eq!(th.len(), MAX_ENTRIES);
        assert!(!th.entries.contains_key("t0"), "the oldest went first");
        th.retain(|a| a == "t20");
        assert_eq!(th.len(), 1);
        assert_eq!(th.finish("gone", Ok("x"), t0), None);
    }
}
