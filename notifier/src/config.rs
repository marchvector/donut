//! `~/.config/donut/notifier.toml`.

use serde::Deserialize;

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    pub apns: Option<ApnsConfig>,
    /// "detailed" (agent name + why) or "private" (fixed text only; nothing readable on the
    /// lock screen beyond "an agent needs you").
    #[serde(default = "default_detail")]
    pub detail: String,
    /// Minimum seconds between two pushes about the same terminal.
    #[serde(default = "default_quiet")]
    pub quiet_seconds: u64,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ApnsConfig {
    /// The .p8 key from developer.apple.com (Keys → Apple Push Notifications service).
    pub key_path: String,
    pub key_id: String,
    pub team_id: String,
    /// The app's bundle id.
    #[serde(default = "default_topic")]
    pub topic: String,
    /// true for development builds (Xcode installs), false for TestFlight/App Store.
    #[serde(default = "default_true")]
    pub sandbox: bool,
}

fn default_detail() -> String {
    "detailed".into()
}
fn default_quiet() -> u64 {
    60
}
fn default_topic() -> String {
    "co.tyev.donut".into()
}
fn default_true() -> bool {
    true
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, toml::de::Error> {
        toml::from_str(text)
    }

    /// Fails closed: only exactly "detailed" puts agent names on the lock screen.
    pub fn private(&self) -> bool {
        self.detail != "detailed"
    }
}

pub fn config_dir() -> std::path::PathBuf {
    std::env::var_os("DONUT_CONFIG_DIR")
        .map(Into::into)
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/donut"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn defaults() {
        let c = super::Config::parse("[apns]\nkey_path = \"/k.p8\"\nkey_id = \"ABC\"\nteam_id = \"T\"\n").unwrap();
        let a = c.apns.clone().unwrap();
        assert_eq!((a.topic.as_str(), a.sandbox), ("co.tyev.donut", true));
        assert_eq!((c.detail.as_str(), c.quiet_seconds), ("detailed", 60));
        assert!(!c.private());
        let typo = super::Config::parse("detail = \"privte\"\n").unwrap();
        assert!(typo.private(), "a typo must not leak names");
    }
}
