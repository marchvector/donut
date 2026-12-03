//! The real donut-testsshd binary, driven over SSH by the app's own donut-ssh client: the
//! multi-server behaviour flags (#18), scenario-driven hc and git (#17), and --mosh-chaos (#19).

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use donut_ssh::{DeviceSigner, PtyEvent, Session, SshError, Target};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;
use serde_json::{json, Value};

struct Signer(SigningKey);

impl Signer {
    fn new() -> Signer {
        let mut b = [7u8; 32];
        b[0] = 1;
        Signer(SigningKey::from_bytes(&b.into()).unwrap())
    }
}

impl DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "test").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

/// A running testsshd we started (killed by PID on drop).
struct Server {
    child: Child,
    port: u16,
    pin: String,
    sandbox: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.sandbox);
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    std::env::temp_dir().join(format!("donut-testsshd-it-{}-{tag}-{n}", std::process::id()))
}

fn start(tag: &str, args: &[&str]) -> Server {
    let sandbox = tmp(tag);
    let mut child = Command::new(env!("CARGO_BIN_EXE_donut-testsshd"))
        .args(["--port", "0", "--sandbox", sandbox.to_str().unwrap()])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut port, mut pin) = (0, String::new());
    for l in lines.by_ref() {
        let l = l.unwrap();
        if let Some(p) = l.strip_prefix("listening 127.0.0.1:") {
            port = p.parse().unwrap();
        }
        if let Some(p) = l.strip_prefix("pin ") {
            pin = p.to_owned();
            break;
        }
    }
    assert!(port != 0 && !pin.is_empty(), "testsshd {args:?} did not start");
    // Keep draining stdout so the server never blocks on a full pipe.
    std::thread::spawn(move || for _ in lines {});
    Server { child, port, pin, sandbox }
}

impl Server {
    fn target(&self, pin: &str) -> Target {
        Target { host: "127.0.0.1".into(), port: self.port, user: "tester".into(), host_key_pin: Some(pin.to_owned()) }
    }
    async fn connect(&self) -> Result<Session, SshError> {
        Session::connect(&self.target(&self.pin), &Signer::new()).await
    }
}

const FIXTURE_PIN_OF: &str = "default";

/// Read from a channel until `f` holds on everything received so far.
async fn read_until(pty: &donut_ssh::Pty, secs: u64, f: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let mut got = Vec::new();
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    while !f(&got) {
        match tokio::time::timeout_at(end, pty.recv()).await {
            Ok(PtyEvent::Data(d)) => got.extend(d),
            Ok(PtyEvent::Exit(_)) => {}
            Ok(PtyEvent::Closed) | Err(_) => break,
        }
    }
    got
}

