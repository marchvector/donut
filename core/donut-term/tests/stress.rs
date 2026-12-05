//! Unicode stress, alternate-screen switching and resize during an output flood (issue #21).
//! The recorded versions live in tests/golden (unicode-stress, alt-screen, flood-resize); these
//! pin the properties a native renderer relies on, independent of any one recording.

mod common;

use common::{check_invariants, recordings, Event, SCROLLBACK};
use donut_term::{Snapshot, Terminal};
use unicode_width::UnicodeWidthChar;

fn row_text(s: &Snapshot, row: usize) -> String {
    s.rows[row].iter().map(|r| r.text.as_str()).collect::<String>().trim_end().to_owned()
}

/// Columns a run's text takes, the way a renderer measures it.
fn cells(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// What a renderer needs from every run: its text, measured in cells, fills exactly the columns
/// up to the next run; and no control characters (a tab or ESC drawn as text moves the glyphs
/// after it off their cells).
fn check_runs(s: &Snapshot, ctx: &str) {
    for (i, runs) in s.rows.iter().enumerate() {
        for (j, r) in runs.iter().enumerate() {
            let end = runs.get(j + 1).map_or(s.cols, |n| n.col);
            assert_eq!(cells(&r.text), (end - r.col) as usize, "{ctx}: row {i} run at {} {:?}", r.col, r.text);
            assert!(!r.text.chars().any(|c| c.is_control()), "{ctx}: row {i} has a control char: {:?}", r.text);
        }
    }
}

#[test]
fn wide_and_zero_width_characters_land_on_the_right_cells() {
    let cases: &[(&str, usize)] = &[
        // (line, column where the trailing 'Z' must land)
        ("😀Z", 2),
        ("👍🏽Z", 4),           // skin-tone modifier: its own wide cell
        ("日本語Z", 6),
        ("ｆｕｌｌZ", 8),         // fullwidth Latin
        ("e\u{301}a\u{308}Z", 2), // combining marks ride on their base cell
        ("Z\u{335}\u{321}Z", 1),
        ("❤\u{fe0f}Z", 1),       // VS16 adds no cell
        ("👨\u{200d}👩\u{200d}👧Z", 6), // ZWJ is zero-width; each emoji is a wide cell
        ("abc אבג Z", 8),       // RTL is stored in logical order, left to right
        ("مرحبا Z", 6),
    ];
    for &(line, col) in cases {
        let mut t = Terminal::new(20, 2, 0);
        t.feed(line.as_bytes());
        let s = t.snapshot();
        assert_eq!(t.char_at(0, col as u16), Some('Z'), "{line:?}: {:?}", s.rows[0]);
        assert_eq!(s.cursor_col as usize, col + 1, "{line:?}");
        assert_eq!(row_text(&s, 0), line, "{line:?}: the row's text must round-trip");
        check_runs(&s, line);
    }
}

#[test]
fn a_wide_char_that_does_not_fit_wraps_whole() {
    let mut t = Terminal::new(5, 3, 0);
    t.feed("abcd日e".as_bytes());
    let s = t.snapshot();
    assert_eq!(row_text(&s, 0), "abcd");
    assert_eq!(row_text(&s, 1), "日e");
    check_runs(&s, "margin");
    check_invariants(&t, "margin");
}

#[test]
fn tabs_are_blank_cells() {
    let mut t = Terminal::new(20, 2, 0);
    t.feed(b"a\tb\r\n\tc");
    let s = t.snapshot();
    assert_eq!(row_text(&s, 0), "a       b");
    assert_eq!(row_text(&s, 1), "        c");
    check_runs(&s, "tabs");
}

/// A cell grid has no bidi: embedding/override/isolate controls only reorder glyphs when a
/// renderer hands a run to a text engine (Core Text, Skia), moving them off their cells and
/// letting a remote draw `exe.txt` as `txt.exe`.
#[test]
fn bidi_controls_never_reach_the_renderer() {
    let mut t = Terminal::new(30, 1, 0);
    t.feed("a\u{202e}evil\u{202c} \u{2067}iso\u{2069} b\u{200d}c".as_bytes());
    let s = t.snapshot();
    let text = row_text(&s, 0);
    assert_eq!(text, "aevil iso b\u{200d}c", "ZWJ stays (emoji need it), bidi controls go");
    assert_eq!(t.char_at(0, 11), Some('c'));
    check_runs(&s, "bidi");
}

#[test]
fn alt_screen_round_trip_restores_the_primary_screen_and_history() {
    let mut t = Terminal::new(20, 5, 100);
    for i in 0..12 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    t.feed(b"\x1b[1;33m$ \x1b[0m");
    let before = t.snapshot();
    t.scroll(7);
    let history_before = t.snapshot();
    t.scroll_to_bottom();

    t.feed(b"\x1b[?1049h\x1b[H\x1b[2J\x1b[7mFULL SCREEN\x1b[0m");
    assert!(t.alt_screen());
    for i in 0..50 {
        t.feed(format!("\r\nalt {i}").as_bytes()); // scrolls inside the alt screen
    }
    t.scroll(10);
    assert_eq!(t.snapshot().scroll_offset, 0, "the alt screen has no history to scroll");
    t.feed(b"\x1b[?1049l");

    assert!(!t.alt_screen());
    assert_eq!(t.snapshot(), before, "leaving the alt screen restores screen, styles and cursor");
    t.scroll(7);
    assert_eq!(t.snapshot(), history_before, "alt-screen output must not leak into history");
}

#[test]
fn resize_inside_the_alt_screen_reflows_the_primary_on_exit() {
    let mut t = Terminal::new(20, 4, 100);
    t.feed(b"0123456789abcdefghij-tail\r\n$ ");
    t.feed(b"\x1b[?1049h\x1b[Halt");
    t.resize(10, 6);
    check_invariants(&t, "alt resized");
    t.feed(b"\x1b[?1049l");
    let s = t.snapshot();
    assert_eq!((s.cols, s.rows.len()), (10, 6));
    let all: String = (0..6).map(|r| row_text(&s, r)).collect();
    assert!(all.contains("-tail") && all.contains("$"), "{all:?}");
    check_invariants(&t, "after alt");
}

/// Sizes a phone throws at the emulator while output streams in: rotation, split view, the
/// keyboard, a Stage Manager drag to the extremes.
fn sizes() -> impl Iterator<Item = (u16, u16)> {
    let mut x: u32 = 0x2545_f491;
    std::iter::from_fn(move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        Some(match x % 9 {
            0 => (1, 1), // a view laid out at zero size; wide chars are on screen
            1 => (2, 40),
            _ => (10 + (x >> 8) as u16 % 190, 3 + (x >> 20) as u16 % 60),
        })
    })
}

