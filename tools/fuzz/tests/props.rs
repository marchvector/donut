//! The proptest equivalent of the cargo-fuzz targets, for the stable toolchain (#28): each driver
//! gets random bytes and random mutations of its committed corpus (byte flips, inserts, deletes,
//! splices of another seed, truncation), so structure-aware inputs reach deep into each parser.
//!
//! `PROPTEST_CASES` sets the cases per target (default 256 here; the nightly job runs far more).
//! A failure prints the minimal input, which belongs in `fuzz/corpus/<target>/` once fixed.

#[allow(dead_code)] // shared with tests/corpus.rs
mod seeds;

use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};

#[derive(Debug, Clone)]
enum Edit {
    Flip(usize, u8),
    Insert(usize, Vec<u8>),
    Delete(usize, usize),
    Splice(usize, usize, usize),
    Truncate(usize),
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Edit::Flip(i, b)),
        (any::<usize>(), prop::collection::vec(prop_oneof![any::<u8>(), Just(b'"'), Just(b'{'), Just(b'}'), Just(b'['), Just(b']'), Just(b'\n'), Just(0x1b), Just(b'1')], 1..16))
            .prop_map(|(i, b)| Edit::Insert(i, b)),
        (any::<usize>(), 1usize..64).prop_map(|(i, n)| Edit::Delete(i, n)),
        (any::<usize>(), any::<usize>(), 1usize..256).prop_map(|(s, i, n)| Edit::Splice(s, i, n)),
        any::<usize>().prop_map(Edit::Truncate),
    ]
}

fn apply(mut b: Vec<u8>, edits: &[Edit], pool: &[Vec<u8>]) -> Vec<u8> {
    for e in edits {
        let at = |i: usize, len: usize| if len == 0 { 0 } else { i % (len + 1) };
        match e {
            Edit::Flip(i, x) if !b.is_empty() => {
                let i = i % b.len();
                b[i] ^= x | 1;
            }
            Edit::Insert(i, bytes) => {
                let i = at(*i, b.len());
                b.splice(i..i, bytes.iter().copied());
            }
            Edit::Delete(i, n) if !b.is_empty() => {
                let i = i % b.len();
                b.drain(i..(i + n).min(b.len()));
            }
            Edit::Splice(s, i, n) if !pool.is_empty() => {
                let src = &pool[s % pool.len()];
                let from = at(*i, src.len());
                let chunk = &src[from..(from + n).min(src.len())];
                let to = at(*i, b.len());
                b.splice(to..to, chunk.iter().copied());
            }
            Edit::Truncate(i) => {
                let n = at(*i, b.len());
                b.truncate(n);
            }
            _ => {}
        }
    }
    b
}

fn cases() -> u32 {
    std::env::var("PROPTEST_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(256)
}

fn run_target(target: &str) {
    let f = donut_fuzz::driver(target).unwrap();
    let pool: Vec<Vec<u8>> = seeds::seeds().into_iter().filter(|s| s.target == target).map(|s| s.bytes).collect();
    assert!(!pool.is_empty());
    let mut runner = TestRunner::new(Config { cases: cases(), failure_persistence: None, ..Config::default() });
    let mutated = (0..pool.len(), prop::collection::vec(edit(), 0..8)).prop_map({
        let pool = pool.clone();
        move |(i, edits)| apply(pool[i].clone(), &edits, &pool)
    });
    let input = prop_oneof![3 => mutated, 1 => prop::collection::vec(any::<u8>(), 0..512)];
    let r = runner.run(&input, |bytes| {
        f(&bytes);
        Ok(())
    });
    if let Err(e) = r {
        panic!("{target}: {e}");
    }
}

#[test]
fn layout_spec() {
    run_target("layout_spec");
}

#[test]
fn prompt() {
    run_target("prompt");
}

#[test]
fn transcript() {
    run_target("transcript");
}

#[test]
fn teams_spend() {
    run_target("teams_spend");
}

#[test]
fn mosh_frames() {
    run_target("mosh_frames");
}

#[test]
fn hc_lines() {
    run_target("hc_lines");
}

#[test]
fn enrol_qr() {
    run_target("enrol_qr");
}

#[test]
fn git_roots() {
    run_target("git_roots");
}

#[test]
fn every_target_has_a_property() {
    let src = include_str!("props.rs");
    for (t, _) in donut_fuzz::TARGETS {
        assert!(src.contains(&format!("run_target(\"{t}\")")), "no proptest for {t}");
    }
}

proptest! {
    /// Structure-aware: a well-formed host message with any resize, text and echo ack. Random
    /// bytes rarely spell a valid two-level protobuf; this reaches the size checks directly.
    #[test]
    fn mosh_host_message_any_resize(
        cols in prop_oneof![0u64..1200, any::<u64>()],
        rows in prop_oneof![0u64..700, any::<u64>()],
        text in prop::collection::vec(any::<u8>(), 0..64),
        ack in any::<u64>(),
    ) {
        let mut input = vec![2u8];
        input.extend(seeds::host_message(&text, cols, rows, ack));
        donut_fuzz::mosh_frames(&input);
    }
}
