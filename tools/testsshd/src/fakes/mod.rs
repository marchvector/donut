//! Fakes of host programs the app runs over SSH, one file each (#71 on): a slice adds its fake
//! here as `pub mod <name>;` and answers its command with one line in `main.rs`'s exec_request,
//! or, for a command that reads stdin first, one line in [`stdin_fake`].

use crate::scenario::Scenario;

pub mod cswap;
pub mod github;
pub mod herdr;
pub mod jira;
pub mod probe;
pub mod setup;
pub mod worktree;
pub mod work;

/// A fake that answers once the command's stdin has ended: (output, exit status).
pub type StdinFake = fn(&Scenario, &[u8]) -> (Vec<u8>, u32);

/// Most stdin a fake keeps (the rest is dropped).
pub const MAX_STDIN: usize = 1024 * 1024;

/// The fake for one of the app's fixed commands that read stdin (the Work CLIs), if `cmd` is one.
pub fn stdin_fake(cmd: &str) -> Option<StdinFake> {
    if cmd == donut_modules::github::GH_COMMAND {
        return Some(github::answer);
    }
    if cmd == donut_modules::jira::TWG_COMMAND {
        return Some(jira::answer);
    }
    None
}
