//! What the Work fakes (GitHub #76, Jira #77) share: the scenario's `work` fixtures and the
//! frame the app's fixed CLI commands print (`donut_modules::work`).
//!
//! ```json
//! "work": {"github": {"prs": [...], "issues": [...]}, "jira": {"issues": [...]}}
//! ```

use serde::Deserialize;

/// The scenario's `work` field: fixture data for the fake CLIs (fictional repos and issues).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    #[serde(default)]
    pub github: Option<super::github::Fixture>,
    #[serde(default)]
    pub jira: Option<super::jira::Fixture>,
}

/// The frame the real scripts print: exit code, the keychain (macOS, failures only), stderr on
/// one line, then stdout.
pub fn frame(exit: u32, keychain_locked: Option<bool>, err: &str, stdout: &[u8]) -> Vec<u8> {
    let kc = match keychain_locked {
        Some(true) => "locked",
        Some(false) => "unlocked",
        None => "",
    };
    let mut out = format!("{}\nexit={exit}\nkeychain={kc}\nerr={}\n--\n", donut_modules::work::FRAME_HEADER, err.replace(['\n', '\r'], " ")).into_bytes();
    out.extend_from_slice(stdout);
    out
}
