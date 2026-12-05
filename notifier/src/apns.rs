//! APNs over HTTP/2 with token (JWT, ES256) auth.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    sandbox_base: String,
    production_base: String,
    http: reqwest::Client,
    jwt: Option<(String, Instant)>,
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
        Self::with_key_pem(&pem, cfg, "https://api.sandbox.push.apple.com", "https://api.push.apple.com")
    }

    pub fn with_key_pem(pem: &str, cfg: &ApnsConfig, sandbox: &str, production: &str) -> Result<Apns, ApnsError> {
        let key = SigningKey::from_pkcs8_pem(pem).map_err(|e| ApnsError::Key(e.to_string()))?;
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
        Ok(Apns {
            key,
            key_id: cfg.key_id.clone(),
            team_id: cfg.team_id.clone(),
            topic: cfg.topic.clone(),
            sandbox_base: sandbox.into(),
            production_base: production.into(),
            http,
            jwt: None,
        })
    }

    /// Provider token; Apple wants it refreshed between 20 and 60 minutes.
    pub fn token(&mut self) -> String {
        if let Some((t, at)) = &self.jwt {
            if at.elapsed() < Duration::from_secs(40 * 60) {
                return t.clone();
            }
        }
        let iat = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "ES256", "kid": self.key_id}).to_string());
        let claims = URL_SAFE_NO_PAD.encode(json!({"iss": self.team_id, "iat": iat}).to_string());
        let input = format!("{header}.{claims}");
        let sig: Signature = self.key.sign(input.as_bytes());
        let jwt = format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()));
        self.jwt = Some((jwt.clone(), Instant::now()));
        jwt
    }

    /// Send to one token, on the APNs host matching where the token came from (`env`:
    /// "production" or anything else = sandbox). Retries once with a fresh provider token on a
    /// 403 about the token.
    pub async fn send(&mut self, device_token: &str, env: &str, payload: &serde_json::Value, collapse: &str) -> Outcome {
        if !device_token.chars().all(|c| c.is_ascii_hexdigit()) || device_token.is_empty() || device_token.len() > 200 {
            return Outcome::Unregistered;
        }
        for attempt in 0..2 {
            match self.send_once(device_token, env, payload, collapse).await {
                Err(reason) if attempt == 0 && (reason == "ExpiredProviderToken" || reason == "InvalidProviderToken") => {
                    self.jwt = None;
                }
                Err(reason) => return Outcome::Failed(reason),
                Ok(o) => return o,
            }
        }
        Outcome::Failed("provider token refused twice".into())
    }

    async fn send_once(&mut self, token: &str, env: &str, payload: &serde_json::Value, collapse: &str) -> Result<Outcome, String> {
        let base = if env == "production" { &self.production_base } else { &self.sandbox_base };
        let url = format!("{base}/3/device/{token}");
        let jwt = self.token();
        let res = self
            .http
            .post(url)
            .bearer_auth(jwt)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-collapse-id", collapse)
            .json(payload)
            .send()
            .await;
        match res {
            Ok(r) if r.status().is_success() => Ok(Outcome::Sent),
            Ok(r) => {
                let status = r.status().as_u16();
                let reason = r.json::<serde_json::Value>().await.ok().and_then(|v| v["reason"].as_str().map(str::to_owned)).unwrap_or_default();
                // Only Apple saying the token is gone removes it. BadDeviceToken usually means the
                // wrong environment, which is our routing problem, not a dead phone.
                if status == 410 || reason == "Unregistered" {
                    Ok(Outcome::Unregistered)
                } else if status == 403 {
                    Err(reason)
                } else {
                    Ok(Outcome::Failed(format!("{status} {reason}")))
                }
            }
            Err(e) => Ok(Outcome::Failed(e.to_string())),
        }
    }
}

/// The notification for one blocked agent. `route` is the id the receiving phone gave this host
/// (from devices.json), so a tap opens this host's agent.
pub fn payload(alert: &crate::watch::Alert, route: &str, private: bool) -> serde_json::Value {
    let (title, body) = alert_text(alert, private);
    json!({
        "aps": {
            "alert": {"title": title, "body": body},
            "sound": "default",
            "badge": alert.blocked_now,
            "thread-id": "donut-needs-you",
            "interruption-level": "time-sensitive",
        },
        "donut": {"route": route, "address": alert.address},
    })
}

/// The lock-screen title and body for one alert (APNs and FCM say the same thing).
pub(crate) fn alert_text(alert: &crate::watch::Alert, private: bool) -> (String, String) {
    if private {
        ("donut".to_owned(), "An agent needs you".to_owned())
    } else {
        let why = match alert.kind.as_deref() {
            Some("permission") => "wants permission",
            Some("question") => "has a question",
            Some("auth") => "needs you to sign in",
            _ => "is waiting for you",
        };
        (alert.name.clone(), format!("{} {why}", alert.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Verifier, VerifyingKey};
    use p256::pkcs8::EncodePrivateKey;

    fn cfg() -> ApnsConfig {
        ApnsConfig { key_path: String::new(), key_id: "KEY123".into(), team_id: "TEAM456".into(), topic: "com.marchvector.donut".into(), sandbox: true }
    }

    fn test_key() -> (String, VerifyingKey) {
        let k = SigningKey::from_bytes(&[7u8; 32].into()).unwrap();
        let pem = k.to_pkcs8_pem(Default::default()).unwrap().to_string();
        (pem, *k.verifying_key())
    }

    #[test]
    fn jwt_is_es256_and_verifies() {
        let (pem, vk) = test_key();
        let mut a = Apns::with_key_pem(&pem, &cfg(), "http://unused", "http://unused").unwrap();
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
        let p = payload(&alert, "route1", false);
        assert_eq!(p["aps"]["alert"]["body"], "web-lead has a question");
        assert_eq!(p["donut"], json!({"route": "route1", "address": "t1"}));
        let p = payload(&alert, "route1", true);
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
        let mut a = Apns::with_key_pem(&pem, &cfg(), &base, "http://production.invalid").unwrap();
        let out = a.send("abcdef0123", "sandbox", &json!({"aps": {}}), "t1").await;
        assert_eq!(out, Outcome::Sent);
        let req = req.await.unwrap().to_lowercase();
        assert!(req.starts_with("post /3/device/abcdef0123 "));
        for h in ["apns-topic: com.marchvector.donut", "apns-push-type: alert", "apns-collapse-id: t1", "authorization: bearer ey"] {
            assert!(req.contains(h), "missing {h} in {req}");
        }
    }

    #[tokio::test]
    async fn dead_tokens_are_reported() {
        let (pem, _) = test_key();
        let (base, _req) = fake_apns(410, r#"{"reason":"Unregistered"}"#).await;
        let mut a = Apns::with_key_pem(&pem, &cfg(), &base, "http://production.invalid").unwrap();
        assert_eq!(a.send("abcd", "sandbox", &json!({}), "x").await, Outcome::Unregistered);
        assert_eq!(a.send("not-hex!", "sandbox", &json!({}), "x").await, Outcome::Unregistered, "garbage never leaves the machine");
    }

    #[tokio::test]
    async fn wrong_environment_is_not_pruned() {
        let (pem, _) = test_key();
        let (base, _req) = fake_apns(400, r#"{"reason":"BadDeviceToken"}"#).await;
        let mut a = Apns::with_key_pem(&pem, &cfg(), &base, "http://production.invalid").unwrap();
        assert!(matches!(a.send("abcd", "sandbox", &json!({}), "x").await, Outcome::Failed(_)));
    }
}
