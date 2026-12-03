//! Stable-toolchain half of the fuzzing (#28): every committed corpus file, seeds and anything
//! a fuzz run added, is replayed through its driver, and the corpora, the cargo-fuzz targets
//! and the driver list are kept in step.
//!
//! `DONUT_WRITE_SEEDS=1 cargo test -p donut-fuzz --test corpus` (re)writes the seeds into
//! `fuzz/corpus/<target>/`. Some seeds depend on the day (`$gen spend` around today), so the
//! check below is by name, not by bytes.

mod seeds;

use std::collections::BTreeMap;

use donut_fuzz::{driver, TARGETS};
use seeds::{corpus_dir, repo, seeds};

#[test]
fn seeds_are_committed() {
    let all = seeds();
    let write = std::env::var_os("DONUT_WRITE_SEEDS").is_some();
    let mut missing = Vec::new();
    for s in &all {
        let path = corpus_dir(s.target).join(&s.name);
        if write {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &s.bytes).unwrap();
        } else if !path.exists() {
            missing.push(format!("{}/{}", s.target, s.name));
        }
    }
    assert!(missing.is_empty(), "seeds not in fuzz/corpus (run DONUT_WRITE_SEEDS=1 cargo test -p donut-fuzz --test corpus): {missing:?}");
    let mut per: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &all {
        *per.entry(s.target).or_default() += 1;
    }
    for (t, _) in TARGETS {
        assert!(per.get(t).copied().unwrap_or(0) >= 2, "target {t} has {:?} seeds", per.get(t));
    }
}

#[test]
fn every_corpus_file_replays_clean() {
    for (target, f) in TARGETS {
        let dir = corpus_dir(target);
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let p = e.unwrap().path();
            if !p.is_file() {
                continue;
            }
            let bytes = std::fs::read(&p).unwrap();
            if let Err(e) = std::panic::catch_unwind(|| f(&bytes)) {
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                panic!("{target}: {} fails: {}", p.display(), msg.unwrap_or_default());
            }
            n += 1;
        }
        assert!(n > 0, "{target}: empty corpus");
    }
}

#[test]
fn fuzz_targets_match_the_drivers() {
    let manifest = std::fs::read_to_string(repo().join("fuzz/Cargo.toml")).unwrap();
    for (target, _) in TARGETS {
        let src = std::fs::read_to_string(repo().join(format!("fuzz/fuzz_targets/{target}.rs")))
            .unwrap_or_else(|e| panic!("fuzz/fuzz_targets/{target}.rs: {e}"));
        assert!(src.contains(&format!("donut_fuzz::{target}(")), "{target}.rs doesn't call its driver");
        assert!(manifest.contains(&format!("name = \"{target}\"")), "fuzz/Cargo.toml has no [[bin]] {target}");
        assert!(driver(target).is_some());
    }
    let files = std::fs::read_dir(repo().join("fuzz/fuzz_targets")).unwrap().count();
    assert_eq!(files, TARGETS.len(), "a fuzz target without a driver (or the reverse)");
}
