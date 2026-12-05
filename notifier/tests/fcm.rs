//! The FCM HTTP v1 sender against a fake Google: one local HTTP server that plays both the OAuth
//! token endpoint (the service account's `token_uri`) and `fcm.googleapis.com`. It checks the
//! service-account JWT (RS256, verified with the key's public half), the access-token cache and
//! refresh, the request FCM gets, per-env project routing, and that only UNREGISTERED prunes a
//! phone from devices.json.
//!
//! `fixtures/fcm-test-key.pem` is a throwaway RSA key made for these tests; it signs nothing real.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use donut_notifier::apns::Outcome;
use donut_notifier::fcm::{self, Fcm};
use donut_notifier::watch::Alert;
use donut_notifier::{devices, push, Senders};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const KEY: &str = include_str!("fixtures/fcm-test-key.pem");

#[derive(Debug, Clone)]
struct Req {
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

impl Req {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
    fn form(&self, key: &str) -> Option<String> {
        self.body.split('&').find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(str::to_owned))
    }
}

type Handler = Arc<dyn Fn(&Req, &[Req]) -> (u16, String) + Send + Sync>;

/// The fake: answers every request with `handler(request, earlier requests)` and records it.
struct FakeGoogle {
    base: String,
    log: Arc<Mutex<Vec<Req>>>,
}

impl FakeGoogle {
    async fn start(handler: impl Fn(&Req, &[Req]) -> (u16, String) + Send + Sync + 'static) -> FakeGoogle {
        let handler: Handler = Arc::new(handler);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                let (handler, log) = (handler.clone(), log2.clone());
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let mut raw = Vec::new();
                    let (head, body_at, len) = loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw).to_string();
                        if let Some(i) = text.find("\r\n\r\n") {
                            let head = text[..i].to_owned();
                            let len = head
                                .lines()
                                .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                                .unwrap_or(0);
                            if raw.len() >= i + 4 + len {
                                break (head, i + 4, len);
                            }
                        }
                    };
                    let mut lines = head.lines();
                    let path = lines.next().unwrap().split(' ').nth(1).unwrap().to_owned();
                    let headers = lines
                        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned())))
                        .collect();
                    let req = Req { path, headers, body: String::from_utf8_lossy(&raw[body_at..body_at + len]).into() };
                    let (status, body) = {
                        let mut log = log.lock().unwrap();
                        let r = handler(&req, &log);
                        log.push(req);
                        r
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        FakeGoogle { base, log }
    }

    fn requests(&self) -> Vec<Req> {
        self.log.lock().unwrap().clone()
    }

    /// A service account whose token_uri is this fake.
    fn account(&self, project: &str) -> String {
        json!({
            "type": "service_account",
            "project_id": project,
            "client_email": format!("donut@{project}.iam.gserviceaccount.com"),
            "private_key": KEY,
            "token_uri": format!("{}/token", self.base),
        })
        .to_string()
    }
}

/// A token endpoint that hands out `ya29.N` (N counts token requests), for an hour.
fn token_reply(earlier: &[Req]) -> (u16, String) {
    let n = earlier.iter().filter(|r| r.path == "/token").count() + 1;
    (200, json!({"access_token": format!("ya29.{n}"), "expires_in": 3600, "token_type": "Bearer"}).to_string())
}

fn fcm_error(status: u16, code: &str, error_code: Option<&str>) -> (u16, String) {
    let details: Vec<Value> = error_code
        .map(|c| json!({"@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": c}))
        .into_iter()
        .collect();
    (status, json!({"error": {"code": status, "message": "x", "status": code, "details": details}}).to_string())
}

fn alert() -> Alert {
    Alert { address: "t3".into(), name: "web-lead".into(), kind: Some("permission".into()), blocked_now: 2 }
}

fn public_key() -> Vec<u8> {
    let b64: String = KEY.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
    let k = ring::signature::RsaKeyPair::from_pkcs8(&der).unwrap();
    use ring::signature::KeyPair;
    k.public_key().as_ref().to_vec()
}

