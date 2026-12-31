//! donut-testsshd's library half: the scenario loader (issue #17) and the fake hc's state, so
//! Rust tests can load every shipped scenario and run the app's parsers over it.

pub mod demo;
pub mod fakes;
pub mod fake_run;
pub mod scenario;
