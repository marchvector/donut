//! `--demo`, the App Review demo host (DEMO.md): what a reviewer's app needs works, and what it
//! must not reach is refused (commands, SFTP outside the sandbox, links, forwards off the
//! allow-list, too many connections, connections that never log in).

mod common;

use std::io::Read;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use common::{start, tmp, Server, Signer};
use donut_ssh::{PtyEvent, Session, Target};
use serde_json::{json, Value};

fn demo_args(key: &std::path::Path) -> Vec<String> {
    ["--demo", "--scenario", "store", "--host-key", key.to_str().unwrap()].iter().map(|s| s.to_string()).collect()
}

fn start_demo(tag: &str, extra: &[&str]) -> (Server, std::path::PathBuf) {
    let key = tmp(&format!("{tag}-key"));
    let mut args = demo_args(&key);
    args.extend(extra.iter().map(|s| s.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    (start(tag, &refs), key)
}

async fn login(s: &Server, user: &str) -> Result<Session, donut_ssh::SshError> {
    let t = Target { host: s.ip.clone(), port: s.port, user: user.into(), host_key_pin: Some(s.pin.clone()) };
    Session::connect(&t, &Signer::new()).await
}

async fn read_lines(pty: &donut_ssh::Pty, n: usize) -> Vec<Value> {
    let mut got = Vec::new();
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let lines: Vec<Value> = String::from_utf8_lossy(&got).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if lines.len() >= n {
            return lines;
        }
        match tokio::time::timeout_at(end, pty.recv()).await {
            Ok(PtyEvent::Data(d)) => got.extend(d),
            Ok(PtyEvent::Exit(_)) => {}
            Ok(PtyEvent::Closed) | Err(_) => return lines,
        }
    }
}

#[tokio::test]
async fn demo_serves_the_app_and_refuses_commands_escapes_and_links() {
    let (s, key) = start_demo("demo-main", &[]);
    // Only the demo user gets in (with any key).
    assert!(login(&s, "root").await.is_err(), "a demo host let root in");
    let ssh = login(&s, "demo").await.expect("the demo user logs in with a fresh key");

    // The app's own hc works: the store scenario's agents.
    let hc = ssh.open_stream(&donut_hc::connect_command()).await.unwrap();
    hc.write(format!("{}\n", donut_hc::request(1, "events.subscribe", json!({}))).into_bytes()).unwrap();
    let got = read_lines(&hc, 1).await;
    assert!(got.first().is_some_and(|v| v["result"]["terminals"].as_array().is_some_and(|t| !t.is_empty())), "no agents: {got:?}");

    // Any other command is "not found", and runs nothing.
    let marker = s.sandbox.join("pwned");
    for cmd in ["id", "uname -a", "cat /etc/passwd", &format!("touch {}", marker.display()), "sh -c 'exec hc connect'; id",
        "mosh-server new -- /bin/sh", "sftp-server", "bash -i"] {
        let out = ssh.exec(cmd).await.unwrap();
        assert_eq!(out.exit_status, Some(127), "{cmd} ran: {out:?}");
        assert!(out.stdout.is_empty(), "{cmd} printed {:?}", String::from_utf8_lossy(&out.stdout));
    }
    assert!(!marker.exists(), "a refused command touched the sandbox");

    // SFTP: the sandbox reads and writes; nothing outside it, no .git, no links.
    let sftp = donut_sftp::Sftp::over_ssh(&ssh).await.unwrap();
    let home = sftp.home().await.unwrap();
    assert_eq!(std::path::Path::new(&home), std::fs::canonicalize(&s.sandbox).unwrap());
    let names: Vec<String> = sftp.list(&home).await.unwrap().into_iter().map(|e| e.name).collect();
    assert!(names.iter().any(|n| n == "quillfern-web"), "the store repo isn't listed: {names:?}");
    sftp.write_atomic(&format!("{home}/notes-from-review.txt"), b"hello").await.expect("a save inside the sandbox");
    assert_eq!(sftp.read(&format!("{home}/notes-from-review.txt"), 1024).await.unwrap(), b"hello");
    for path in ["/etc/passwd", "../../../../etc/passwd", "/", "..", &format!("{home}/../")] {
        assert!(sftp.read(path, 1024).await.is_err(), "read {path} got out");
        assert!(sftp.list(path).await.is_err(), "list {path} got out");
    }
    assert!(sftp.mkdir("/tmp/donut-demo-escape").await.is_err());
    assert!(sftp.rename(&format!("{home}/notes-from-review.txt"), "/tmp/donut-demo-stolen").await.is_err());
    assert!(!std::path::Path::new("/tmp/donut-demo-stolen").exists());
    assert!(sftp.mkdir(&format!("{home}/quillfern-web/.git/hooks2")).await.is_err(), "wrote into a repo's .git");
    let raw = russh_sftp::client::SftpSession::new(ssh.open_subsystem("sftp").await.unwrap()).await.unwrap();
    assert!(raw.symlink(format!("{home}/link-out"), "/etc/passwd").await.is_err(), "made a symlink");
    assert!(std::fs::symlink_metadata(s.sandbox.join("link-out")).is_err());
    assert!(raw.hardlink(format!("{home}/notes-from-review.txt"), format!("{home}/hard")).await.is_err(), "made a hard link");
    let _ = std::fs::remove_file(key);
}

#[tokio::test]
async fn demo_forwards_only_to_the_allow_list() {
    // Two local services; only one is on the allow-list.
    let allowed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (ap, op) = (allowed.local_addr().unwrap().port(), other.local_addr().unwrap().port());
    let (s, key) = start_demo("demo-fwd", &["--demo-forward", &format!("127.0.0.1:{ap}")]);
    let ssh = Arc::new(login(&s, "demo").await.unwrap());
    let reached = |l: tokio::net::TcpListener| async move { tokio::time::timeout(Duration::from_secs(2), l.accept()).await.is_ok() };
    for (port, listener, want) in [(op, other, false), (ap, allowed, true)] {
        let f = ssh.forward_local(0, "127.0.0.1".into(), port).await.unwrap();
        let mut c = tokio::net::TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        use tokio::io::AsyncWriteExt;
        let _ = c.write_all(b"GET / HTTP/1.0\r\n\r\n").await;
        assert_eq!(reached(listener).await, want, "forward to 127.0.0.1:{port}");
    }
    // Off the machine is refused too (it was before --demo; still is).
    let f = ssh.forward_local(0, "192.0.2.1".into(), 80).await.unwrap();
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
    use tokio::io::AsyncReadExt;
    let mut b = [0u8; 1];
    assert!(matches!(tokio::time::timeout(Duration::from_secs(3), c.read(&mut b)).await, Ok(Ok(0)) | Ok(Err(_))), "a forward off the host stayed open");
    let _ = std::fs::remove_file(key);
}

#[tokio::test]
async fn demo_caps_connections_channels_and_logins() {
    let (s, key) = start_demo("demo-limits", &["--demo-limit", "max_conns_per_ip=2", "--demo-limit", "login_timeout=1.5",
        "--demo-limit", "max_channels=3"]);
    // Two connections that never log in hold both slots; a third is closed before any SSH.
    let mut a = std::net::TcpStream::connect((s.ip.as_str(), s.port)).unwrap();
    let mut b = std::net::TcpStream::connect((s.ip.as_str(), s.port)).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let mut c = std::net::TcpStream::connect((s.ip.as_str(), s.port)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut buf = [0u8; 64];
    assert_eq!(c.read(&mut buf).unwrap_or(0), 0, "a third connection from one address was let in");
    // The two that never logged in are dropped after the login timeout.
    for (name, t) in [("a", &mut a), ("b", &mut b)] {
        t.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut all = Vec::new();
        let started = std::time::Instant::now();
        loop {
            match t.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => all.extend_from_slice(&buf[..n]),
            }
        }
        assert!(all.starts_with(b"SSH-2.0-"), "{name} got no SSH banner");
        assert!(started.elapsed() < Duration::from_secs(4), "{name} wasn't dropped at the login timeout");
    }
    // A logged-in connection gets its channels, then no more.
    let ssh = login(&s, "demo").await.unwrap();
    for i in 0..3 {
        assert!(ssh.exec("id").await.is_ok(), "channel {i} refused early");
    }
    assert!(ssh.exec("id").await.is_err(), "a fourth channel was opened");
    let _ = std::fs::remove_file(key);
}

#[test]
fn demo_only_flags_are_checked() {
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_donut-testsshd")).args(["--port", "0"]).args(args).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let sb = tmp("demo-flags");
    let sbs = sb.to_str().unwrap();
    for (args, why) in [
        (vec!["--bind", "0.0.0.0"], "loopback"),
        (vec!["--demo-forward", "127.0.0.1:80"], "need --demo"),
        (vec!["--demo", "--sandbox", sbs], "--host-key"),
        (vec!["--demo", "--host-key", "generate"], "--sandbox"),
        (vec!["--demo", "--host-key", "generate", "--sandbox", sbs, "--reject-keys"], "test flag"),
        (vec!["--demo", "--host-key", "generate", "--sandbox", sbs, "--captive", "http"], "test flag"),
        (vec!["--demo", "--host-key", "generate", "--sandbox", sbs, "--demo-forward", "10.0.0.1:80"], "--demo-forward is"),
        (vec!["--demo", "--host-key", "generate", "--sandbox", sbs, "--demo-limit", "max_conns=0"], "positive"),
        (vec!["--demo", "--host-key", "generate", "--sandbox", sbs, "--demo-user", "x;rm"], "plain name"),
    ] {
        let (code, err) = run(&args);
        assert_eq!(code, Some(2), "{args:?} started");
        assert!(err.contains(why), "{args:?}: {err}");
    }
    let _ = std::fs::remove_dir_all(sb);
}
