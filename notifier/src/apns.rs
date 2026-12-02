//! APNs over HTTP/2 with token (JWT, ES256) auth.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use serde_json::json;

use crate::config::ApnsConfig;

#[derive(Debug, thiserror::Error)]
pub enum ApnsError {
    #[error("APNs key: {0}")]
    Key(String),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
}

pub struct Apns {
    key: SigningKey,
    key_id: String,
    team_id: String,
    topic: String,
    base: String,
    http: reqwest::Client,
    jwt: Option<(String, SystemTime)>,
}

/// What became of one push.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Sent,
    /// The token is dead (uninstalled app, wrong environment): drop it from devices.json.
    Unregistered,
    Failed(String),
}

impl Apns {
    pub fn new(cfg: &ApnsConfig) -> Result<Apns, ApnsError> {
        let pem = std::fs::read_to_string(&cfg.key_path).map_err(|e| ApnsError::Key(format!("{}: {e}", cfg.key_path)))?;
        let base = if cfg.sandbox { "https://api.sandbox.push.apple.com" } else { "https://api.push.apple.com" };
        Self::with_key_pem(&pem, cfg, base)
    }

    pub fn with_key_pem(pem: &str, cfg: &ApnsConfig, base: &str) -> Result<Apns, ApnsError> {
        let key = SigningKey::from_pkcs8_pem(pem).map_err(|e| ApnsError::Key(e.to_string()))?;
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
        Ok(Apns { key, key_id: cfg.key_id.clone(), team_id: cfg.team_id.clone(), topic: cfg.topic.clone(), base: base.into(), http, jwt: None })
    }

    /// Provider token; Apple wants it refreshed between 20 and 60 minutes.
    pub fn token(&mut self) -> String {
        if let Some((t, at)) = &self.jwt {
            if at.elapsed().unwrap_or_default() < Duration::from_secs(40 * 60) {
                return t.clone();
            }
        }
        let iat = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "ES256", "kid": self.key_id}).to_string());
        let claims = URL_SAFE_NO_PAD.encode(json!({"iss": self.team_id, "iat": iat}).to_string());
        let input = format!("{header}.{claims}");
        let sig: Signature = self.key.sign(input.as_bytes());
        let jwt = format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()));
        self.jwt = Some((jwt.clone(), SystemTime::now()));
        jwt
    }

    pub async fn send(&mut self, device_token: &str, payload: &serde_json::Value, collapse: &str) -> Outcome {
        if !device_token.chars().all(|c| c.is_ascii_hexdigit()) || device_token.is_empty() {
            return Outcome::Unregistered;
        }
        let url = format!("{}/3/device/{device_token}", self.base);
        let res = self
            .http
            .post(url)
            .bearer_auth(self.token())
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-collapse-id", collapse)
            .json(payload)
            .send()
            .await;
        match res {
            Ok(r) if r.status().is_success() => Outcome::Sent,
            Ok(r) => {
                let status = r.status().as_u16();
                let reason = r.json::<serde_json::Value>().await.ok().and_then(|v| v["reason"].as_str().map(str::to_owned)).unwrap_or_default();
                if status == 410 || reason == "BadDeviceToken" || reason == "Unregistered" || reason == "DeviceTokenNotForTopic" {
                    Outcome::Unregistered
                } else {
                    Outcome::Failed(format!("{status} {reason}"))
                }
            }
            Err(e) => Outcome::Failed(e.to_string()),
        }
    }
}

