//! Shared by the golden tests: the `.rec` recording format and the text form of a screen.
#![allow(dead_code)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use donut_term::{Run, Snapshot, Terminal};

/// Scrollback the app gives every terminal (donut-ffi `Terminal::new(cols, rows, 10_000)`).
pub const SCROLLBACK: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Output(Vec<u8>),
    Resize(u16, u16),
    Mark(String),
}

#[derive(Debug, Clone)]
pub struct Recording {
    pub name: String,
    pub cols: u16,
    pub rows: u16,
    pub events: Vec<Event>,
}

impl Recording {
    pub fn output_len(&self) -> usize {
        self.events.iter().map(|e| if let Event::Output(b) = e { b.len() } else { 0 }).sum()
    }
}

pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Every `tests/golden/*.rec`, sorted by name.
pub fn recordings() -> Vec<Recording> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(golden_dir())
        .expect("tests/golden")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rec"))
        .collect();
    paths.sort();
    paths.iter().map(|p| load(p)).collect()
}

pub fn load(path: &Path) -> Recording {
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    parse(&name, &data).unwrap_or_else(|e| panic!("{name}.rec: {e}"))
}

/// `donut-rec 1 <cols> <rows>\n` then `o <len>\n<bytes>` | `r <cols> <rows>\n` | `m <label>\n`.
pub fn parse(name: &str, data: &[u8]) -> Result<Recording, String> {
    let mut pos = 0;
    let line = |pos: &mut usize| -> Result<String, String> {
        let end = data[*pos..].iter().position(|&b| b == b'\n').ok_or(format!("unterminated line at {pos}"))?;
        let s = std::str::from_utf8(&data[*pos..*pos + end]).map_err(|_| format!("non-UTF-8 header at {pos}"))?;
        *pos += end + 1;
        Ok(s.to_owned())
    };
    let head = line(&mut pos)?;
    let h: Vec<&str> = head.split(' ').collect();
    let num = |s: &str| s.parse::<u16>().map_err(|_| format!("bad number {s:?}"));
    if h.len() != 4 || h[0] != "donut-rec" || h[1] != "1" {
        return Err(format!("bad header {head:?}"));
    }
    let (cols, rows) = (num(h[2])?, num(h[3])?);
    let mut events = Vec::new();
    while pos < data.len() {
        let l = line(&mut pos)?;
        let (kind, rest) = l.split_once(' ').ok_or(format!("bad record {l:?}"))?;
        match kind {
            "o" => {
                let n: usize = rest.parse().map_err(|_| format!("bad length {rest:?}"))?;
                let bytes = data.get(pos..pos + n).ok_or("truncated output record")?;
                events.push(Event::Output(bytes.to_vec()));
                pos += n;
            }
            "r" => {
                let (c, r) = rest.split_once(' ').ok_or(format!("bad resize {l:?}"))?;
                events.push(Event::Resize(num(c)?, num(r)?));
            }
            "m" => events.push(Event::Mark(rest.to_owned())),
            _ => return Err(format!("unknown record {l:?}")),
        }
    }
    Ok(Recording { name: name.to_owned(), cols, rows, events })
}

/// The terminal as it stood at checkpoint `label`.
pub fn at_mark(rec: &Recording, label: &str) -> Terminal {
    let mut t = Terminal::new(rec.cols, rec.rows, SCROLLBACK);
    for ev in &rec.events {
        match ev {
            Event::Output(b) => {
                t.feed(b);
            }
            Event::Resize(c, r) => t.resize(*c, *r),
            Event::Mark(m) if m == label => return t,
            Event::Mark(_) => {}
        }
    }
    panic!("{} has no mark {label:?}", rec.name)
}

pub fn recording(name: &str) -> Recording {
    load(&golden_dir().join(format!("{name}.rec")))
}

/// How replay hands output to `Terminal::feed`; the screen must not depend on it.
#[derive(Clone, Copy, Debug)]
pub enum Feed {
    /// One feed per recorded read(), as the app gets them off the wire.
    AsRecorded,
    /// Output between two resizes/marks joined, then cut every `n` bytes (1 = byte by byte),
    /// so escape sequences and UTF-8 split at every possible point.
    Chunks(usize),
}

