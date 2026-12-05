//! Relay mode: push through the publisher's hosted relay (`relay/`), so a host needs no APNs key
//! or Firebase service account of its own. This is the mode for store builds.
//!
//! - **Pairing**: on first start the notifier makes an Ed25519 key pair, keeps the private half in
//!   `~/.config/donut/relay.key` (0600) and enrols the public half with the relay. The relay
//!   derives this notifier's id from the public key and keeps only that key.
//! - **Registration**: the app still writes its push token to `devices.json` over SFTP, exactly as
//!   in direct mode. Before pushing, the notifier registers each phone with the relay as
//!   (notifier id, route) → token, and unregisters phones that left `devices.json`. What it has
//!   registered is remembered in `relay-routes.json`, so a restart doesn't re-send everything.
//! - **Push**: the notifier sends only `{route, badge, address}`. The relay owns the text (a fixed
//!   "An agent needs you"), so agent names and screen contents never leave the host, whatever
//!   `detail` says.
//!
//! Every request is signed: `donut-timestamp` and `donut-signature` (base64url Ed25519 over
//! [`signing_string`]); `relay/src/auth.ts` checks the same string, and
//! `relay/test/fixtures/signature-vector.json` pins it for both.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::digest::{digest, SHA256};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::apns::Outcome;
use crate::config::RelayConfig;
use crate::devices::Device;
use crate::watch::Alert;

pub struct Relay {
    base: String,
    key: Ed25519KeyPair,
    notifier_id: String,
    http: reqwest::Client,
    state_path: PathBuf,
    state: State,
    enrolled: bool,
}

/// What this notifier has registered with the relay: route → fingerprint of (platform, env, token).
#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    notifier_id: String,
    #[serde(default)]
    routes: BTreeMap<String, String>,
}

/// The string both sides sign and verify.
pub fn signing_string(method: &str, path: &str, timestamp: &str, body: &[u8]) -> String {
    format!("donut-relay-v1\n{}\n{path}\n{timestamp}\n{}", method.to_uppercase(), hex(digest(&SHA256, body).as_ref()))
}

/// The id the relay gives a public key: the first 16 bytes of its SHA-256, hex.
pub fn notifier_id(public_key: &[u8]) -> String {
    hex(&digest(&SHA256, public_key).as_ref()[..16])
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Same rule as the relay's route check (and the app's routes are UUIDs).
fn valid_route(r: &str) -> bool {
    !r.is_empty() && r.len() <= 64 && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn fingerprint(d: &Device) -> String {
    hex(&digest(&SHA256, format!("{}\n{}\n{}", d.platform, d.env, d.token).as_bytes()).as_ref()[..16])
}

/// The relay URL must be https; plain http only to this machine (tests, `wrangler dev`).
pub fn check_url(url: &str) -> Result<String, String> {
    let u = url.trim_end_matches('/');
    let local = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|p| u.starts_with(p));
    if !(u.starts_with("https://") || local) {
        return Err(format!("[relay] url must be https: {u}"));
    }
    Ok(u.to_owned())
}

/// Load the key, or make one (0600) on first use.
pub fn load_or_create_key(path: &Path) -> Result<Vec<u8>, String> {
    if let Ok(b) = std::fs::read(path) {
        return Ok(b);
    }
    let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| "can't generate a relay key".to_string())?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut f = opts.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(doc.as_ref()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(doc.as_ref().to_vec())
}

impl Relay {
    /// Relay mode from config: the key and state live in `dir` (`~/.config/donut`).
    pub fn new(cfg: &RelayConfig, dir: &Path) -> Result<Relay, String> {
        let pkcs8 = load_or_create_key(&dir.join("relay.key"))?;
        Self::with_key(&cfg.url, &pkcs8, dir.join("relay-routes.json"))
    }

    pub fn with_key(url: &str, pkcs8: &[u8], state_path: PathBuf) -> Result<Relay, String> {
        let key = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8).map_err(|e| format!("relay.key isn't an Ed25519 key: {e}"))?;
        let notifier_id = notifier_id(key.public_key().as_ref());
        let mut state: State = std::fs::read(&state_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if state.notifier_id != notifier_id {
            // A new key (or relay.key was replaced): nothing is registered under this id yet.
            state = State { notifier_id: notifier_id.clone(), routes: BTreeMap::new() };
        }
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
        Ok(Relay { base: check_url(url)?, key, notifier_id, http, state_path, state, enrolled: false })
    }

