#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::hc_lines). Seeds: fuzz/corpus/hc_lines/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::hc_lines(data));
