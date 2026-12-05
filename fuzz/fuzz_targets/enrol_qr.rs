#![no_main]
// Driver and its invariants: tools/fuzz/src/lib.rs (donut_fuzz::enrol_qr). Seeds: fuzz/corpus/enrol_qr/.
libfuzzer_sys::fuzz_target!(|data: &[u8]| donut_fuzz::enrol_qr(data));
