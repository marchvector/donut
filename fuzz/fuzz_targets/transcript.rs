#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::transcript). Seeds: fuzz/corpus/transcript/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::transcript(data));
