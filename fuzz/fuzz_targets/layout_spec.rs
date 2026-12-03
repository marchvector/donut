#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::layout_spec). Seeds: fuzz/corpus/layout_spec/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::layout_spec(data));
