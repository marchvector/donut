//! Terminal state (VT parser + grid) with a snapshot API for native renderers.
//!
//! The core owns the emulator so iOS and Android behave identically; the native side only draws
//! [`Snapshot`] rows (style runs, already resolved to RGB) and feeds keys through [`encode_key`].

mod keys;
mod palette;

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

pub use keys::{encode_key, Key, Modifiers};
pub use palette::Rgb;

#[derive(Clone, Copy, Debug)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Side effects the emulator asks for; drained by the host after each `feed`.
#[derive(Default)]
struct Outbox {
    /// Bytes the terminal must send back to the remote (DA/DSR replies etc.).
    reply: Vec<u8>,
    title: Option<String>,
    bell: bool,
}

#[derive(Clone)]
struct Listener(Arc<Mutex<Outbox>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut out = self.0.lock().unwrap();
        match event {
            Event::PtyWrite(s) => out.reply.extend_from_slice(s.as_bytes()),
            // Remote-controlled: keep it short and printable.
            Event::Title(t) => out.title = Some(t.chars().filter(|c| printable(*c)).take(120).collect()),
            Event::ResetTitle => out.title = Some(String::new()),
            Event::Bell => out.bell = true,
            _ => {}
        }
    }
}

/// A run of cells sharing one style. `col` is the first column; wide chars take two columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: u16,
    pub text: String,
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub cols: u16,
    pub rows: Vec<Vec<Run>>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    /// Lines scrolled back from the live bottom (0 = live).
    pub scroll_offset: u32,
}

/// Mode flags the input layer needs (key encoding, paste wrapping).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InputMode {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
}

/// What a `feed` produced for the host.
#[derive(Debug, Default, PartialEq)]
pub struct FeedResult {
    pub reply: Vec<u8>,
    pub title: Option<String>,
    pub bell: bool,
}