fn lines(b: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(b).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[tokio::test]
async fn host_key_flag_changes_the_fingerprint_and_the_pin_check_catches_it() {
    let good = start("good", &["--scenario", FIXTURE_PIN_OF]);
    let fresh = start("fresh", &["--host-key", "generate"]);
    assert_ne!(good.pin, fresh.pin, "a generated key has its own fingerprint");
    // The app pinned the old key: connecting to the re-keyed host must fail closed.
    match Session::connect(&fresh.target(&good.pin), &Signer::new()).await {
        Err(SshError::HostKeyMismatch { expected, got }) => assert_eq!((expected, got), (good.pin.clone(), fresh.pin.clone())),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("connected despite a changed host key"),
    }
    good.connect().await.expect("the pinned host connects");
    // A key file keeps its fingerprint across restarts.
    let key = tmp("key");
    let a = start("keyfile-a", &["--host-key", key.to_str().unwrap()]);
    let pin_a = a.pin.clone();
    drop(a);
    let b = start("keyfile-b", &["--host-key", key.to_str().unwrap()]);
    assert_eq!(pin_a, b.pin);
    assert_ne!(b.pin, good.pin);
    let _ = std::fs::remove_file(key);
}

#[tokio::test]
async fn reject_keys_refuses_auth() {
    let s = start("reject", &["--reject-keys"]);
    match s.connect().await {
        Err(SshError::AuthRejected { user }) => assert_eq!(user, "tester"),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("authenticated with --reject-keys"),
    }
}

#[tokio::test]
async fn no_hc_and_no_mosh_look_like_missing_commands() {
    let s = start("nohc", &["--no-hc", "--no-mosh"]);
    let ssh = s.connect().await.unwrap();
    let hc = ssh.exec(&donut_hc::connect_command()).await.unwrap();
    assert_eq!(hc.exit_status, Some(127));
    assert!(String::from_utf8_lossy(&hc.stderr).contains("hc: command not found"));
    let mosh = ssh.exec("mosh-server new -s -c 256 -l LANG=en_US.UTF-8").await.unwrap();
    assert_eq!(mosh.exit_status, Some(127));
    // The plain shell still works.
    let other = ssh.exec("uname").await.unwrap();
    assert_eq!(other.exit_status, Some(0));
    // A scenario without hc behaves the same.
    let gamma = start("gamma", &["--scenario", "multi-host#gamma"]);
    let out = gamma.connect().await.unwrap().exec(&donut_hc::connect_command()).await.unwrap();
    assert_eq!(out.exit_status, Some(127));
}

#[tokio::test]
async fn drop_after_kills_the_connection() {
    let s = start("flaky", &["--drop-after", "1"]);
    let ssh = s.connect().await.unwrap();
    assert_eq!(ssh.exec("uname").await.unwrap().exit_status, Some(0));
    tokio::time::sleep(Duration::from_millis(1600)).await;
    assert!(ssh.exec("uname").await.is_err() || ssh.is_closed(), "still connected after --drop-after 1");
    // New connections are accepted (and dropped again later).
    let again = s.connect().await.expect("reconnects");
    assert_eq!(again.exec("uname").await.unwrap().exit_status, Some(0));
}

#[tokio::test]
async fn fake_hc_plays_a_scenario_timeline_with_a_gap() {
    let file = tmp("timeline").with_extension("json");
    std::fs::write(
        &file,
        json!({"description": "short timeline", "hc": {"seq": 10, "terminals": [{"address": "t1", "name": "a", "agent": true, "status": "working"}],
          "timeline": [
            {"at_ms": 100, "terminal": "t1", "status": "blocked", "kind": "question"},
            {"at_ms": 200, "terminal": "t1", "status": "working", "drop": true},
            {"at_ms": 300, "terminal": "t1", "status": "done"}]}})
        .to_string(),
    )
    .unwrap();
    let s = start("timeline", &["--scenario", file.to_str().unwrap()]);
    let ssh = s.connect().await.unwrap();
    let hc = ssh.open_stream(&donut_hc::connect_command()).await.unwrap();
    hc.write(format!("{}\n", donut_hc::request(1, "events.subscribe", json!({}))).into_bytes()).unwrap();
    let got = read_until(&hc, 5, |b| lines(b).len() >= 3).await;
    let msgs: Vec<donut_hc::Message> = String::from_utf8_lossy(&got).lines().map(|l| donut_hc::parse_line(l).unwrap()).collect();
    let mut table = donut_hc::Table::default();
    let applied: Vec<donut_hc::Applied> = msgs
        .iter()
        .map(|m| match m {
            donut_hc::Message::Response { result, .. } => {
                table.snapshot(result["seq"].as_u64().unwrap(), result["terminals"].as_array().unwrap());
                donut_hc::Applied::Changed
            }
            m => table.apply(m),
        })
        .collect();
    assert_eq!(applied, [donut_hc::Applied::Changed, donut_hc::Applied::Changed, donut_hc::Applied::NeedsSnapshot], "{msgs:?}");
    // Re-subscribing gives the server's current table: t1 is done.
    hc.write(format!("{}\n", donut_hc::request(2, "events.subscribe", json!({}))).into_bytes()).unwrap();
    let again = read_until(&hc, 5, |b| !lines(b).is_empty()).await;
    let snap = &lines(&again)[0]["result"];
    assert_eq!((snap["seq"].as_u64(), snap["terminals"][0]["status"]["state"].as_str()), (Some(13), Some("done")));
    let _ = std::fs::remove_file(file);
}

#[tokio::test]
async fn fake_hc_serves_scenario_docs_screens_and_refusals() {
    let s = start("needs", &["--scenario", "needs-you"]);
    let ssh = s.connect().await.unwrap();
    let hc = ssh.open_stream(&donut_hc::connect_command()).await.unwrap();
    for (i, (m, p)) in [
        ("terminal.read", json!({"terminal": "t1", "lines": 40})),
        ("doc.get", json!({"name": "donut.layouts"})),
        ("terminal.send", json!({"terminal": "t1", "text": "hi"})),
        ("terminal.send", json!({"terminal": "t10", "text": "hi"})),
        ("templates.list", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        hc.write(format!("{}\n", donut_hc::request(i as u64 + 1, m, p)).into_bytes()).unwrap();
    }
    let got = lines(&read_until(&hc, 5, |b| lines(b).len() >= 5).await);
    let by_id = |id: u64| got.iter().find(|v| v["id"] == id).unwrap_or_else(|| panic!("no reply {id} in {got:?}"));
    let screen = by_id(1)["result"]["text"].as_str().unwrap();
    assert!(donut_hc::prompt::Prompt::parse_for(screen, Some("permission")).is_some(), "t1's screen is a permission prompt: {screen}");
    assert_eq!(by_id(2)["result"], json!({"value": null, "version": 0}));
    assert_eq!(by_id(3)["error"]["data"]["kind"], "blocked", "a blocked agent refuses an unforced send");
    assert_eq!(by_id(4)["result"]["sent"], true, "a working agent takes it");
    assert_eq!(by_id(5)["result"]["templates"][0]["name"], "fixer");
}

#[tokio::test]
async fn hostile_hc_streams_an_endless_line() {
    let s = start("hostile", &["--scenario", "hostile"]);
    let hc = s.connect().await.unwrap().open_stream(&donut_hc::connect_command()).await.unwrap();
    hc.write(format!("{}\n", donut_hc::request(1, "templates.list", json!({}))).into_bytes()).unwrap();
    let got = read_until(&hc, 10, |b| b.len() > 4 << 20).await;
    let first_nl = got.iter().position(|&b| b == b'\n').unwrap();
    assert!(got.len() > 4 << 20, "only {} bytes", got.len());
    assert!(!got[first_nl + 1..].contains(&b'\n'), "the line after the reply never ends");
}

#[tokio::test]
async fn repos_scenario_answers_git_and_diffs_for_real_and_nothing_else() {
    let s = start("repos", &["--scenario", "repos"]);
    let root = std::fs::canonicalize(&s.sandbox).unwrap();
    let ssh = s.connect().await.unwrap();
    let dirs: Vec<String> = vec![root.join("repos/alpha/src").to_str().unwrap().into(), root.join("repos/beta").to_str().unwrap().into(), "/home/fake/x".into()];
    let git = ssh.open_stream(donut_layout::GIT_ROOTS_COMMAND).await.unwrap();
    git.write(donut_layout::git_roots_input(&dirs)).unwrap();
    git.eof().unwrap();
    let out = read_until(&git, 5, |b| b.iter().filter(|&&c| c == b'\n').count() >= 3).await;
    let facts = donut_layout::parse_git_roots(&dirs, &out);
    let fact = |i: usize| facts.iter().find(|(j, _)| *j == i).and_then(|(_, f)| f.clone());
    assert_eq!(fact(0).map(|f| (f.root, f.branch)), Some((root.join("repos/alpha").to_str().unwrap().into(), Some("main".into()))));
    assert_eq!(fact(1).and_then(|f| f.branch), Some("feature/login".into()));
    assert_eq!(fact(2), None);
    let cmd = donut_ffi::diff_command(root.join("repos/alpha/src/app.py").to_str().unwrap()).unwrap();
    let diff = String::from_utf8_lossy(&ssh.exec(&cmd).await.unwrap().stdout).into_owned();
    assert!(diff.contains("+    print('hello, donut')") && diff.contains("-    print('hi')"), "{diff}");
    // Anything else is echoed, never run.
    let marker = s.sandbox.join("pwned");
    let other = ssh.exec(&format!("touch {}", marker.display())).await.unwrap();
    assert!(String::from_utf8_lossy(&other.stdout).starts_with("exec: "));
    assert!(!marker.exists(), "testsshd ran an arbitrary command");
}

fn have_mosh() -> bool {
    Command::new("mosh-server").arg("--version").output().is_ok()
}

async fn mosh_banner(s: &Server, secs: u64) -> Option<String> {
    let ssh = s.connect().await.unwrap();
    let out = ssh.exec("mosh-server new -s -c 256 -l LANG=en_US.UTF-8").await.unwrap();
    let info = donut_mosh::parse_connect(&String::from_utf8_lossy(&out.stdout)).expect("MOSH CONNECT");
    let client = donut_mosh::MoshClient::connect(format!("127.0.0.1:{}", info.port).parse().unwrap(), &info.key, 60, 12).await.unwrap();
    let mut term = donut_term::Terminal::new(60, 12, 100);
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    while let Ok(ev) = tokio::time::timeout_at(end, client.recv()).await {
        if let donut_mosh::MoshEvent::Host(donut_mosh::HostEvent::Bytes(b)) = ev {
            term.feed(&b);
            let text = term.text().join("\n");
            if text.contains("donut mosh ok") {
                let _ = client.send_keys(vec![4]);
                return Some(text);
            }
        }
    }
    None
}

#[tokio::test]
async fn mosh_chaos_puts_the_relay_in_the_path() {
    if !have_mosh() {
        eprintln!("mosh-server not installed; skipping");
        return;
    }
    let lossy = start("chaos-lossy", &["--mosh-chaos", "lossy:rate=0.2", "--chaos-seed", "3"]);
    assert!(mosh_banner(&lossy, 15).await.is_some(), "mosh works through a lossy relay");
    // A relay that drops everything proves the app is handed the relay's port, not the server's.
    let dark = start("chaos-dark", &["--mosh-chaos", "blackout:after=0,for=600000"]);
    assert!(mosh_banner(&dark, 4).await.is_none(), "the banner got through a total blackout");
}

#[tokio::test]
async fn hostile_mosh_floods_on_resize() {
    if !have_mosh() {
        eprintln!("mosh-server not installed; skipping");
        return;
    }
    let s = start("hostile-mosh", &["--scenario", "hostile"]);
    let ssh = s.connect().await.unwrap();
    let out = ssh.exec("mosh-server new -s -c 256 -l LANG=en_US.UTF-8").await.unwrap();
    let info = donut_mosh::parse_connect(&String::from_utf8_lossy(&out.stdout)).expect("MOSH CONNECT");
    let client = donut_mosh::MoshClient::connect(format!("127.0.0.1:{}", info.port).parse().unwrap(), &info.key, 60, 12).await.unwrap();
    let mut term = donut_term::Terminal::new(60, 12, 100);
    let end = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut resized = false;
    while let Ok(ev) = tokio::time::timeout_at(end, client.recv()).await {
        if let donut_mosh::MoshEvent::Host(donut_mosh::HostEvent::Bytes(b)) = ev {
            term.feed(&b);
        }
        let text = term.text().join("\n");
        if !resized && text.contains("donut mosh ok") {
            client.resize(50, 10).unwrap();
            resized = true;
        }
        // mosh sends screen states, not the byte stream: a screen full of the flood is the proof.
        if resized && text.matches("RRRRRRRRRR").count() >= 5 {
            let _ = client.send_keys(vec![4]);
            return;
        }
    }
    panic!("no resize flood; screen: {:?}", term.text());
}
