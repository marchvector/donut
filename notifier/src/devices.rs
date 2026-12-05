//! `~/.config/donut/devices.json`: phones that want pushes. The app adds itself over SFTP; the
//! notifier drops tokens APNs or FCM reports as dead.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Device {
    /// "ios" or "android".
    pub platform: String,
    pub token: String,
    /// What the phone calls itself ("Tyler's iPhone").
    #[serde(default)]
    pub label: String,
    /// iOS: "sandbox" or "production" (which APNs host the token belongs to). Android: "debug" or
    /// "release" (which `[fcm.env]` project, if any, sends to it).
    #[serde(default)]
    pub env: String,
    /// The phone's own id for this host, echoed in the push so the tap opens this host.
    #[serde(default)]
    pub route: String,
}

pub fn load(path: &std::path::Path) -> Vec<Device> {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Remove dead tokens, writing atomically (temp file + rename).
pub fn remove(path: &std::path::Path, dead: &[String]) -> std::io::Result<()> {
    if dead.is_empty() {
        return Ok(());
    }
    let kept: Vec<Device> = load(path).into_iter().filter(|d| !dead.contains(&d.token)).collect();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&kept)?)?;
    std::fs::rename(tmp, path)
}
