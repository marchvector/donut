//! Kanban (#3) over FFI: a board card's "last screen line". `read_screen` returns the raw bottom
//! rows (often blank under a prompt); `screen_tail` reads a few extra rows and keeps the last
//! non-blank ones, cleaned for display (`donut_layout::screen_tail`).

use crate::hub::HcHub;
use crate::DonutError;

#[uniffi::export]
impl HcHub {
    /// The last `lines` non-blank lines of a terminal's screen (1..=50), printable characters
    /// only, each at most 200. For board and wall cards.
    pub async fn screen_tail(&self, address: String, lines: u32) -> Result<String, DonutError> {
        let text = self.read_screen(address, donut_layout::read_rows(lines)).await?;
        Ok(donut_layout::screen_tail(&text, lines))
    }
}

/// Clean a `read_screen` text the way `HcHub.screen_tail` does (for text the app already has).
#[uniffi::export]
pub fn screen_tail_text(text: String, lines: u32) -> String {
    donut_layout::screen_tail(&text, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_hc_screen() {
        // What testsshd's fake hc answers to terminal.read: the prompt row is the last line.
        assert_eq!(screen_tail_text("fake screen of t1\n> ".into(), 1), ">");
        assert_eq!(screen_tail_text("fake screen of t1\n> ".into(), 2), "fake screen of t1\n>");
    }
}
