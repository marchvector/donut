//! The real donut-testsshd binary, driven over SSH by the app's own donut-ssh client: the
//! multi-server behaviour flags (#18), scenario-driven hc and git (#17), and --mosh-chaos (#19).

mod common;

use std::process::Command;
use std::time::Duration;

use common::{start, tmp, Server, Signer};
use donut_ssh::{PtyEvent, Session, SshError};
use serde_json::{json, Value};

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
    // Cut after 1 s: poll for the close (a loaded machine may take longer than any fixed sleep),
    // within a deadline well past it.
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    while !ssh.is_closed() {
        assert!(tokio::time::Instant::now() < end, "still connected 10 s after --drop-after 1");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(ssh.exec("uname").await.is_err(), "a dropped connection still runs commands");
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

/// mosh-server is required: a missing one fails the test rather than passing it unrun, unless
/// DONUT_ALLOW_NO_MOSH=1 says skipping is intended (a machine that can't install mosh).
fn have_mosh() -> bool {
    if Command::new("mosh-server").arg("--version").output().is_ok() {
        return true;
    }
    assert!(
        std::env::var_os("DONUT_ALLOW_NO_MOSH").is_some(),
        "mosh-server is not installed: brew install mosh, or set DONUT_ALLOW_NO_MOSH=1 to skip the mosh tests"
    );
    eprintln!("mosh-server not installed; skipping (DONUT_ALLOW_NO_MOSH=1)");
    false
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

/// The real timeline player (sleep_until timing, timeline_speed, dropped events, heartbeats, raw
/// lines, restarts ending hc's channels) against a shipped scenario's `gaps_at_ms`,
/// `blocked_at_ms` and `restart_at_ms`, as a client subscribed with donut_hc::Table sees them.
/// Each received line is matched to the timeline step that sent it (in order; an event's seq is
/// checked against the step's), so the facts are compared at the scenario's own times.
async fn play_shipped(spec: &str, speed: f64) {
    use donut_hc::{Applied, Message, Table};
    use donut_testsshd::scenario::{load, StepKind};
    use std::collections::BTreeSet;
    let sc = load(spec, &tmp("play-load")).unwrap();
    let h = sc.hc.as_ref().unwrap();
    // What the player sends, in order: (at_ms, expected seq for an event, restart?).
    let mut seq = h.seq;
    let mut sent: Vec<(u64, Option<u64>, bool)> = Vec::new();
    for st in &h.timeline {
        match &st.what {
            StepKind::Event { drop, .. } => {
                seq += 1;
                if !drop {
                    sent.push((st.at_ms, Some(seq), false));
                }
            }
            StepKind::Restart { seq: first, .. } => {
                seq = first - 1;
                sent.push((st.at_ms, None, true));
            }
            StepKind::Heartbeat | StepKind::Raw(_) => sent.push((st.at_ms, None, false)),
        }
    }
    let total = h.timeline.last().map_or(0, |s| s.at_ms);
    let speed_s = speed.to_string();
    let s = start(&format!("play-{}", spec.replace('#', "-")), &["--scenario", spec, "--timeline-speed", &speed_s]);
    let ssh = s.connect().await.unwrap();
    let subscribe = |hc: &donut_ssh::Pty, id: u64| hc.write(format!("{}\n", donut_hc::request(id, "events.subscribe", json!({}))).into_bytes()).unwrap();
    let mut hc = ssh.open_stream(&donut_hc::connect_command()).await.unwrap();
    let t0 = tokio::time::Instant::now();
    subscribe(&hc, 1);
    let (mut table, mut id, mut awaiting) = (Table::default(), 1, true);
    let (mut next, mut gaps, mut restarts) = (0usize, Vec::new(), Vec::new());
    let mut blocked_after: Vec<(u64, BTreeSet<String>)> = Vec::new();
    let blocked = |t: &Table| -> BTreeSet<String> {
        t.terminals.values().filter(|x| x.status.as_ref().is_some_and(|s| s.state == "blocked")).map(|x| x.address.clone()).collect()
    };
    let end = t0 + Duration::from_secs_f64(total as f64 / 1000.0 / speed + 10.0);
    let mut buf = Vec::new();
    while next < sent.len() || awaiting {
        let ev = tokio::time::timeout_at(end, hc.recv()).await.unwrap_or_else(|_| panic!("{spec}: timed out at step {next}/{}", sent.len()));
        let data = match ev {
            PtyEvent::Data(d) => d,
            PtyEvent::Exit(_) => continue,
            PtyEvent::Closed => {
                // Only a restart ends hc's channel; the client opens a new one and subscribes.
                let (at, _, restart) = *sent.get(next).unwrap_or_else(|| panic!("{spec}: hc ended after the last step"));
                assert!(restart, "{spec}: hc's channel ended at step {next} ({at} ms), not at a restart");
                restarts.push(at);
                next += 1;
                hc = ssh.open_stream(&donut_hc::connect_command()).await.unwrap();
                id += 1;
                subscribe(&hc, id);
                awaiting = true;
                buf.clear();
                continue;
            }
        };
        buf.extend(data);
        while let Some(nl) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=nl).collect();
            let line = String::from_utf8_lossy(&line).trim().to_owned();
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("id").is_some() && v.get("method").is_none() {
                // The subscribe's snapshot.
                let r = &v["result"];
                table.snapshot(r["seq"].as_u64().unwrap(), r["terminals"].as_array().unwrap());
                awaiting = false;
                if let Some(last) = blocked_after.last_mut() {
                    last.1 = blocked(&table);
                }
                continue;
            }
            let (at, want_seq, restart) = *sent.get(next).unwrap_or_else(|| panic!("{spec}: an extra line after the last step: {line}"));
            assert!(!restart, "{spec}: a line arrived where the restart should end the channel: {line}");
            next += 1;
            let scenario_ms = t0.elapsed().as_secs_f64() * 1000.0 * speed;
            assert!(scenario_ms + 50.0 >= at as f64, "{spec}: step at {at} ms sent early, at {scenario_ms:.0} ms");
            assert!(scenario_ms <= at as f64 + 2000.0 * speed, "{spec}: step at {at} ms sent late, at {scenario_ms:.0} ms");
            if let Some(w) = want_seq {
                assert_eq!(v["params"]["seq"].as_u64(), Some(w), "{spec}: the event at {at} ms: {line}");
            }
            if !awaiting {
                if let Ok(m) = donut_hc::parse_line(&line) {
                    if matches!(m, Message::Response { .. }) {
                        continue;
                    }
                    if table.apply(&m) == Applied::NeedsSnapshot {
                        gaps.push(at);
                        id += 1;
                        subscribe(&hc, id);
                        awaiting = true;
                    }
                }
            }
            blocked_after.push((at, blocked(&table)));
        }
    }
    let want_gaps: Vec<u64> = sc.expect["gaps_at_ms"].as_array().map(|a| a.iter().map(|v| v.as_u64().unwrap()).collect()).unwrap_or_default();
    assert_eq!(gaps, want_gaps, "{spec}: where the running testsshd's timeline makes the client re-subscribe");
    let want_restarts: Vec<u64> = sc.expect["restart_at_ms"].as_u64().into_iter().collect();
    assert_eq!(restarts, want_restarts, "{spec}: restarts");
    for (cp, want) in sc.expect["blocked_at_ms"].as_object().into_iter().flatten() {
        let cp: u64 = cp.parse().unwrap();
        let want: BTreeSet<String> = want.as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect();
        let initial = {
            let mut t = Table::default();
            t.snapshot(h.seq, &h.terminals);
            blocked(&t)
        };
        let got = blocked_after.iter().rev().find(|(at, _)| *at < cp).map(|(_, b)| b.clone()).unwrap_or(initial);
        assert_eq!(got, want, "{spec}: blocked at {cp} ms");
    }
    drop(hc);
    ssh.close().await;
}

#[tokio::test]
async fn the_running_player_keeps_live_gap_and_blocked_promises() {
    play_shipped("live", 4.0).await;
}

#[tokio::test]
async fn the_running_player_keeps_restart_promises() {
    play_shipped("restart", 2.0).await;
}

#[tokio::test]
async fn the_running_player_keeps_future_hc_promises() {
    play_shipped("future-hc", 1.0).await;
}

#[tokio::test]
async fn the_running_player_keeps_default_promises() {
    play_shipped("default", 1.0).await;
}