/// Replay a recording and render the screen at every mark and at the end, in the golden format.
pub fn replay(rec: &Recording, feed: Feed) -> String {
    let mut term = Terminal::new(rec.cols, rec.rows, SCROLLBACK);
    let mut doc = format!("# {} : donut-term golden, regenerate with scripts/golden-update.sh\n", rec.name);
    let mut acc = Acc::default();
    let mut pending: Vec<u8> = Vec::new();
    let flush = |term: &mut Terminal, acc: &mut Acc, pending: &mut Vec<u8>| {
        if let Feed::Chunks(n) = feed {
            for c in pending.chunks(n.max(1)) {
                acc.add(term.feed(c));
            }
        }
        pending.clear();
    };
    for ev in &rec.events {
        match ev {
            Event::Output(bytes) => {
                acc.fed += bytes.len();
                match feed {
                    Feed::AsRecorded => acc.add(term.feed(bytes)),
                    Feed::Chunks(_) => pending.extend_from_slice(bytes),
                }
            }
            Event::Resize(c, r) => {
                flush(&mut term, &mut acc, &mut pending);
                term.resize(*c, *r);
            }
            Event::Mark(label) => {
                flush(&mut term, &mut acc, &mut pending);
                render(&mut doc, label, &mut term, &mut acc);
            }
        }
    }
    flush(&mut term, &mut acc, &mut pending);
    render(&mut doc, "end", &mut term, &mut acc);
    doc
}

#[derive(Default)]
struct Acc {
    fed: usize,
    title: Option<String>,
    bells: u32,
    reply: Vec<u8>,
}

impl Acc {
    fn add(&mut self, r: donut_term::FeedResult) {
        if r.title.is_some() {
            self.title = r.title;
        }
        self.bells += r.bell as u32;
        self.reply.extend(r.reply);
    }
}

fn render(doc: &mut String, label: &str, term: &mut Terminal, acc: &mut Acc) {
    let s = term.snapshot();
    let mode = term.input_mode();
    let _ = writeln!(doc, "\n## {label} @{}", acc.fed);
    let _ = writeln!(
        doc,
        "size {}x{} cursor {},{} {} alt={} app_cursor={} bracketed_paste={}",
        s.cols,
        s.rows.len(),
        s.cursor_row,
        s.cursor_col,
        if s.cursor_visible { "shown" } else { "hidden" },
        term.alt_screen() as u8,
        mode.app_cursor as u8,
        mode.bracketed_paste as u8,
    );
    if let Some(t) = &acc.title {
        let _ = writeln!(doc, "title {}", escape(t.as_bytes()));
    }
    if acc.bells > 0 {
        let _ = writeln!(doc, "bells {}", acc.bells);
        acc.bells = 0;
    }
    if !acc.reply.is_empty() {
        let _ = writeln!(doc, "reply {}", escape(&acc.reply));
        acc.reply.clear();
    }
    screen(doc, &s);
    history(doc, term);
}

/// History lines shown when this many or fewer; past it, the oldest and newest few.
const HISTORY_ALL: usize = 11;
const HISTORY_OLDEST: usize = 3;
const HISTORY_NEWEST: usize = 8;

/// The scrollback behind the screen: how many lines, then the oldest and newest of them
/// (`-N|text`, -1 being the line just above the screen), so a reflow that garbles or drops
/// history, or alt-screen output leaking into it, changes the golden. The view is scrolled back
/// to the bottom afterwards.
pub fn history(doc: &mut String, term: &mut Terminal) {
    term.scroll(i32::MAX);
    let top = term.snapshot();
    let n = top.scroll_offset as usize;
    let _ = writeln!(doc, "history {n}");
    let line = |doc: &mut String, back: usize, runs: &[Run], cols: u16| {
        let _ = writeln!(doc, "{:>6}|{}", format!("-{back}"), escape(row_text(runs, cols).trim_end_matches(' ').as_bytes()));
    };
    if n > HISTORY_ALL {
        for (i, runs) in top.rows.iter().take(HISTORY_OLDEST).enumerate() {
            line(doc, n - i, runs, top.cols);
        }
        let _ = writeln!(doc, "     …");
    }
    let k = n.min(if n > HISTORY_ALL { HISTORY_NEWEST } else { HISTORY_ALL });
    term.scroll_to_bottom();
    term.scroll(k as i32);
    let s = term.snapshot();
    assert_eq!(s.scroll_offset as usize, k, "scrolled {k} lines into history");
    for (i, runs) in s.rows.iter().take(k).enumerate() {
        line(doc, k - i, runs, s.cols);
    }
    term.scroll_to_bottom();
}

