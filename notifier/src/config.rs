//! `~/.config/donut/notifier.toml`.

use serde::Deserialize;

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    /// Relay mode (store builds): push through the publisher's hosted relay. When set, `[apns]`
    /// and `[fcm]` are ignored and pushes always carry fixed text only.
    pub relay: Option<RelayConfig>,
    pub apns: Option<ApnsConfig>,
    /// Android phones, through Firebase Cloud Messaging (HTTP v1).
    pub fcm: Option<FcmConfig>,
    /// "detailed" (agent name + why) or "private" (fixed text only; nothing readable on the
    /// lock screen beyond "an agent needs you").
    #[serde(default = "default_detail")]
    pub detail: String,
    /// Minimum seconds between two pushes about the same terminal.
    #[serde(default = "default_quiet")]
    pub quiet_seconds: u64,
}

#[derive(Debug, Deserialize, Clone)]
pub struct RelayConfig {
    /// The relay's base URL (https).
    pub url: String,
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

#[derive(Debug, Deserialize, Clone)]
pub struct FcmConfig {
    /// The Firebase project's service-account key (Project settings → Service accounts →
    /// Generate new private key): JSON with project_id, client_email, private_key, token_uri.
    pub service_account: String,
    /// Optional: a phone that registered with this env ("debug" or "release", the app's build)
    /// goes to this other project's service account instead. FCM tokens belong to one Firebase
    /// project, so a debug build tied to a test project needs its own key.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

fn default_detail() -> String {
    "detailed".into()
}
fn default_quiet() -> u64 {
    60
}
fn default_topic() -> String {
    "com.marchvector.donut".into()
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
        assert_eq!((a.topic.as_str(), a.sandbox), ("com.marchvector.donut", true));
        assert_eq!((c.detail.as_str(), c.quiet_seconds), ("detailed", 60));
        assert!(!c.private());
        let typo = super::Config::parse("detail = \"privte\"\n").unwrap();
        assert!(typo.private(), "a typo must not leak names");
        assert!(typo.fcm.is_none() && typo.apns.is_none());
    }

    #[test]
    fn fcm_section() {
        let c = super::Config::parse("[fcm]\nservice_account = \"/sa.json\"\n[fcm.env]\ndebug = \"/dev.json\"\n").unwrap();
        let f = c.fcm.unwrap();
        assert_eq!(f.service_account, "/sa.json");
        assert_eq!(f.env.get("debug").map(String::as_str), Some("/dev.json"));
        assert!(c.apns.is_none(), "FCM alone is a valid config");
    }

    #[test]
    fn relay_section() {
        let c = super::Config::parse("[relay]\nurl = \"https://push.example.org\"\n").unwrap();
        assert_eq!(c.relay.unwrap().url, "https://push.example.org");
        assert!(c.apns.is_none() && c.fcm.is_none(), "the relay alone is a valid config");
    }
}