#[test]
fn resize_during_output_flood() {
    // Less history than the app's 10k keeps reflow (each resize rewraps all of it) quick in a
    // debug build; it is full long before the flood ends either way.
    let mut t = Terminal::new(80, 24, 2_000);
    let mut flood = Vec::new();
    for i in 0..40_000u32 {
        // Wide chars, colours and a cursor dance, so reflow splits every kind of cell.
        match i % 4 {
            0 => flood.extend_from_slice(format!("{i} plain line of text that is long enough to wrap at narrow widths\r\n").as_bytes()),
            1 => flood.extend_from_slice(format!("\x1b[3{}m{i} 日本語の行 😀 colour\x1b[0m\r\n", i % 8).as_bytes()),
            2 => flood.extend_from_slice(format!("{i}\x1b[s\x1b[1;1Htop\x1b[u e\u{301}\r\n").as_bytes()),
            _ => flood.extend_from_slice(format!("{i}\t\ttabs\x1b[K\r\n").as_bytes()),
        }
    }
    let mut sizes = sizes();
    for (n, chunk) in flood.chunks(997).enumerate() {
        t.feed(chunk);
        if n % 7 == 0 {
            // Once, the largest grid we allow (a hostile request or a huge display).
            let (c, r) = if n == 700 { (Terminal::MAX_COLS, Terminal::MAX_ROWS) } else { sizes.next().unwrap() };
            t.resize(c, r);
            let ctx = format!("after resize to {c}x{r} at chunk {n}");
            check_invariants(&t, &ctx);
            let s = t.snapshot();
            assert_eq!((s.cols, s.rows.len()), (c.max(Terminal::MIN_COLS), r as usize), "{ctx}");
            check_runs(&s, &ctx);
        }
    }
    t.resize(80, 24);
    t.feed(b"\x1b[0m\r\nlast\tline\r\nflood-done");
    let s = t.snapshot();
    assert_eq!(row_text(&s, 23), "flood-done");
    assert_eq!(row_text(&s, 22), "last    line");
    check_runs(&s, "end");
}

#[test]
fn recorded_screens_are_drawable() {
    // Every checkpoint of every recording satisfies the renderer contract above.
    for rec in recordings() {
        let mut t = Terminal::new(rec.cols, rec.rows, SCROLLBACK);
        for ev in &rec.events {
            match ev {
                Event::Output(b) => {
                    t.feed(b);
                }
                Event::Resize(c, r) => t.resize(*c, *r),
                Event::Mark(m) => {
                    let ctx = format!("{} @ {m}", rec.name);
                    check_invariants(&t, &ctx);
                    check_runs(&t.snapshot(), &ctx);
                }
            }
        }
    }
}
