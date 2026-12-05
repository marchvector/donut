//! Firebase Cloud Messaging, HTTP v1, for Android phones. Auth is a service account: a JWT
//! (RS256, signed with the account's key) is traded at its `token_uri` for an OAuth access token,
//! which is cached until shortly before it expires.
//!
//! Pushes are data-only messages: the app builds the notification itself (and its tap target), so
//! a push looks and routes the same whether the app is in front, in the background or not running.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use serde_json::{json, Value};

pub use crate::apns::Outcome;
use crate::config::FcmConfig;

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

#[derive(Debug, thiserror::Error)]
pub enum FcmError {
    #[error("FCM service account: {0}")]
    Key(String),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
}

/// One Firebase project's credentials.
struct Project {
    project_id: String,
    client_email: String,
    token_uri: String,
    key: RsaKeyPair,
    access: Option<(String, Instant)>,
}

pub struct Fcm {
    default: Project,
    /// Device env ("debug", "release") → another project.
    by_env: BTreeMap<String, Project>,
    api_base: String,
    http: reqwest::Client,
    rng: SystemRandom,
}

impl Project {
    /// A service-account JSON as the Firebase console downloads it.
    fn parse(json: &str) -> Result<Project, FcmError> {
        let v: Value = serde_json::from_str(json).map_err(|e| FcmError::Key(format!("not JSON: {e}")))?;
        let field = |k: &str| -> Result<String, FcmError> {
            v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(|| FcmError::Key(format!("no {k}")))
        };
        let project_id = field("project_id")?;
        // It becomes part of the request path.
        if !project_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || project_id.len() > 64 {
            return Err(FcmError::Key("project_id isn't a Firebase project id".into()));
        }
        let token_uri = v["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token").to_owned();
        // The signed assertion goes there: never in clear text off this machine.
        if !(token_uri.starts_with("https://") || token_uri.starts_with("http://127.0.0.1:")) {
            return Err(FcmError::Key("token_uri must be https".into()));
        }
        let key = RsaKeyPair::from_pkcs8(&pem_der(&field("private_key")?)?).map_err(|e| FcmError::Key(format!("private_key: {e}")))?;
        Ok(Project { project_id, client_email: field("client_email")?, token_uri, key, access: None })
    }

    /// The signed assertion traded for an access token (RFC 7523).
    fn assertion(&self, rng: &SystemRandom) -> Result<String, String> {
        let iat = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let header = URL_SAFE_NO_PAD.encode(json!({"alg": "RS256", "typ": "JWT"}).to_string());
        let claims = URL_SAFE_NO_PAD.encode(
            json!({"iss": self.client_email, "scope": SCOPE, "aud": self.token_uri, "iat": iat, "exp": iat + 3600}).to_string(),
        );
        let input = format!("{header}.{claims}");
        let mut sig = vec![0u8; self.key.public().modulus_len()];
        self.key.sign(&RSA_PKCS1_SHA256, rng, input.as_bytes(), &mut sig).map_err(|_| "signing failed".to_string())?;
        Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig)))
    }
}

/// PEM (one block) → DER.
fn pem_der(pem: &str) -> Result<Vec<u8>, FcmError> {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).flat_map(|l| l.trim().chars()).collect();
    STANDARD.decode(b64).map_err(|e| FcmError::Key(format!("private_key isn't PEM: {e}")))
}

/// What an FCM registration token looks like: URL-safe base64 plus `:` (around 160 chars).
pub fn plausible_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 1024 && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
}

impl Fcm {
    pub fn new(cfg: &FcmConfig) -> Result<Fcm, FcmError> {
        let read = |p: &str| std::fs::read_to_string(p).map_err(|e| FcmError::Key(format!("{p}: {e}")));
        let env = cfg.env.iter().map(|(k, p)| Ok((k.clone(), read(p)?))).collect::<Result<Vec<_>, FcmError>>()?;
        Self::with_accounts(&read(&cfg.service_account)?, &env, "https://fcm.googleapis.com")
    }