#[tokio::test]
async fn sends_a_data_message_with_service_account_auth() {
    let g = FakeGoogle::start(|r, earlier| if r.path == "/token" { token_reply(earlier) } else { (200, r#"{"name":"projects/p/messages/1"}"#.into()) }).await;
    let mut f = Fcm::with_accounts(&g.account("donut-test"), &[], &g.base).unwrap();
    let data = fcm::data(&alert(), "route-1", false);
    assert_eq!(f.send("tok:APA91b-x_y", "release", &data, "t3").await, Outcome::Sent);
    assert_eq!(f.send("tok:APA91b-x_y", "release", &data, "t3").await, Outcome::Sent);

    let reqs = g.requests();
    assert_eq!(reqs.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        ["/token", "/v1/projects/donut-test/messages:send", "/v1/projects/donut-test/messages:send"],
        "one token exchange, then the cached access token");

    // The token exchange: an RS256 JWT for the service account, signed with its key.
    let t = &reqs[0];
    assert_eq!(t.form("grant_type").as_deref(), Some("urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"));
    let jwt = t.form("assertion").unwrap();
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    assert_eq!(header, json!({"alg": "RS256", "typ": "JWT"}));
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(claims["iss"], "donut@donut-test.iam.gserviceaccount.com");
    assert_eq!(claims["aud"], format!("{}/token", g.base));
    assert_eq!(claims["scope"], "https://www.googleapis.com/auth/firebase.messaging");
    assert_eq!(claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap(), 3600);
    let pk = ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, public_key());
    pk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &URL_SAFE_NO_PAD.decode(parts[2]).unwrap())
        .expect("the JWT verifies with the service account's public key");
    let mut forged = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    forged[0] ^= 1;
    assert!(pk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &forged).is_err(), "the check can fail");

    // The send: bearer access token, a data-only message for this token, high priority.
    let s = &reqs[1];
    assert_eq!(s.headers["authorization"], "Bearer ya29.1");
    assert_eq!(reqs[2].headers["authorization"], "Bearer ya29.1");
    assert_eq!(
        s.json(),
        json!({"message": {
            "token": "tok:APA91b-x_y",
            "data": {"title": "web-lead", "body": "web-lead wants permission", "badge": "2", "route": "route-1", "address": "t3"},
            "android": {"priority": "HIGH", "collapse_key": "t3", "ttl": "3600s"},
        }})
    );
    assert!(s.json()["message"].get("notification").is_none(), "the app draws the notification (and its tap)");
}

