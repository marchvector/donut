#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::mosh_frames). Seeds: fuzz/corpus/mosh_frames/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::mosh_frames(data));