    /// `default` and each `(env, json)` are service-account JSON documents; `api_base` is where
    /// `/v1/projects/{id}/messages:send` lives (a fake one in tests).
    pub fn with_accounts(default: &str, by_env: &[(String, String)], api_base: &str) -> Result<Fcm, FcmError> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
        let by_env = by_env.iter().map(|(k, j)| Ok((k.clone(), Project::parse(j)?))).collect::<Result<_, FcmError>>()?;
        Ok(Fcm { default: Project::parse(default)?, by_env, api_base: api_base.trim_end_matches('/').into(), http, rng: SystemRandom::new() })
    }

    fn project_ref(&self, env: &str) -> &Project {
        self.by_env.get(env).unwrap_or(&self.default)
    }

    fn project(&mut self, env: &str) -> &mut Project {
        match self.by_env.get_mut(env) {
            Some(p) => p,
            None => &mut self.default,
        }
    }

    /// An access token for `env`'s project, from the cache while it has over a minute left.
    async fn access_token(&mut self, env: &str) -> Result<String, String> {
        if let Some((t, until)) = &self.project_ref(env).access {
            if Instant::now() < *until {
                return Ok(t.clone());
            }
        }
        let (http, rng) = (self.http.clone(), &self.rng);
        let p = self.project_ref(env);
        let jwt = p.assertion(rng)?;
        let uri = p.token_uri.clone();
        let res = http
            .post(&uri)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(format!("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}"))
            .send()
            .await
            .map_err(|e| format!("token: {e}"))?;
        let status = res.status();
        let v: Value = res.json().await.unwrap_or(Value::Null);
        let token = v["access_token"].as_str().filter(|t| status.is_success() && !t.is_empty() && t.len() <= 4096);
        let Some(token) = token else {
            return Err(format!("token: {status} {}", short(v["error"].as_str().unwrap_or(""))));
        };
        let life = v["expires_in"].as_u64().unwrap_or(3600).clamp(60, 3600);
        let token = token.to_owned();
        self.project(env).access = Some((token.clone(), Instant::now() + Duration::from_secs(life - 60)));
        Ok(token)
    }

    /// Send one data message to one registration token, through the project for `env`.
    /// Retries once with a new access token when FCM says the old one is no good.
    pub async fn send(&mut self, token: &str, env: &str, data: &BTreeMap<String, String>, collapse: &str) -> Outcome {
        if !plausible_token(token) {
            // Never sent and never pruned: only FCM saying UNREGISTERED removes a device.
            return Outcome::Failed("not an FCM registration token".into());
        }
        for attempt in 0..2 {
            match self.send_once(token, env, data, collapse).await {
                Err(Retry) if attempt == 0 => self.project(env).access = None,
                Err(Retry) => return Outcome::Failed("access token refused twice".into()),
                Ok(o) => return o,
            }
        }
        unreachable!()
    }

    async fn send_once(&mut self, token: &str, env: &str, data: &BTreeMap<String, String>, collapse: &str) -> Result<Outcome, Retry> {
        let access = match self.access_token(env).await {
            Ok(a) => a,
            Err(e) => return Ok(Outcome::Failed(e)),
        };
        let url = format!("{}/v1/projects/{}/messages:send", self.api_base, self.project_ref(env).project_id);
        let body = json!({"message": {
            "token": token,
            "data": data,
            "android": {"priority": "HIGH", "collapse_key": collapse, "ttl": "3600s"},
        }});
        let res = match self.http.post(url).bearer_auth(access).json(&body).send().await {
            Ok(r) => r,
            Err(e) => return Ok(Outcome::Failed(e.to_string())),
        };
        let status = res.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(Outcome::Sent);
        }
        let v: Value = res.json().await.unwrap_or(Value::Null);
        let err = &v["error"];
        let code = err["details"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|d| d["errorCode"].as_str())
            .unwrap_or_else(|| err["status"].as_str().unwrap_or(""));
        // Only FCM saying the token is gone removes it. INVALID_ARGUMENT, SENDER_ID_MISMATCH and
        // the rest are our setup (or the wrong project for this env), not a dead phone.
        if code == "UNREGISTERED" {
            Ok(Outcome::Unregistered)
        } else if status == 401 {
            Err(Retry)
        } else {
            Ok(Outcome::Failed(format!("{status} {}", short(code))))
        }
    }
}

struct Retry;

/// For logs: a server's words, bounded and on one line.
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

/// The data an Android phone turns into a notification. FCM data values are strings. `route` is
/// the id the phone gave this host, so a tap opens this host's agent.
pub fn data(alert: &crate::watch::Alert, route: &str, private: bool) -> BTreeMap<String, String> {
    let (title, body) = crate::apns::alert_text(alert, private);
    BTreeMap::from([
        ("title".to_owned(), title),
        ("body".to_owned(), body),
        ("badge".to_owned(), alert.blocked_now.to_string()),
        ("route".to_owned(), route.to_owned()),
        ("address".to_owned(), alert.address.clone()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert!(plausible_token("dGVzdA:APA91bH-x_y"));
        assert!(!plausible_token(""));
        assert!(!plausible_token("a b"));
        assert!(!plausible_token("a\"}"));
        assert!(!plausible_token(&"a".repeat(1025)));
    }

    #[test]
    fn data_privacy() {
        let alert = crate::watch::Alert { address: "t1".into(), name: "web-lead".into(), kind: Some("auth".into()), blocked_now: 3 };
        let d = data(&alert, "r1", false);
        assert_eq!(d["body"], "web-lead needs you to sign in");
        assert_eq!((d["route"].as_str(), d["address"].as_str(), d["badge"].as_str()), ("r1", "t1", "3"));
        let d = data(&alert, "r1", true);
        assert_eq!((d["title"].as_str(), d["body"].as_str()), ("donut", "An agent needs you"));
        assert!(!d.values().any(|v| v.contains("web-lead")), "private mode leaks no names");
    }

    #[test]
    fn bad_service_accounts() {
        assert!(Project::parse("{}").is_err());
        let sa = |id: &str, uri: &str| json!({"project_id": id, "client_email": "a@b", "private_key": "x", "token_uri": uri}).to_string();
        let e = Project::parse(&sa("p/../x", "https://t")).err().unwrap().to_string();
        assert!(e.contains("project_id"), "{e}");
        let e = Project::parse(&sa("p", "http://evil.example/token")).err().unwrap().to_string();
        assert!(e.contains("https"), "{e}");
    }
}
