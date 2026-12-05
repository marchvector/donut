//! Relay mode against a fake relay: one local HTTP server that speaks the relay's API
//! (`relay/src/relay.ts`), checks every request's Ed25519 signature with the enrolled public key,
//! and answers pushes from a table of routes. It checks pairing, registration and unregistration
//! from devices.json, that pushes carry counts and ids only (never names), dead-token pruning on
//! 410, and re-registration when the relay forgot a route. The signing string itself is pinned by
//! `relay/test/fixtures/signature-vector.json`, which the relay's vitest suite also checks.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use donut_notifier::apns::Outcome;
use donut_notifier::relay::{notifier_id, signing_string, Relay};
use donut_notifier::watch::Alert;
use donut_notifier::{devices, push, Senders};
use ring::signature::{UnparsedPublicKey, ED25519};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn signature_vector_matches_the_relay() {
    let v: Value = serde_json::from_str(include_str!("../../relay/test/fixtures/signature-vector.json")).unwrap();
    let seed: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&v["seed_hex"].as_str().unwrap()[i * 2..i * 2 + 2], 16).unwrap()).collect();
    let key = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    use ring::signature::KeyPair;
    assert_eq!(URL_SAFE_NO_PAD.encode(key.public_key().as_ref()), v["public_key"].as_str().unwrap());
    assert_eq!(notifier_id(key.public_key().as_ref()), v["notifier_id"].as_str().unwrap());
    let s = signing_string(v["method"].as_str().unwrap(), v["path"].as_str().unwrap(), v["timestamp"].as_str().unwrap(), v["body"].as_str().unwrap().as_bytes());
    assert_eq!(s, v["signing_string"].as_str().unwrap());
    assert_eq!(URL_SAFE_NO_PAD.encode(key.sign(s.as_bytes()).as_ref()), v["signature"].as_str().unwrap());
}

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    body: String,
}

#[derive(Default)]
struct Fake {
    /// notifier id → public key
    notifiers: BTreeMap<String, Vec<u8>>,
    /// (nid, route) → device JSON
    routes: BTreeMap<(String, String), Value>,
    /// token → what the "push service" says
    answers: BTreeMap<String, &'static str>,
    log: Vec<Req>,
    pushes: Vec<Value>,
}

fn verify(pk: &[u8], method: &str, path: &str, headers: &BTreeMap<String, String>, body: &str) -> bool {
    let (Some(ts), Some(sig)) = (headers.get("donut-timestamp"), headers.get("donut-signature")) else { return false };
    let Ok(sig) = URL_SAFE_NO_PAD.decode(sig) else { return false };
    UnparsedPublicKey::new(&ED25519, pk).verify(signing_string(method, path, ts, body.as_bytes()).as_bytes(), &sig).is_ok()
}

fn answer(f: &mut Fake, method: &str, path: &str, headers: &BTreeMap<String, String>, body: &str) -> (u16, Value) {
    if path == "/v1/notifiers" {
        let pk = URL_SAFE_NO_PAD.decode(serde_json::from_str::<Value>(body).unwrap()["public_key"].as_str().unwrap()).unwrap();
        assert!(verify(&pk, method, path, headers, body), "enrolment signed with the enrolled key");
        let nid = notifier_id(&pk);
        f.notifiers.insert(nid.clone(), pk);
        return (200, json!({"notifier_id": nid}));
    }
    let rest = path.strip_prefix("/v1/notifiers/").unwrap();
    let (nid, sub) = rest.split_once('/').unwrap();
    let Some(pk) = f.notifiers.get(nid).cloned() else { return (401, json!({"error": "unknown notifier"})) };
    assert!(verify(&pk, method, path, headers, body), "{method} {path} is signed");
    if let Some(route) = sub.strip_prefix("routes/") {
        let k = (nid.to_owned(), route.to_owned());
        if method == "PUT" {
            f.routes.insert(k, serde_json::from_str(body).unwrap());
        } else {
            f.routes.remove(&k);
        }
        return (204, Value::Null);
    }
    let p: Value = serde_json::from_str(body).unwrap();
    let mut keys: Vec<&String> = p.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["address", "badge", "route"], "counts and ids only");
    f.pushes.push(p.clone());
    let k = (nid.to_owned(), p["route"].as_str().unwrap().to_owned());
    let Some(dev) = f.routes.get(&k).cloned() else { return (404, json!({"result": "unknown_route"})) };
    match f.answers.get(dev["token"].as_str().unwrap()).copied().unwrap_or("sent") {
        "gone" => {
            f.routes.remove(&k);
            (410, json!({"result": "unregistered"}))
        }
        "busy" => (502, json!({"result": "failed", "detail": "503 UNAVAILABLE"})),
        _ => (200, json!({"result": "sent"})),
    }
}

async fn start(fake: Arc<Mutex<Fake>>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else { return };
            let fake = fake.clone();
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
                let mut first = lines.next().unwrap().split(' ');
                let (method, path) = (first.next().unwrap().to_owned(), first.next().unwrap().to_owned());
                let headers: BTreeMap<String, String> =
                    lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))).collect();
                let body = String::from_utf8_lossy(&raw[body_at..body_at + len]).to_string();
                let (status, v) = {
                    let mut f = fake.lock().unwrap();
                    let r = answer(&mut f, &method, &path, &headers, &body);
                    f.log.push(Req { method, path, body });
                    r
                };
                let text = if v.is_null() { String::new() } else { v.to_string() };
                let resp = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    base
}