pub struct Terminal {
    term: Term<Listener>,
    parser: Processor<StdSyncHandler>,
    outbox: Arc<Mutex<Outbox>>,
    /// The start of a UTF-8 character cut off at the end of the last `feed` (at most 3 bytes).
    utf8_tail: Vec<u8>,
}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let outbox = Arc::new(Mutex::new(Outbox::default()));
        let config = Config { scrolling_history: scrollback.min(100_000), ..Config::default() };
        let size = Size { cols: cols.clamp(Self::MIN_COLS, Self::MAX_COLS) as usize, rows: rows.clamp(1, Self::MAX_ROWS) as usize };
        Terminal {
            term: Term::new(config, &size, Listener(outbox.clone())),
            parser: Processor::new(),
            outbox,
            utf8_tail: Vec::new(),
        }
    }

    /// Feed bytes from the remote; returns replies to write back plus title/bell changes.
    ///
    /// A character split across two feeds (a TCP segment or mosh frame boundary) is held back
    /// until it is complete: vte 0.15 drops the byte after a split character when the next feed
    /// also ends mid-character (`"· ∑"` fed as `[.. C2] [B7 20 E2] [88 91 ..]` loses the space).
    pub fn feed(&mut self, bytes: &[u8]) -> FeedResult {
        let mut rest = bytes;
        if !self.utf8_tail.is_empty() {
            let need = utf8_len(self.utf8_tail[0]) - self.utf8_tail.len();
            let take = rest.iter().take(need).take_while(|&&b| is_continuation(b)).count();
            self.utf8_tail.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            // Complete, or cut short by a byte that isn't a continuation (vte prints U+FFFD).
            if take == need || !rest.is_empty() {
                let tail = std::mem::take(&mut self.utf8_tail);
                self.parser.advance(&mut self.term, &tail);
            }
        }
        let keep = incomplete_utf8_suffix(rest);
        self.parser.advance(&mut self.term, &rest[..rest.len() - keep]);
        self.utf8_tail.extend_from_slice(&rest[rest.len() - keep..]);
        let mut out = self.outbox.lock().unwrap();
        FeedResult {
            reply: std::mem::take(&mut out.reply),
            title: out.title.take(),
            bell: std::mem::take(&mut out.bell),
        }
    }

    /// Largest grid we will build, whatever a remote asks for (a 65535x65535 request would try
    /// to allocate ~100 GB).
    pub const MAX_COLS: u16 = 1000;
    /// Narrowest grid: a wide char needs two columns. At one, alacritty_terminal 0.26 panics on
    /// printing one (index out of bounds) and loops allocating without bound when a grid
    /// holding one is resized to one column (a view laid out at zero width asks for that).
    pub const MIN_COLS: u16 = 2;
    pub const MAX_ROWS: u16 = 500;

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.clamp(Self::MIN_COLS, Self::MAX_COLS) as usize;
        let rows = rows.clamp(1, Self::MAX_ROWS) as usize;
        self.term.resize(Size { cols, rows });
    }

    /// Scroll the viewport into history; positive = up (older), negative = down.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn input_mode(&self) -> InputMode {
        let m = self.term.mode();
        InputMode {
            app_cursor: m.contains(TermMode::APP_CURSOR),
            bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
        }
    }

    /// Wrap pasted (or dictated) text for the current mode. Control characters other than tab
    /// and newline are removed (no ESC to break out of bracketed mode, no ^C/^D/^U smuggled in a
    /// paste); CR and CRLF become newlines.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        let clean = sanitize_paste(text);
        if self.input_mode().bracketed_paste {
            format!("\x1b[200~{clean}\x1b[201~").into_bytes()
        } else {
            clean.replace('\n', "\r").into_bytes()
        }
    }

    /// Like `encode_paste`, but never runs anything: without bracketed paste the newlines that
    /// would each press Enter become spaces. For "insert without sending".
    pub fn encode_insert(&self, text: &str) -> Vec<u8> {
        if self.input_mode().bracketed_paste {
            return self.encode_paste(text);
        }
        sanitize_paste(text).replace('\n', " ").into_bytes()
    }

    /// Character at a live-screen cell (ignores scrollback offset); None when out of range.
    pub fn char_at(&self, row: u16, col: u16) -> Option<char> {
        let grid = self.term.grid();
        if row as usize >= grid.screen_lines() || col as usize >= grid.columns() {
            return None;
        }
        Some(grid[Line(row as i32)][Column(col as usize)].c)
    }

    /// Live cursor position (row, col) regardless of scrollback.
    pub fn cursor(&self) -> (u16, u16) {
        let p = self.term.grid().cursor.point;
        (p.line.0.max(0) as u16, p.column.0 as u16)
    }

    pub fn cols(&self) -> u16 {
        self.term.grid().columns() as u16
    }

    pub fn alt_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Visible screen as plain text lines (tests, accessibility, copy-all).
    pub fn text(&self) -> Vec<String> {
        self.snapshot()
            .rows
            .iter()
            .map(|runs| {
                let mut line = String::new();
                for r in runs {
                    line.push_str(&r.text);
                }
                line.trim_end().to_string()
            })
            .collect()
    }

    pub fn snapshot(&self) -> Snapshot {
        let grid = self.term.grid();
        let colors = self.term.colors();
        let cols = grid.columns();
        let offset = grid.display_offset() as i32;
        let mut rows = Vec::with_capacity(grid.screen_lines());
        for screen_row in 0..grid.screen_lines() as i32 {
            let line = Line(screen_row - offset);
            let mut runs: Vec<Run> = Vec::new();
            for col in 0..cols {
                let cell = &grid[line][Column(col)];
                // The right half of a wide char is drawn by the char itself. The cell left empty
                // when a wide char wrapped early is a blank, so every column belongs to a run.
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = palette::resolve(cell.fg, colors, true);
                let mut bg = palette::resolve(cell.bg, colors, false);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                // A tab leaves '\t' in its first cell; drawn as text it would jump to a tab stop.
                let blank = cell.flags.intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER);
                let ch = if blank || cell.c.is_control() || bidi_control(cell.c) { ' ' } else { cell.c };
                let style = Run {
                    col: col as u16,
                    text: String::new(),
                    fg,
                    bg,
                    bold: cell.flags.contains(Flags::BOLD),
                    italic: cell.flags.contains(Flags::ITALIC),
                    underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                    strike: cell.flags.contains(Flags::STRIKEOUT),
                    dim: cell.flags.contains(Flags::DIM),
                };
                match runs.last_mut() {
                    Some(last) if same_style(last, &style) => last.text.push(ch),
                    _ => {
                        let mut s = style;
                        s.text.push(ch);
                        runs.push(s);
                    }
                }
                if let Some(zw) = cell.zerowidth() {
                    runs.last_mut().unwrap().text.extend(zw.iter().filter(|c| !bidi_control(**c)));
                }
            }
            rows.push(runs);
        }
        let cursor = self.term.renderable_content().cursor;
        let Point { line, column } = cursor.point;
        let visible_row = line.0 + offset;
        Snapshot {
            cols: cols as u16,
            rows,
            cursor_row: visible_row.max(0) as u16,
            cursor_col: column.0 as u16,
            cursor_visible: self.term.mode().contains(TermMode::SHOW_CURSOR)
                && offset == 0
                && visible_row >= 0,
            scroll_offset: offset as u32,
        }
    }
}

