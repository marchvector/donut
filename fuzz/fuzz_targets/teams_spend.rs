#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::teams_spend). Seeds: fuzz/corpus/teams_spend/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::teams_spend(data));
