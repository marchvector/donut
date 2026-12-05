//! Local echo prediction for mosh, written from mosh's published design (not its code): typed
//! printable characters are drawn at the cursor before the server echoes them.
//!
//! Predictions are grouped into an *epoch*. A new epoch is tentative: nothing is shown until
//! one of its predictions is confirmed by the real screen. That stops predictions leaking into
//! password prompts or full-screen apps that don't echo. Anything we can't model cheaply
//! (control keys, Enter, wrapping, the alternate screen) ends the epoch.

use std::time::{Duration, Instant};

use donut_term::Terminal;

/// A prediction the server never confirms within this time is treated as wrong.
const GIVE_UP: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub struct Pred {
    pub row: u16,
    pub col: u16,
    pub ch: char,
    state: u64,
    at: Instant,
}

#[derive(Default)]
pub struct Predictor {
    preds: Vec<Pred>,
    /// The current epoch has had a prediction confirmed, so its predictions are displayed.
    confirmed: bool,
    echo_ack: u64,
}

impl Predictor {
    /// Record typed bytes sent as client state `state`.
    pub fn typed(&mut self, bytes: &[u8], state: u64, term: &Terminal) {
        let Ok(text) = std::str::from_utf8(bytes) else { return self.reset() };
        if term.alt_screen() {
            return self.reset();
        }
        let (row, mut col) = match self.preds.last() {
            Some(p) => (p.row, p.col + 1),
            None => term.cursor(),
        };
        for ch in text.chars() {
            if ch.is_control() || col + 1 >= term.cols() {
                return self.reset();
            }
            self.preds.push(Pred { row, col, ch, state, at: Instant::now() });
            col += 1;
        }
    }

    pub fn echo_ack(&mut self, n: u64) {
        self.echo_ack = self.echo_ack.max(n);
    }

    /// Check predictions the server has processed against the real screen.
    pub fn validate(&mut self, term: &Terminal) {
        let now = Instant::now();
        while let Some(p) = self.preds.first() {
            if p.state <= self.echo_ack {
                if term.char_at(p.row, p.col) == Some(p.ch) {
                    self.confirmed = true;
                    self.preds.remove(0);
                } else {
                    return self.reset();
                }
            } else if now.duration_since(p.at) > GIVE_UP {
                return self.reset();
            } else {
                break;
            }
        }
    }

    fn reset(&mut self) {
        self.preds.clear();
        self.confirmed = false;
    }

    /// (predictions still waiting for the server, whether the epoch is confirmed), for tests.
    #[cfg(test)]
    pub fn state(&self) -> (usize, bool) {
        (self.preds.len(), self.confirmed)
    }

    /// Cells to draw over the real screen, and where the cursor should appear.
    pub fn overlay(&self) -> Option<(&[Pred], (u16, u16))> {
        let last = self.preds.last()?;
        self.confirmed.then_some((&self.preds[..], (last.row, last.col + 1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term_with(prompt: &str) -> Terminal {
        let mut t = Terminal::new(20, 3, 0);
        t.feed(prompt.as_bytes());
        t
    }

    #[test]
    fn tentative_until_first_confirmation() {
        let mut t = term_with("$ ");
        let mut p = Predictor::default();
        p.typed(b"l", 1, &t);
        assert!(p.overlay().is_none(), "first epoch is not shown before confirmation");
        t.feed(b"l");
        p.echo_ack(1);
        p.validate(&t);
        p.typed(b"s", 2, &t);
        let (cells, cursor) = p.overlay().unwrap();
        assert_eq!((cells[0].col, cells[0].ch), (3, 's'));
        assert_eq!(cursor, (0, 4));
    }

    #[test]
    fn mismatch_resets_epoch() {
        let mut t = term_with("Password: ");
        let mut p = Predictor::default();
        p.typed(b"x", 1, &t);
        p.echo_ack(1);
        p.validate(&t); // no echo: the cell is still blank
        assert!(p.overlay().is_none());
        t.feed(b"\r\n$ ");
        p.typed(b"a", 2, &t);
        assert!(p.overlay().is_none(), "a new epoch starts tentative again");
    }

    #[test]
    fn control_keys_end_the_epoch() {
        let mut t = term_with("$ ");
        let mut p = Predictor::default();
        p.typed(b"a", 1, &t);
        t.feed(b"a");
        p.echo_ack(1);
        p.validate(&t);
        p.typed(b"b", 2, &t);
        assert!(p.overlay().is_some());
        p.typed(b"\r", 3, &t);
        assert!(p.overlay().is_none());
    }
}