/// Cells a run's text takes.
pub fn cells(text: &str) -> usize {
    use unicode_width::UnicodeWidthChar;
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// A row's text with every run placed at its own column: a run that starts past where the one
/// before it ended shows `⟦gap N⟧`, one that starts before shows `⟦overlap N⟧`, and a row whose
/// runs don't fill exactly `cols` cells ends with `⟦short N⟧` / `⟦long N⟧`. A correct snapshot
/// renders as plain text, so a dropped or misplaced cell can't hide in the concatenation.
pub fn row_text(runs: &[Run], cols: u16) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    for r in runs {
        let col = r.col as usize;
        if col > at {
            let _ = write!(out, "⟦gap {}⟧", col - at);
        } else if col < at {
            let _ = write!(out, "⟦overlap {}⟧", at - col);
        }
        out.push_str(&r.text);
        at = col + cells(&r.text);
    }
    let cols = cols as usize;
    if at < cols {
        let _ = write!(out, "⟦short {}⟧", cols - at);
    } else if at > cols {
        let _ = write!(out, "⟦long {}⟧", at - cols);
    }
    out
}

/// One line per row (`NN|text`, column-faithful as [`row_text`], trailing blanks trimmed) and, under it, one line per run whose
/// style is not the default: `   ^ <from>-<to> fg=rrggbb bg=rrggbb bold italic …` (columns, end exclusive).
pub fn screen(doc: &mut String, s: &Snapshot) {
    let default = default_style();
    for (i, runs) in s.rows.iter().enumerate() {
        let _ = writeln!(doc, "{i:2}|{}", escape(row_text(runs, s.cols).trim_end_matches(' ').as_bytes()));
        for (j, r) in runs.iter().enumerate() {
            let end = runs.get(j + 1).map_or(s.cols, |n| n.col);
            let mut attrs = String::new();
            if r.fg != default.fg {
                let _ = write!(attrs, " fg={:02x}{:02x}{:02x}", r.fg.r, r.fg.g, r.fg.b);
            }
            if r.bg != default.bg {
                let _ = write!(attrs, " bg={:02x}{:02x}{:02x}", r.bg.r, r.bg.g, r.bg.b);
            }
            for (on, name) in [(r.bold, "bold"), (r.italic, "italic"), (r.underline, "underline"), (r.strike, "strike"), (r.dim, "dim")] {
                if on {
                    attrs.push(' ');
                    attrs.push_str(name);
                }
            }
            if !attrs.is_empty() {
                let _ = writeln!(doc, "   ^ {}-{end}{attrs}", r.col);
            }
        }
    }
}

/// The style of a blank cell on a fresh terminal.
pub fn default_style() -> Run {
    Terminal::new(1, 1, 0).snapshot().rows[0][0].clone()
}

/// Printable as-is except controls (and `\`), which become `\xNN` / `\u{NNNN}`.
pub fn escape(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x80 && c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}') => {
                let _ = write!(out, "\\u{{{:04x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Every snapshot invariant a renderer relies on: one row per screen line, runs in column order
/// covering exactly `cols` columns, cursor inside the grid.
pub fn check_invariants(t: &Terminal, ctx: &str) {
    let s = t.snapshot();
    assert!(!s.rows.is_empty(), "{ctx}: no rows");
    for (i, runs) in s.rows.iter().enumerate() {
        assert!(!runs.is_empty(), "{ctx}: row {i} has no runs");
        assert_eq!(runs[0].col, 0, "{ctx}: row {i} starts at {}", runs[0].col);
        for w in runs.windows(2) {
            assert!(w[0].col < w[1].col, "{ctx}: row {i} runs out of order {} >= {}", w[0].col, w[1].col);
        }
        assert!(runs.last().unwrap().col < s.cols, "{ctx}: row {i} run past the edge");
        for r in runs {
            assert!(!r.text.is_empty(), "{ctx}: row {i} empty run at {}", r.col);
        }
    }
    assert!(s.cursor_row < s.rows.len() as u16, "{ctx}: cursor row {} of {}", s.cursor_row, s.rows.len());
    assert!(s.cursor_col < s.cols, "{ctx}: cursor col {} of {}", s.cursor_col, s.cols);
}