/// The notification for one blocked agent. `core` is hc's core id, so the app can find the host
/// the alert came from and deep-link to the agent.
pub fn payload(alert: &crate::watch::Alert, core: &str, private: bool) -> serde_json::Value {
    let (title, body) = if private {
        ("donut".to_owned(), "An agent needs you".to_owned())
    } else {
        let why = match alert.kind.as_deref() {
            Some("permission") => "wants permission",
            Some("question") => "has a question",
            Some("auth") => "needs you to sign in",
            _ => "is waiting for you",
        };
        (alert.name.clone(), format!("{} {why}", alert.name))
    };
    json!({
        "aps": {
            "alert": {"title": title, "body": body},
            "sound": "default",
            "badge": alert.blocked_now,
            "thread-id": "donut-needs-you",
            "interruption-level": "time-sensitive",
        },
        "donut": {"core": core, "address": alert.address},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Verifier, VerifyingKey};
    use p256::pkcs8::EncodePrivateKey;

    fn cfg() -> ApnsConfig {
        ApnsConfig { key_path: String::new(), key_id: "KEY123".into(), team_id: "TEAM456".into(), topic: "co.tyev.donut".into(), sandbox: true }
    }

    fn test_key() -> (String, VerifyingKey) {
        let k = SigningKey::from_bytes(&[7u8; 32].into()).unwrap();
        let pem = k.to_pkcs8_pem(Default::default()).unwrap().to_string();
        (pem, *k.verifying_key())
    }

    #[test]
    fn jwt_is_es256_and_verifies() {
        let (pem, vk) = test_key();
        let mut a = Apns::with_key_pem(&pem, &cfg(), "http://unused").unwrap();
        let t = a.token();
        let parts: Vec<&str> = t.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        assert_eq!(header, json!({"alg": "ES256", "kid": "KEY123"}));
        let claims: serde_json::Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["iss"], "TEAM456");
        let sig = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
        vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).unwrap();
        assert_eq!(a.token(), t, "cached");
    }

    #[test]
    fn payload_privacy() {
        let alert = crate::watch::Alert { address: "t1".into(), name: "web-lead".into(), kind: Some("question".into()), blocked_now: 2 };
        let p = payload(&alert, "core1", false);
        assert_eq!(p["aps"]["alert"]["body"], "web-lead has a question");
        assert_eq!(p["donut"], json!({"core": "core1", "address": "t1"}));
        let p = payload(&alert, "core1", true);
        assert_eq!(p["aps"]["alert"]["body"], "An agent needs you");
        assert!(!p.to_string().contains("web-lead"), "private mode leaks no names to the lock screen");
    }

    /// A one-shot fake APNs (HTTP/1.1) to check the request shape and the dead-token path.
    async fn fake_apns(status: u16, body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let mut req = Vec::new();
            loop {
                let n = s.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(i) = text.find("\r\n\r\n") {
                    let len: usize = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                    if req.len() >= i + 4 + len { break; }
                }
            }
            let resp = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            s.write_all(resp.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&req).to_string()
        });
        (base, h)
    }

    #[tokio::test]
    async fn sends_with_apns_headers() {
        let (pem, _) = test_key();
        let (base, req) = fake_apns(200, "").await;
        let mut a = Apns::with_key_pem(&pem, &cfg(), &base).unwrap();
        let out = a.send("abcdef0123", &json!({"aps": {}}), "t1").await;
        assert_eq!(out, Outcome::Sent);
        let req = req.await.unwrap().to_lowercase();
        assert!(req.starts_with("post /3/device/abcdef0123 "));
        for h in ["apns-topic: co.tyev.donut", "apns-push-type: alert", "apns-collapse-id: t1", "authorization: bearer ey"] {
            assert!(req.contains(h), "missing {h} in {req}");
        }
    }

    #[tokio::test]
    async fn dead_tokens_are_reported() {
        let (pem, _) = test_key();
        let (base, _req) = fake_apns(410, r#"{"reason":"Unregistered"}"#).await;
        let mut a = Apns::with_key_pem(&pem, &cfg(), &base).unwrap();
        assert_eq!(a.send("abcd", &json!({}), "x").await, Outcome::Unregistered);
        assert_eq!(a.send("not-hex!", &json!({}), "x").await, Outcome::Unregistered, "garbage never leaves the machine");
    }
}