/// Visible text for titles: no C0/C1 controls, no bidi overrides or zero-width tricks.
fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Bidi embedding/override/isolate/mark controls. A cell grid has no bidi; handed to a text
/// engine (Core Text, Skia) inside a run they would reorder glyphs off their cells, letting a
/// remote draw `exe.txt` as `txt.exe`.
fn bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn is_continuation(b: u8) -> bool {
    (0x80..0xC0).contains(&b)
}

/// Length of the UTF-8 sequence a lead byte starts (1 for ASCII and invalid leads).
fn utf8_len(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 1,
    }
}

/// Bytes at the end of `b` that start a UTF-8 character but don't finish it.
fn incomplete_utf8_suffix(b: &[u8]) -> usize {
    for k in 1..=b.len().min(3) {
        let byte = b[b.len() - k];
        if is_continuation(byte) {
            continue;
        }
        return if utf8_len(byte) > k { k } else { 0 };
    }
    0
}

fn sanitize_paste(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    unified.chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect()
}

fn same_style(a: &Run, b: &Run) -> bool {
    a.fg == b.fg
        && a.bg == b.bg
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strike == b.strike
        && a.dim == b.dim
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_and_wraps() {
        let mut t = Terminal::new(5, 3, 100);
        t.feed(b"hello world");
        assert_eq!(t.text(), vec!["hello", " worl", "d"]);
    }

    #[test]
    fn colors_split_runs() {
        let mut t = Terminal::new(10, 1, 0);
        t.feed(b"a\x1b[31mb\x1b[0mc");
        let row = &t.snapshot().rows[0];
        assert_eq!(row[0].text, "a");
        assert_eq!(row[1].text, "b");
        assert_eq!(row[1].fg, palette::ANSI[1]);
        assert!(row[2].text.starts_with('c'));
    }

    #[test]
    fn device_attributes_reply() {
        let mut t = Terminal::new(10, 2, 0);
        let r = t.feed(b"\x1b[c");
        assert!(r.reply.starts_with(b"\x1b[?"), "{:?}", r.reply);
    }

    #[test]
    fn title_and_bell() {
        let mut t = Terminal::new(10, 2, 0);
        let r = t.feed(b"\x1b]0;claude\x07\x07");
        assert_eq!(r.title.as_deref(), Some("claude"));
        assert!(r.bell);
    }

    #[test]
    fn scrollback_and_cursor() {
        let mut t = Terminal::new(4, 2, 100);
        t.feed(b"1\r\n2\r\n3");
        assert_eq!(t.text(), vec!["2", "3"]);
        t.scroll(1);
        let s = t.snapshot();
        assert_eq!(s.scroll_offset, 1);
        assert!(!s.cursor_visible);
        assert_eq!(t.text(), vec!["1", "2"]);
        t.scroll_to_bottom();
        let s = t.snapshot();
        assert_eq!((s.cursor_row, s.cursor_col), (1, 1));
    }

    #[test]
    fn wide_chars_take_two_cols() {
        let mut t = Terminal::new(6, 1, 0);
        t.feed("日x".as_bytes());
        let row = &t.snapshot().rows[0];
        assert_eq!(row[0].text, "日x   ");
    }

    #[test]
    fn modes_follow_decset() {
        let mut t = Terminal::new(10, 2, 0);
        assert_eq!(t.input_mode(), InputMode::default());
        t.feed(b"\x1b[?1h\x1b[?2004h");
        assert_eq!(t.input_mode(), InputMode { app_cursor: true, bracketed_paste: true });
        assert_eq!(t.encode_paste("hi\x1b[201~x"), b"\x1b[200~hi[201~x\x1b[201~".to_vec());
    }

    #[test]
    fn paste_strips_controls_and_insert_never_runs_lines() {
        let t = Terminal::new(10, 2, 0); // no bracketed paste
        assert_eq!(t.encode_paste("a\x03b\x04\u{9b}c\td\r\ne"), b"abc\td\re".to_vec());
        assert_eq!(t.encode_insert("rm -rf build\nmake"), b"rm -rf build make".to_vec());
        let mut b = Terminal::new(10, 2, 0);
        b.feed(b"\x1b[?2004h");
        assert_eq!(b.encode_insert("a\nb"), b"\x1b[200~a\nb\x1b[201~".to_vec());
        let mut title = Terminal::new(10, 2, 0);
        let r = title.feed("\x1b]0;evil\u{202E}gpj.exe\u{200B}x\x07".as_bytes());
        assert_eq!(r.title.as_deref(), Some("evilgpj.exex"));
    }

    #[test]
    fn utf8_split_across_feeds() {
        let text = "x · ∑ y 日本 😀!";
        for n in 1..=5 {
            let mut t = Terminal::new(20, 1, 0);
            for chunk in text.as_bytes().chunks(n) {
                t.feed(chunk);
            }
            assert_eq!(t.text()[0], text, "{n}-byte chunks");
        }
        // A cut-off character followed by something else is one U+FFFD, the rest survives.
        let mut t = Terminal::new(20, 1, 0);
        t.feed(b"a\xE2\x88");
        t.feed(b"b\xF0");
        t.feed(b"\x1b[1mc");
        assert_eq!(t.text()[0], "a\u{FFFD}b\u{FFFD}c");
    }

    #[test]
    fn one_column_is_two() {
        let mut t = Terminal::new(1, 3, 10);
        t.feed("日".as_bytes()); // panicked inside alacritty at 1 column
        assert_eq!((t.cols(), t.text()[0].as_str()), (2, "日"));
        let mut t = Terminal::new(10, 3, 10);
        t.feed("a日b".as_bytes());
        t.resize(1, 3); // looped allocating gigabytes at 1 column
        assert_eq!(t.cols(), 2);
        assert_eq!(t.text()[0], "b", "reflow keeps the cursor line; a and 日 went to history");
    }

    #[test]
    fn hostile_resize_is_clamped() {
        let mut t = Terminal::new(10, 2, 10);
        t.resize(u16::MAX, u16::MAX);
        let s = t.snapshot();
        assert_eq!((s.cols, s.rows.len()), (Terminal::MAX_COLS, Terminal::MAX_ROWS as usize));
    }

    #[test]
    fn resize_reflows() {
        let mut t = Terminal::new(10, 2, 10);
        t.feed(b"abcdefghij");
        t.resize(5, 3);
        assert_eq!(t.snapshot().cols, 5);
        // Reflow keeps the cursor line in view; the wrapped head goes to history.
        assert_eq!(t.text()[0], "fghij");
        t.scroll(1);
        assert_eq!(t.text()[0], "abcde");
    }
}