#[tokio::test]
async fn each_env_goes_to_its_own_project() {
    let g = FakeGoogle::start(|r, earlier| if r.path == "/token" { token_reply(earlier) } else { (200, "{}".into()) }).await;
    let mut f = Fcm::with_accounts(&g.account("donut-prod"), &[("debug".into(), g.account("donut-dev"))], &g.base).unwrap();
    let data = fcm::data(&alert(), "r", true);
    assert_eq!(f.send("a1", "debug", &data, "t3").await, Outcome::Sent);
    assert_eq!(f.send("a2", "release", &data, "t3").await, Outcome::Sent);
    assert_eq!(f.send("a3", "", &data, "t3").await, Outcome::Sent);
    let reqs = g.requests();
    let sends: Vec<(String, String, String)> = reqs
        .iter()
        .filter(|r| r.path != "/token")
        .map(|r| (r.path.clone(), r.headers["authorization"].clone(), r.json()["message"]["token"].as_str().unwrap().to_owned()))
        .collect();
    assert_eq!(
        sends,
        [
            ("/v1/projects/donut-dev/messages:send".into(), "Bearer ya29.1".into(), "a1".into()),
            ("/v1/projects/donut-prod/messages:send".into(), "Bearer ya29.2".into(), "a2".into()),
            ("/v1/projects/donut-prod/messages:send".into(), "Bearer ya29.2".into(), "a3".into()),
        ],
        "debug uses the dev project and its own access token; anything else the default"
    );
    let issuers: Vec<String> = reqs
        .iter()
        .filter(|r| r.path == "/token")
        .map(|r| {
            let jwt = r.form("assertion").unwrap();
            let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(jwt.split('.').nth(1).unwrap()).unwrap()).unwrap();
            claims["iss"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(issuers, ["donut@donut-dev.iam.gserviceaccount.com", "donut@donut-prod.iam.gserviceaccount.com"]);
}

#[tokio::test]
async fn a_refused_access_token_is_replaced_once() {
    // The first send is refused (401); the retry with a new access token goes through.
    let g = FakeGoogle::start(|r, earlier| {
        if r.path == "/token" {
            token_reply(earlier)
        } else if r.headers["authorization"] == "Bearer ya29.1" {
            fcm_error(401, "UNAUTHENTICATED", None)
        } else {
            (200, "{}".into())
        }
    })
    .await;
    let mut f = Fcm::with_accounts(&g.account("p1"), &[], &g.base).unwrap();
    assert_eq!(f.send("a", "release", &fcm::data(&alert(), "r", false), "t3").await, Outcome::Sent);
    let paths: Vec<String> = g.requests().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["/token", "/v1/projects/p1/messages:send", "/token", "/v1/projects/p1/messages:send"]);

    // Refused every time: a failure after one retry, and never a prune.
    let g = FakeGoogle::start(|r, earlier| if r.path == "/token" { token_reply(earlier) } else { fcm_error(401, "UNAUTHENTICATED", None) }).await;
    let mut f = Fcm::with_accounts(&g.account("p1"), &[], &g.base).unwrap();
    let out = f.send("a", "release", &fcm::data(&alert(), "r", false), "t3").await;
    assert!(matches!(out, Outcome::Failed(_)), "{out:?}");
    assert_eq!(g.requests().len(), 4, "two tries, no more");
}

#[tokio::test]
async fn a_token_endpoint_that_refuses_sends_nothing() {
    let g = FakeGoogle::start(|r, _| if r.path == "/token" { (400, r#"{"error":"invalid_grant"}"#.into()) } else { (200, "{}".into()) }).await;
    let mut f = Fcm::with_accounts(&g.account("p1"), &[], &g.base).unwrap();
    let out = f.send("a", "release", &fcm::data(&alert(), "r", false), "t3").await;
    match out {
        Outcome::Failed(why) => assert!(why.contains("invalid_grant"), "{why}"),
        o => panic!("{o:?}"),
    }
    assert!(g.requests().iter().all(|r| r.path == "/token"), "no message without an access token");
}

/// The whole push: devices.json with phones FCM answers differently. Only the one FCM calls
/// UNREGISTERED is removed; a garbage token is neither sent nor removed; an iPhone is left alone
/// when APNs isn't configured.
#[tokio::test]
async fn only_unregistered_prunes_a_phone() {
    let g = FakeGoogle::start(|r, earlier| {
        if r.path == "/token" {
            return token_reply(earlier);
        }
        match r.json()["message"]["token"].as_str().unwrap_or("") {
            "gone" => fcm_error(404, "NOT_FOUND", Some("UNREGISTERED")),
            "bad-arg" => fcm_error(400, "INVALID_ARGUMENT", Some("INVALID_ARGUMENT")),
            "other-project" => fcm_error(403, "PERMISSION_DENIED", Some("SENDER_ID_MISMATCH")),
            "not-found" => fcm_error(404, "NOT_FOUND", None),
            "busy" => fcm_error(503, "UNAVAILABLE", Some("UNAVAILABLE")),
            _ => (200, "{}".into()),
        }
    })
    .await;
    let dir = std::env::temp_dir().join(format!("dn-fcm-{}-{}", std::process::id(), line!()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("devices.json");
    let dev = |platform: &str, token: &str| {
        json!({"platform": platform, "token": token, "label": format!("phone {token}"), "env": "release", "route": "r1"})
    };
    let all = ["ok", "gone", "bad-arg", "other-project", "not-found", "busy", "garbage token\"}"];
    let mut list: Vec<Value> = all.iter().map(|t| dev("android", t)).collect();
    list.push(dev("ios", "abcd"));
    std::fs::write(&path, serde_json::to_vec(&list).unwrap()).unwrap();

    let mut senders = Senders { relay: None, apns: None, fcm: Some(Fcm::with_accounts(&g.account("p1"), &[], &g.base).unwrap()) };
    let sent = push(&mut senders, &path, &alert(), false).await;
    assert_eq!(sent, 1, "only `ok` accepted it");

    let left: Vec<String> = devices::load(&path).into_iter().map(|d| d.token).collect();
    assert_eq!(left, ["ok", "bad-arg", "other-project", "not-found", "busy", "garbage token\"}", "abcd"], "only `gone` was pruned");
    let sent_to: Vec<String> = g
        .requests()
        .iter()
        .filter(|r| r.path != "/token")
        .map(|r| r.json()["message"]["token"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sent_to, ["ok", "gone", "bad-arg", "other-project", "not-found", "busy"], "garbage never leaves the machine; iOS isn't FCM's");
    let _ = std::fs::remove_dir_all(&dir);
}