    pub fn notifier_id(&self) -> &str {
        &self.notifier_id
    }

    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.public_key().as_ref())
    }

    /// The two auth headers for one request, at `now` (unix seconds).
    pub fn sign(&self, method: &str, path: &str, body: &[u8], now: u64) -> (String, String) {
        let ts = now.to_string();
        let sig = self.key.sign(signing_string(method, path, &ts, body).as_bytes());
        (ts, URL_SAFE_NO_PAD.encode(sig.as_ref()))
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<serde_json::Value>) -> Result<(u16, serde_json::Value), String> {
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let (ts, sig) = self.sign(method.as_str(), path, &bytes, now);
        let mut req = self.http.request(method, format!("{}{path}", self.base)).header("donut-timestamp", ts).header("donut-signature", sig);
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json").body(bytes);
        }
        let res = req.send().await.map_err(|e| format!("relay: {e}"))?;
        let status = res.status().as_u16();
        let v = res.json::<serde_json::Value>().await.unwrap_or(serde_json::Value::Null);
        Ok((status, v))
    }

    /// Enrol this notifier's public key (idempotent; once per process).
    pub async fn enroll(&mut self) -> Result<(), String> {
        if self.enrolled {
            return Ok(());
        }
        let (status, v) = self.call(reqwest::Method::POST, "/v1/notifiers", Some(json!({"public_key": self.public_key()}))).await?;
        if status != 200 {
            return Err(format!("relay refused enrolment: {status} {}", short(&v["error"])));
        }
        if v["notifier_id"].as_str() != Some(self.notifier_id.as_str()) {
            return Err("relay answered with another notifier id".into());
        }
        self.enrolled = true;
        Ok(())
    }

    async fn register(&mut self, d: &Device) -> Result<(), String> {
        let path = format!("/v1/notifiers/{}/routes/{}", self.notifier_id, d.route);
        let body = json!({"platform": d.platform, "env": d.env, "token": d.token});
        let (status, v) = self.call(reqwest::Method::PUT, &path, Some(body)).await?;
        if status != 204 {
            return Err(format!("{status} {}", short(&v["error"])));
        }
        self.state.routes.insert(d.route.clone(), fingerprint(d));
        Ok(())
    }

    async fn unregister(&mut self, route: &str) -> Result<(), String> {
        let path = format!("/v1/notifiers/{}/routes/{route}", self.notifier_id);
        let (status, v) = self.call(reqwest::Method::DELETE, &path, None).await?;
        if status != 204 {
            return Err(format!("{status} {}", short(&v["error"])));
        }
        self.state.routes.remove(route);
        Ok(())
    }

    /// Bring the relay's routes in line with `devices.json`: register new or changed phones,
    /// unregister ones that are gone. Phones without a usable route are skipped (and logged).
    pub async fn sync(&mut self, devices: &[Device]) -> Result<(), String> {
        self.enroll().await?;
        let mut wanted = BTreeMap::new();
        for d in devices {
            if !valid_route(&d.route) || !matches!(d.platform.as_str(), "ios" | "android") {
                eprintln!("donut-notifier: relay: skipping a {} phone with no usable route (open the host in the app again)", d.platform);
                continue;
            }
            wanted.insert(d.route.clone(), d);
        }
        let mut errors = vec![];
        for (route, d) in &wanted {
            if self.state.routes.get(route) != Some(&fingerprint(d)) {
                if let Err(e) = self.register(d).await {
                    errors.push(format!("register: {e}"));
                }
            }
        }
        let stale: Vec<String> = self.state.routes.keys().filter(|r| !wanted.contains_key(*r)).cloned().collect();
        for route in stale {
            if let Err(e) = self.unregister(&route).await {
                errors.push(format!("unregister: {e}"));
            }
        }
        self.save();
        if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
    }

    fn save(&self) {
        let tmp = self.state_path.with_extension("json.tmp");
        let ok = std::fs::write(&tmp, serde_json::to_vec_pretty(&self.state).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &self.state_path));
        if let Err(e) = ok {
            eprintln!("donut-notifier: relay: can't save {}: {e}", self.state_path.display());
        }
    }

    /// Ask the relay to push to one phone. Counts and ids only; the relay owns the text.
    pub async fn send(&mut self, d: &Device, alert: &Alert) -> Outcome {
        if !valid_route(&d.route) {
            return Outcome::Failed("no usable route".into());
        }
        if !donut_hc::is_address(&alert.address) {
            return Outcome::Failed("not an hc address".into());
        }
        let path = format!("/v1/notifiers/{}/push", self.notifier_id);
        let body = json!({"route": d.route, "badge": alert.blocked_now, "address": alert.address});
        for attempt in 0..2 {
            let (status, v) = match self.call(reqwest::Method::POST, &path, Some(body.clone())).await {
                Ok(r) => r,
                Err(e) => return Outcome::Failed(e),
            };
            match (status, v["result"].as_str()) {
                (200, Some("sent")) => return Outcome::Sent,
                (410, Some("unregistered")) => {
                    // The relay already dropped its mapping.
                    self.state.routes.remove(&d.route);
                    self.save();
                    return Outcome::Unregistered;
                }
                // The relay lost or never had this route (KV not yet consistent, or wiped): register
                // it again and retry once.
                (404, Some("unknown_route")) if attempt == 0 => {
                    if let Err(e) = self.register(d).await {
                        return Outcome::Failed(format!("re-register: {e}"));
                    }
                    self.save();
                }
                (401, _) if attempt == 0 => {
                    // The relay doesn't know this key (its storage was reset): enrol again.
                    self.enrolled = false;
                    self.state.routes.clear();
                    if let Err(e) = self.enroll().await {
                        return Outcome::Failed(e);
                    }
                    if let Err(e) = self.register(d).await {
                        return Outcome::Failed(format!("re-register: {e}"));
                    }
                    self.save();
                }
                _ => return Outcome::Failed(format!("relay: {status} {}", short(if v["detail"].is_null() { &v["error"] } else { &v["detail"] }))),
            }
        }
        Outcome::Failed("relay refused twice".into())
    }
}

fn short(v: &serde_json::Value) -> String {
    v.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert!(check_url("https://push.example.org/").is_ok());
        assert!(check_url("http://127.0.0.1:8787").is_ok());
        assert!(check_url("http://push.example.org").is_err());
        assert!(check_url("ftp://x").is_err());
    }

    #[test]
    fn routes() {
        assert!(valid_route("11111111-2222-3333-4444-555555555555"));
        assert!(!valid_route(""));
        assert!(!valid_route("../x"));
        assert!(!valid_route(&"a".repeat(65)));
    }

    #[test]
    fn key_is_created_once_and_private() {
        let dir = std::env::temp_dir().join(format!("dn-relay-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("relay.key");
        let a = load_or_create_key(&p).unwrap();
        let b = load_or_create_key(&p).unwrap();
        assert_eq!(a, b, "the same key on the second start");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let r = Relay::with_key("https://relay.invalid", &a, dir.join("relay-routes.json")).unwrap();
        assert_eq!(r.notifier_id().len(), 32);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
