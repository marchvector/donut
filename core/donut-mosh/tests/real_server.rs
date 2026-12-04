//! donut-mosh against the real `mosh-server` (skipped when it isn't installed).

use std::time::Duration;

use donut_mosh::{parse_connect, HostEvent, MoshClient, MoshEvent};
use donut_term::Terminal;

async fn start_server(script: &str) -> Option<(u16, String)> {
    start_server_on(script, 0).await
}

/// `offset` keeps tests that run side by side (and rounds of one) off each other's port.
async fn start_server_on(script: &str, offset: u16) -> Option<(u16, String)> {
    let port = 61000 + (std::process::id() % 900) as u16 * 8 % 3000 + offset;
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-p", &port.to_string(), "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", script])
        .env("LANG", "en_US.UTF-8")
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let info = parse_connect(&text).unwrap_or_else(|| panic!("no MOSH CONNECT in {text:?}"));
    Some((info.port, info.key))
}

struct Screen {
    client: MoshClient,
    term: Terminal,
    closed: bool,
    echo_ack: u64,
}

impl Screen {
    async fn pump_until(&mut self, what: &str, f: impl Fn(&Terminal, bool) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        while !f(&self.term, self.closed) {
            let ev = tokio::time::timeout_at(deadline, self.client.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}; screen: {:?}", self.term.text()));
            match ev {
                MoshEvent::Host(HostEvent::Bytes(b)) => {
                    self.term.feed(&b);
                }
                MoshEvent::Host(HostEvent::Resize { cols, rows }) => self.term.resize(cols, rows),
                MoshEvent::Host(HostEvent::EchoAck(n)) => self.echo_ack = self.echo_ack.max(n),
                MoshEvent::Stale(_) => {}
                MoshEvent::Closed => self.closed = true,
            }
        }
    }

    async fn wait_text(&mut self, needle: &str) {
        let n = needle.to_string();
        self.pump_until(needle, move |t, _| t.text().join("\n").contains(&n)).await;
    }
}

#[tokio::test]
async fn talks_to_real_mosh_server() {
    if std::process::Command::new("mosh-server").arg("--version").output().is_err() {
        eprintln!("mosh-server not installed; skipping");
        return;
    }
    let (port, key) = start_server("printf 'hello from mosh\\n'; stty -echo; cat").await.unwrap();
    let client = MoshClient::connect(format!("127.0.0.1:{port}").parse().unwrap(), &key, 60, 12).await.unwrap();
    let mut s = Screen { client, term: Terminal::new(60, 12, 100), closed: false, echo_ack: 0 };

    s.wait_text("hello from mosh").await;
    assert_eq!(s.term.snapshot().cols, 60, "server adopted our initial size");

    let state = s.client.send_keys(b"typed-through-ssp\r".to_vec()).unwrap();
    s.wait_text("typed-through-ssp").await;
    // Prediction relies on the server acknowledging our state numbers via EchoAck.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while s.echo_ack < state && tokio::time::Instant::now() < deadline {
        if let Ok(MoshEvent::Host(HostEvent::EchoAck(n))) = tokio::time::timeout(Duration::from_millis(200), s.client.recv()).await {
            s.echo_ack = s.echo_ack.max(n);
        }
    }
    assert!(s.echo_ack >= state, "echo ack {} never reached state {state}", s.echo_ack);

    s.client.resize(40, 10).unwrap();
    s.pump_until("resize", |t, _| t.snapshot().cols == 40).await;

    // Roam: new local socket/port mid-session; the server must follow.
    s.client.roam().unwrap();
    s.client.send_keys(b"after-roam\r".to_vec()).unwrap();
    s.wait_text("after-roam").await;

    // Idle for longer than the server's ~3 s keep-alive: no false "stale" alarm.
    let quiet_until = tokio::time::Instant::now() + Duration::from_secs(5);
    while let Ok(ev) = tokio::time::timeout_at(quiet_until, s.client.recv()).await {
        assert!(!matches!(ev, MoshEvent::Stale(Some(_))), "healthy idle session reported stale");
    }

    // EOF to cat -> shell exits -> server shuts the session down.
    s.client.send_keys(vec![0x04]).unwrap();
    s.pump_until("shutdown", |_, closed| closed).await;
}

/// What the shell printed just before it exited reaches the screen: mosh-server's shutdown
/// instruction carries the final diff (the app showed "[hc]" and lost the rest of hc's "t1 was
/// removed" note whenever the note and the exit shared that last datagram).
#[tokio::test]
async fn last_output_before_exit_is_shown() {
    if std::process::Command::new("mosh-server").arg("--version").output().is_err() {
        eprintln!("mosh-server not installed; skipping");
        return;
    }
    for round in 0..5 {
        let (port, key) = start_server_on("sleep 1.5; printf 'last words before exit\\n'", 1 + round).await.unwrap();
        let client = MoshClient::connect(format!("127.0.0.1:{port}").parse().unwrap(), &key, 60, 12).await.unwrap();
        let mut s = Screen { client, term: Terminal::new(60, 12, 100), closed: false, echo_ack: 0 };
        s.pump_until("shutdown", |_, closed| closed).await;
        let text = s.term.text().join("\n");
        assert!(text.contains("last words before exit"), "round {round}: the final output was lost: {text:?}");
    }
}