fn alert() -> Alert {
    Alert { address: "t3".into(), name: "web-lead".into(), kind: Some("question".into()), blocked_now: 2 }
}

fn dev(platform: &str, token: &str, route: &str) -> Value {
    let env = if platform == "ios" { "production" } else { "release" };
    json!({"platform": platform, "token": token, "label": format!("phone {token}"), "env": env, "route": route})
}

fn tmp(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("dn-relay-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn relay_mode_end_to_end() {
    let fake = Arc::new(Mutex::new(Fake::default()));
    fake.lock().unwrap().answers.insert("dead00".into(), "gone");
    fake.lock().unwrap().answers.insert("busy:token".into(), "busy");
    let base = start(fake.clone()).await;
    let dir = tmp("e2e");
    let devices_path = dir.join("devices.json");
    let list = vec![dev("ios", "abcd01", "route-a"), dev("android", "fcm:token", "route-b"), dev("ios", "dead00", "route-c"), dev("android", "busy:token", "route-d"), dev("ios", "beef", "")];
    std::fs::write(&devices_path, serde_json::to_vec(&list).unwrap()).unwrap();

    let key = donut_notifier::relay::load_or_create_key(&dir.join("relay.key")).unwrap();
    let relay = Relay::with_key(&base, &key, dir.join("relay-routes.json")).unwrap();
    let nid = relay.notifier_id().to_owned();
    let mut senders = Senders { relay: Some(relay), apns: None, fcm: None };

    let sent = push(&mut senders, &devices_path, &alert(), false).await;
    assert_eq!(sent, 2, "route-a and route-b");
    {
        let f = fake.lock().unwrap();
        assert!(f.notifiers.contains_key(&nid), "enrolled");
        let routes: Vec<&str> = f.routes.keys().map(|(_, r)| r.as_str()).collect();
        assert_eq!(routes, ["route-a", "route-b", "route-d"], "registered; the dead one was dropped by the relay; no route, no registration");
        for p in &f.pushes {
            assert!(!p.to_string().contains("web-lead"), "agent names never reach the relay, even with detail = detailed");
            assert_eq!((p["badge"].as_u64(), p["address"].as_str()), (Some(2), Some("t3")));
        }
        assert!(f.log.iter().all(|r| !r.body.contains("phone ")), "labels never reach the relay");
        assert!(f.log.iter().all(|r| r.path.starts_with("/v1/notifiers")), "only the relay API");
    }
    let left: Vec<String> = devices::load(&devices_path).into_iter().map(|d| d.token).collect();
    assert_eq!(left, ["abcd01", "fcm:token", "busy:token", "beef"], "only the 410 was pruned from devices.json");

    // Second push: nothing new to register.
    let before = fake.lock().unwrap().log.iter().filter(|r| r.method == "PUT").count();
    push(&mut senders, &devices_path, &alert(), true).await;
    let after = fake.lock().unwrap().log.iter().filter(|r| r.method == "PUT").count();
    assert_eq!(before, after, "unchanged phones aren't re-registered");

    // A phone leaves devices.json: its route is unregistered.
    let list = vec![dev("ios", "abcd01", "route-a")];
    std::fs::write(&devices_path, serde_json::to_vec(&list).unwrap()).unwrap();
    push(&mut senders, &devices_path, &alert(), false).await;
    let routes: Vec<String> = fake.lock().unwrap().routes.keys().map(|(_, r)| r.clone()).collect();
    assert_eq!(routes, ["route-a"]);

    // The relay forgot route-a (KV lag, or storage reset): the notifier registers it again.
    fake.lock().unwrap().routes.clear();
    let mut senders2 = senders;
    let relay = senders2.relay.as_mut().unwrap();
    let d = devices::load(&devices_path).remove(0);
    assert_eq!(relay.send(&d, &alert()).await, Outcome::Sent);
    assert_eq!(fake.lock().unwrap().routes.len(), 1);

    // The relay lost the notifier itself: it enrols again and re-registers.
    fake.lock().unwrap().notifiers.clear();
    fake.lock().unwrap().routes.clear();
    assert_eq!(relay.send(&d, &alert()).await, Outcome::Sent);

    // A restart reads relay-routes.json and doesn't re-register.
    let relay = Relay::with_key(&base, &key, dir.join("relay-routes.json")).unwrap();
    let mut senders3 = Senders { relay: Some(relay), apns: None, fcm: None };
    let puts = fake.lock().unwrap().log.iter().filter(|r| r.method == "PUT").count();
    push(&mut senders3, &devices_path, &alert(), false).await;
    assert_eq!(fake.lock().unwrap().log.iter().filter(|r| r.method == "PUT").count(), puts);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn bad_addresses_never_leave_the_host() {
    let fake = Arc::new(Mutex::new(Fake::default()));
    let base = start(fake.clone()).await;
    let dir = tmp("addr");
    let key = donut_notifier::relay::load_or_create_key(&dir.join("relay.key")).unwrap();
    let mut relay = Relay::with_key(&base, &key, dir.join("relay-routes.json")).unwrap();
    let d: devices::Device = serde_json::from_value(dev("ios", "abcd01", "route-a")).unwrap();
    let bad = Alert { address: "-rf /".into(), ..alert() };
    assert!(matches!(relay.send(&d, &bad).await, Outcome::Failed(_)));
    assert!(fake.lock().unwrap().log.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
