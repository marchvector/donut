//! Kanban: the `lane` grouping (Blocked → Working → Idle / Done → Error) and the one-line screen
//! summary a board card shows.

use donut_hc::HcTerminal;

use crate::eval::status_word;
use crate::spec::printable;

/// Longest screen line a card carries, in characters.
pub const MAX_LINE: usize = 200;

/// A board column. Order is the column order; `Other` only appears when a status app reports a
/// word donut doesn't know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lane {
    Blocked,
    Working,
    /// idle, done, and terminals that finished.
    Rest,
    /// error, and terminals hc lost.
    Error,
    Other,
}

impl Lane {
    /// The four columns a board always shows, in order.
    pub const COLUMNS: [Lane; 4] = [Lane::Blocked, Lane::Working, Lane::Rest, Lane::Error];

    /// Group key (`lane:blocked` …).
    pub fn key(self) -> &'static str {
        match self {
            Lane::Blocked => "lane:blocked",
            Lane::Working => "lane:working",
            Lane::Rest => "lane:rest",
            Lane::Error => "lane:error",
            Lane::Other => "lane:other",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Lane::Blocked => "Blocked",
            Lane::Working => "Working",
            Lane::Rest => "Idle / Done",
            Lane::Error => "Error",
            Lane::Other => "Other",
        }
    }

    /// Lane for a group key, if it is one.
    pub fn from_key(key: &str) -> Option<Lane> {
        [Lane::Blocked, Lane::Working, Lane::Rest, Lane::Error, Lane::Other].into_iter().find(|l| l.key() == key)
    }
}

/// The lane a terminal belongs in.
pub fn lane_of(t: &HcTerminal) -> Lane {
    if t.is_blocked() {
        return Lane::Blocked;
    }
    match status_word(t).as_str() {
        "blocked" => Lane::Blocked,
        "working" => Lane::Working,
        "idle" | "done" | "finished" => Lane::Rest,
        "error" | "lost" => Lane::Error,
        _ => Lane::Other,
    }
}

/// The last `lines` lines of a `terminal.read` text, for a card: trailing blank lines dropped (a
/// prompt often leaves the bottom rows empty), each line stripped of control/bidi characters,
/// trailing spaces trimmed and cut to [`MAX_LINE`] characters. `lines` is clamped to 1..=50.
pub fn screen_tail(text: &str, lines: u32) -> String {
    let n = lines.clamp(1, crate::spec::MAX_TAIL_LINES) as usize;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| l.chars().filter(|&c| printable(c)).take(MAX_LINE).collect::<String>().trim_end().to_owned())
        .collect();
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let start = out.len().saturating_sub(n);
    out[start..].join("\n")
}

/// Rows to ask `terminal.read` for so `lines` non-blank rows survive [`screen_tail`].
pub fn read_rows(lines: u32) -> u32 {
    (lines.clamp(1, crate::spec::MAX_TAIL_LINES) + 24).min(200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn term(state: &str, status: Option<&str>) -> HcTerminal {
        let mut v = json!({"address": "t1", "state": state, "turn": 1});
        if let Some(s) = status {
            v["status"] = json!({"app": "claude-code", "state": s});
        }
        HcTerminal::from_value(&v).unwrap()
    }

    #[test]
    fn lanes() {
        assert_eq!(lane_of(&term("live", Some("blocked"))), Lane::Blocked);
        assert_eq!(lane_of(&term("live", Some("working"))), Lane::Working);
        assert_eq!(lane_of(&term("live", Some("done"))), Lane::Rest);
        assert_eq!(lane_of(&term("live", None)), Lane::Rest, "no status is idle");
        assert_eq!(lane_of(&term("finished", None)), Lane::Rest);
        assert_eq!(lane_of(&term("live", Some("error"))), Lane::Error);
        assert_eq!(lane_of(&term("lost", Some("working"))), Lane::Error, "a lost terminal isn't working");
        assert_eq!(lane_of(&term("live", Some("compacting"))), Lane::Other);
        for l in Lane::COLUMNS {
            assert_eq!(Lane::from_key(l.key()), Some(l));
        }
        assert_eq!(Lane::from_key("status:blocked"), None);
    }

    #[test]
    fn tails() {
        assert_eq!(screen_tail("a\nb\n> ready   \n\n   \n", 1), "> ready");
        assert_eq!(screen_tail("a\nb\nc\n", 2), "b\nc");
        assert_eq!(screen_tail("only", 5), "only");
        assert_eq!(screen_tail("", 3), "");
        assert_eq!(screen_tail("\n\n\n", 3), "");
        assert_eq!(screen_tail("x\u{1b}[31mred\u{202E}evil\u{7}", 1), "x[31mredevil", "no escapes, bidi or bells");
        assert_eq!(screen_tail(&"w".repeat(1000), 1).chars().count(), MAX_LINE);
        assert_eq!(screen_tail("a\nb", 0), "b", "at least one line");
        let many: String = (0..100).map(|i| format!("{i}\n")).collect();
        assert_eq!(screen_tail(&many, 999).lines().count(), 50);
        assert_eq!((read_rows(1), read_rows(50), read_rows(0)), (25, 74, 25));
    }
}
