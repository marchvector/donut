#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::git_roots). Seeds: fuzz/corpus/git_roots/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::git_roots(data));
