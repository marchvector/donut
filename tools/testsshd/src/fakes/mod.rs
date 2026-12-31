//! Fakes of host programs the app runs over SSH, one file each (#71 on): a slice adds its fake
//! here as `pub mod <name>;` and answers its command with one line in `main.rs`'s exec_request.

pub mod cswap;
pub mod herdr;
pub mod probe;
pub mod worktree;
