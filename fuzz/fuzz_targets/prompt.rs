#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::prompt). Seeds: fuzz/corpus/prompt/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::prompt(data));
