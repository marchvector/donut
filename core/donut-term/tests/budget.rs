//! Throughput and memory budget (issue #21): `cat` of a 100 MB log through the emulator.
//!
//! Its own test binary, because it swaps in a counting allocator to measure peak heap.
//! Budgets (override for a slow CI box): DONUT_TERM_MIN_MBPS (default below) and
//! DONUT_TERM_MAX_PEAK_MB. The workspace builds alacritty_terminal and vte optimised even in
//! dev/test profiles (root Cargo.toml), so the numbers mean something under `cargo test`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use donut_term::Terminal;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            if new > l.size() {
                let now = LIVE.fetch_add(new - l.size(), Relaxed) + new - l.size();
                PEAK.fetch_max(now, Relaxed);
            } else {
                LIVE.fetch_sub(l.size() - new, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// LIVE and PEAK count every thread's allocations, so the tests here take turns: each measures
/// only while it holds this lock (the test harness runs them in parallel threads otherwise).
static MEASURING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn measuring() -> std::sync::MutexGuard<'static, ()> {
    MEASURING.lock().unwrap_or_else(|e| e.into_inner())
}

const MB: usize = 1 << 20;
/// What the app gives every terminal (donut-ffi).
const SCROLLBACK: usize = 10_000;
/// Floors, not targets: a test build does ~170 MB/s on an M-series Mac. A regression
/// that makes `feed` quadratic or per-byte-allocating lands far below.
const MIN_MBPS: f64 = 30.0;
/// 10k lines x 80 cols of cells plus the screen is ~21 MB (measured alone, see MEASURING);
/// leave room, but not for a leak or a second copy of history.
const MAX_PEAK_MB: usize = 32;

fn env_or<T: std::str::FromStr>(key: &str, default: T) -> T {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// One MB of what a busy terminal prints: build logs, coloured test output, UTF-8, cursor moves
/// and erases from progress bars, a wide char now and then.
fn sample_mb() -> Vec<u8> {
    let mut out = Vec::with_capacity(MB + 256);
    let mut i = 0u32;
    while out.len() < MB {
        let line = match i % 6 {
            0 => format!("   Compiling crate-{i} v0.{}.0 (registry+https://example.invalid/index)\r\n", i % 30),
            1 => format!("\x1b[1;32mtest\x1b[0m tests::case_{i} ... \x1b[32mok\x1b[0m\r\n"),
            2 => format!("{i:>8} │ 日本語のログ行 — naïve café ✓ {}\r\n", "x".repeat((i % 40) as usize)),
            3 => format!("\r\x1b[K[{:<40}] {:>3}%", "=".repeat((i % 41) as usize), i % 101),
            4 => format!("\r\n\x1b[38;5;{}mwarning\x1b[0m: unused variable `v{i}`\r\n", 208 + i % 8),
            _ => format!("2026-12-02T10:{:02}:{:02}Z INFO request id={i:08x} path=/api/v1/items/{i} status=200 dur=3ms\r\n", i % 60, i % 60),
        };
        out.extend_from_slice(line.as_bytes());
        i += 1;
    }
    out
}

#[test]
fn cat_100_mb_within_time_and_memory_budget() {
    let _turn = measuring();
    let min_mbps = env_or("DONUT_TERM_MIN_MBPS", MIN_MBPS);
    let max_peak = env_or("DONUT_TERM_MAX_PEAK_MB", MAX_PEAK_MB) * MB;
    let chunk = sample_mb();

    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    let mut t = Terminal::new(80, 24, SCROLLBACK);
    let start = Instant::now();
    let mut peak_at_10 = 0;
    for n in 1..=100 {
        // 64 KB reads, as an SSH channel or mosh hands them over.
        for piece in chunk.chunks(64 * 1024) {
            let r = t.feed(piece);
            assert!(r.reply.is_empty());
        }
        if n == 10 {
            peak_at_10 = PEAK.load(Relaxed) - base;
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let _ = t.snapshot();
    let peak = PEAK.load(Relaxed) - base;
    let mbps = 100.0 / secs;
    eprintln!("cat 100 MB: {secs:.2}s = {mbps:.0} MB/s, peak heap {:.1} MB (after 10 MB: {:.1} MB)", peak as f64 / MB as f64, peak_at_10 as f64 / MB as f64);

    assert!(mbps >= min_mbps, "throughput {mbps:.1} MB/s is under the {min_mbps} MB/s budget");
    assert!(peak <= max_peak, "peak heap {} MB is over the {} MB budget", peak / MB, max_peak / MB);
    // History is full after the first MB; the next 90 MB must not grow the heap.
    assert!(peak <= peak_at_10 + peak_at_10 / 10 + MB, "heap keeps growing with input: {peak_at_10} -> {peak} bytes");

    // Still a working terminal after all that.
    t.feed(b"\x1b[0m\r\n\x1b[Kdone");
    assert_eq!(t.text()[23], "done");
    t.scroll(i32::MAX);
    assert_eq!(t.snapshot().scroll_offset as usize, SCROLLBACK, "history is full and capped");
}

#[test]
fn history_is_capped_whatever_the_caller_asks() {
    // Terminal::new clamps scrollback at 100k lines, so a huge request can't eat the phone.
    let _turn = measuring();
    let base = LIVE.load(Relaxed);
    let mut t = Terminal::new(10, 5, usize::MAX);
    let block = "y\r\n".repeat(10_000);
    let mut live_at_cap = 0;
    for n in 1..=15 {
        t.feed(block.as_bytes()); // 150k lines: well past the cap
        if n == 11 {
            live_at_cap = LIVE.load(Relaxed).saturating_sub(base);
        }
    }
    let live = LIVE.load(Relaxed).saturating_sub(base);
    assert!(live <= live_at_cap + MB, "history keeps growing past the cap: {live_at_cap} -> {live} bytes");
    t.scroll(i32::MAX);
    assert_eq!(t.snapshot().scroll_offset, 100_000);
}
