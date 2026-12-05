//! donut-mosh against the real `mosh-server` through the chaos relay (skipped when mosh-server
//! isn't installed): issue #19's promise for every profile, end to end.
//!
//! The remote program echoes each line it reads (with tty echo off), and prints 200 numbered rows
//! for the line `burst`. Every test keeps a *model*: a local terminal fed exactly what that
//! program writes. The screen mosh delivers "converges" when it equals the model, text and cursor,
//! and stays equal. That one check catches lost typing, repeated keystrokes, garbage from a bad
//! packet and a diff applied to the wrong base.

use std::time::{Duration, Instant};

use donut_mosh::{parse_connect, HostEvent, MoshClient, MoshEvent};
use donut_term::Terminal;
use udp_chaos::{Profile, Relay};

const COLS: u16 = 60;
const ROWS: u16 = 12;

/// `stty -echo` first so nothing typed is echoed by the tty, only by the loop.
const PROGRAM: &str = r#"stty -echo; printf 'chaos ready\n'; while IFS= read -r l; do if [ "$l" = burst ]; then i=0; while [ $i -lt 200 ]; do printf 'row %03d of the burst\n' $i; i=$((i+1)); done; else printf '%s\n' "$l"; fi; done"#;

/// mosh's own "no contact" threshold in donut-mosh (client.rs STALE_AFTER).
const STALE_AFTER: Duration = Duration::from_millis(6500);

/// mosh-server is required: a missing one fails the test rather than passing it unrun, unless
/// DONUT_ALLOW_NO_MOSH=1 says skipping is intended (a machine that can't install mosh).
fn have_mosh() -> bool {
    if std::process::Command::new("mosh-server").arg("--version").output().is_ok() {
        return true;
    }
    assert!(
        std::env::var_os("DONUT_ALLOW_NO_MOSH").is_some(),
        "mosh-server is not installed: brew install mosh, or set DONUT_ALLOW_NO_MOSH=1 to skip the mosh tests"
    );
    eprintln!("mosh-server not installed; skipping (DONUT_ALLOW_NO_MOSH=1)");
    false
}

/// A mosh-server running [`PROGRAM`] behind a relay with `profile`; the client talks to the relay.
async fn session(profile: &str, seed: u64) -> (Relay, Screen) {
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", PROGRAM])
        .env("LANG", "en_US.UTF-8")
        // An orphaned server (a failed test) exits after 30 s without contact.
        .env("MOSH_SERVER_NETWORK_TMOUT", "30")
        .output()
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let info = parse_connect(&text).unwrap_or_else(|| panic!("no MOSH CONNECT in {text:?}"));
    let upstream = format!("127.0.0.1:{}", info.port).parse().unwrap();
    let relay = Relay::start("127.0.0.1:0".parse().unwrap(), upstream, Profile::parse(profile).unwrap(), seed).await.unwrap();
    let started = Instant::now();
    let client = MoshClient::connect(relay.addr(), &info.key, COLS, ROWS).await.unwrap();
    let mut model = Terminal::new(COLS, ROWS, 100);
    // mosh-server writes a newline of its own before the program starts.
    model.feed(b"\r\nchaos ready\r\n");
    let screen = Screen {
        client,
        term: Terminal::new(COLS, ROWS, 100),
        model,
        started,
        stale: false,
        stale_log: Vec::new(),
        echo_ack: 0,
        // State 1 is the initial window size MoshClient::connect sends.
        last_state: 1,
    };
    (relay, screen)
}

struct Screen {
    client: MoshClient,
    /// What mosh delivered.
    term: Terminal,
    /// What the program wrote, rendered locally.
    model: Terminal,
    /// When the relay started (its blackout windows count from here).
    started: Instant,
    /// The client currently reports no contact.
    stale: bool,
    /// Every Stale event: (time since `started`, raised?).
    stale_log: Vec<(Duration, bool)>,
    /// Highest EchoAck seen.
    echo_ack: u64,
    /// Newest client state number we created.
    last_state: u64,
}

impl Screen {
    fn on(&mut self, ev: MoshEvent, what: &str) {
        match ev {
            MoshEvent::Host(HostEvent::Bytes(b)) => {
                self.term.feed(&b);
            }
            MoshEvent::Host(HostEvent::Resize { cols, rows }) => self.term.resize(cols, rows),
            MoshEvent::Host(HostEvent::EchoAck(n)) => {
                assert!(n <= self.last_state, "server echo-acked state {n}, but we only created {}", self.last_state);
                self.echo_ack = self.echo_ack.max(n);
            }
            MoshEvent::Stale(s) => {
                self.stale = s.is_some();
                self.stale_log.push((self.started.elapsed(), self.stale));
            }
            MoshEvent::Closed => panic!("session closed while waiting for {what}; screen: {:?}", self.term.text()),
        }
    }

    async fn pump_until(&mut self, what: &str, within: Duration, f: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + within;
        while !f(self) {
            let ev = tokio::time::timeout_at(deadline, self.client.recv()).await.unwrap_or_else(|_| {
                panic!("timed out waiting for {what}\n  screen: {:?}\n  model:  {:?}", self.term.text(), self.model.text())
            });
            self.on(ev, what);
        }
    }

    /// Take every event for `d`.
    async fn pump_for(&mut self, d: Duration) {
        let end = tokio::time::Instant::now() + d;
        while let Ok(ev) = tokio::time::timeout_at(end, self.client.recv()).await {
            self.on(ev, "a quiet spell");
        }
    }

    fn matches_model(&self) -> bool {
        self.term.text() == self.model.text() && self.term.cursor() == self.model.cursor()
    }

    /// Wait until the screen equals the model, then check it stays equal for a moment: a late
    /// duplicate or a stray diff would change it again.
    async fn converge(&mut self, secs: u64) {
        self.pump_until("the screen to converge", Duration::from_secs(secs), Self::matches_model).await;
        self.pump_for(Duration::from_millis(300)).await;
        assert!(
            self.matches_model(),
            "screen drifted after converging\n  screen: {:?}\n  model:  {:?}",
            self.term.text(),
            self.model.text()
        );
    }

    /// Type `line` and Enter, one keystroke (one client state) per character when `per_key`.
    fn type_line(&mut self, line: &str, per_key: bool) -> u64 {
        let mut chunks: Vec<Vec<u8>> =
            if per_key { line.bytes().map(|b| vec![b]).collect() } else { vec![line.as_bytes().to_vec()] };
        chunks.push(b"\r".to_vec());
        for c in chunks {
            self.last_state = self.client.send_keys(c).unwrap();
        }
        if line == "burst" {
            for i in 0..200 {
                self.model.feed(format!("row {i:03} of the burst\r\n").as_bytes());
            }
        } else {
            self.model.feed(format!("{line}\r\n").as_bytes());
        }
        self.last_state
    }

    /// Times since the relay started at which "no contact" was raised.
    fn raised(&self) -> Vec<Duration> {
        self.stale_log.iter().filter(|(_, up)| *up).map(|(t, _)| *t).collect()
    }
}

fn sum(a: [u64; 2]) -> u64 {
    a[0] + a[1]
}

#[tokio::test]
async fn lossy_typing_arrives_and_screen_converges() {
    if !have_mosh() {
        return;
    }
    // Issue #19: 20-50 % drop both ways.
    let (relay, mut s) = session("lossy:up=0.5,down=0.2", 7).await;
    s.converge(20).await;
    for w in ["alpha", "bravo", "charlie", "delta"] {
        s.type_line(w, true);
        s.converge(20).await;
    }
    s.type_line("burst", false);
    s.type_line("after the burst", true);
    s.converge(25).await;
    let st = relay.stats();
    assert!(st.dropped[0] > 0 && st.dropped[1] > 0, "loss both ways: {st:?}");
}

#[tokio::test]
async fn reorder_dup_never_repeats_keystrokes_or_corrupts_the_screen() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("reorder-dup:reorder=0.5,dup=0.5,hold=80", 4).await;
    s.converge(10).await;
    // Fire many one-key states back to back so duplicates and swaps land mid-word.
    for w in ["one1", "two2", "three3", "four4", "five5", "six6", "seven7", "eight8"] {
        s.type_line(w, true);
    }
    s.converge(15).await;
    s.type_line("burst", false);
    s.converge(15).await;
    let st = relay.stats();
    assert!(st.duplicated[0] > 0 && st.duplicated[1] > 0, "duplicates both ways: {st:?}");
    assert!(st.reordered[0] > 0 && st.reordered[1] > 0, "reordering both ways: {st:?}");
}

#[tokio::test]
async fn latency_delivers_and_the_server_confirms_typing() {
    if !have_mosh() {
        return;
    }
    let (_relay, mut s) = session("latency:min=300,max=800", 2).await;
    s.converge(15).await;
    for w in ["slowpoke", "tortoise"] {
        let t = Instant::now();
        let state = s.type_line(w, true);
        // Local echo prediction is confirmed by the server's EchoAck for the typed states
        // (donut-ffi's chaos test checks the overlay itself).
        s.pump_until("the echo ack for our typing", Duration::from_secs(15), move |s| s.echo_ack >= state).await;
        let confirmed = t.elapsed();
        // The ack confirms a screen that already shows the echo (the app's prediction is
        // checked against the screen the moment the ack arrives).
        assert!(s.term.text().iter().any(|l| l == w), "echo ack for {w} arrived before its echo: {:?}", s.term.text());
        assert!(confirmed >= Duration::from_millis(600), "{w} confirmed after {confirmed:?}: two 300 ms legs at least");
        s.converge(15).await;
    }
    assert!(s.raised().is_empty(), "300-800 ms latency is not an outage: {:?}", s.stale_log);
}

#[tokio::test]
async fn blackout_raises_no_contact_then_clears_and_resumes() {
    if !have_mosh() {
        return;
    }
    // Issue #19: 10 s of 100 % loss. It starts 5 s in: the two converges below are bounded at
    // 2.3 s each, so 'before' has either arrived ahead of the blackout or failed as itself (a
    // cold mosh-server or a loaded box must not push it into the dark).
    let (relay, mut s) = session("blackout:after=5000,for=10000", 1).await;
    let (dark, light) = (Duration::from_millis(5000), Duration::from_millis(15_000));
    s.converge(2).await;
    s.type_line("before", true);
    s.converge(2).await;
    assert!(s.started.elapsed() < dark, "'before' converged at {:?}, inside the blackout", s.started.elapsed());
    s.pump_until("no contact", Duration::from_secs(15), |s| s.stale).await;
    let first = s.raised()[0];
    // The server's last heartbeat before the outage can be up to 3 s old when it starts.
    assert!(first >= dark + STALE_AFTER - Duration::from_secs(3), "raised too early, at {first:?}: {:?}", s.stale_log);
    assert!(first <= dark + STALE_AFTER + Duration::from_secs(2), "raised late, at {first:?}");
    // Typed during the outage: it must arrive once contact is back.
    s.type_line("typed in the dark", true);
    s.pump_until("contact again", Duration::from_secs(15), |s| !s.stale).await;
    let cleared = s.stale_log.last().unwrap().0;
    assert!(cleared >= light, "cleared at {cleared:?}, inside the blackout");
    assert!(cleared <= light + Duration::from_secs(5), "cleared late, at {cleared:?}");
    s.type_line("resumed", true);
    s.converge(10).await;
    assert!(sum(relay.stats().dropped) > 0);
}

#[tokio::test]
async fn replayed_packets_do_not_suppress_no_contact() {
    if !have_mosh() {
        return;
    }
    // The same blackout, but authentic old server packets are re-sent to the client every 100 ms.
    let (relay, mut s) = session("replay:after=2000,for=10000,interval=100", 1).await;
    let (dark, light) = (Duration::from_millis(2000), Duration::from_millis(12_000));
    s.converge(2).await;
    s.type_line("captured", true);
    s.converge(2).await;
    s.pump_until("no contact despite replays", Duration::from_secs(15), |s| s.stale).await;
    let first = s.raised()[0];
    assert!(first <= dark + STALE_AFTER + Duration::from_secs(2), "replays delayed no-contact to {first:?}");
    // It stays raised for the rest of the window: no replay clears it.
    s.pump_for(light.saturating_sub(s.started.elapsed())).await;
    let cleared_early: Vec<_> = s.stale_log.iter().filter(|(t, up)| !up && *t < light).collect();
    assert!(cleared_early.is_empty(), "a replayed packet cleared no-contact: {:?}", s.stale_log);
    let replayed = relay.stats().replayed;
    assert!(replayed > 50, "only {replayed} replays reached the client");
    s.pump_until("contact again", Duration::from_secs(10), |s| !s.stale).await;
    let cleared = s.stale_log.last().unwrap().0;
    assert!(cleared >= light, "cleared at {cleared:?}, inside the blackout");
    // Replayed diffs left no mark on the screen.
    s.type_line("resumed", true);
    s.converge(10).await;
}

#[tokio::test]
async fn corrupt_packets_are_rejected_and_the_session_continues() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("corrupt:rate=0.3,bits=4", 5).await;
    s.converge(15).await;
    for w in ["intact1", "intact2", "intact3"] {
        s.type_line(w, true);
    }
    s.type_line("burst", false);
    s.converge(20).await;
    let st = relay.stats();
    assert!(st.corrupted[0] > 0 && st.corrupted[1] > 0, "corruption both ways: {st:?}");
}

#[tokio::test]
async fn every_corrupted_server_packet_is_rejected() {
    if !have_mosh() {
        return;
    }
    // One flipped bit in every server -> client packet (client -> server untouched, so the
    // server is live and talking): nothing may be accepted, so nothing reaches the screen and
    // the client never thinks it heard the server.
    let (relay, mut s) = session("corrupt:up=0,down=1,bits=1", 3).await;
    s.pump_until("no contact", Duration::from_secs(12), |s| s.stale).await;
    s.type_line("typed into the void", true);
    s.pump_for(Duration::from_secs(2)).await;
    assert!(s.stale, "a corrupted packet counted as contact: {:?}", s.stale_log);
    assert_eq!(s.stale_log.iter().filter(|(_, up)| !up).count(), 0, "contact was reported: {:?}", s.stale_log);
    assert!(s.term.text().iter().all(|l| l.is_empty()), "a corrupted packet reached the screen: {:?}", s.term.text());
    assert_eq!(s.echo_ack, 0, "a corrupted packet's echo ack was believed");
    let st = relay.stats();
    assert!(st.received[1] > 5 && st.corrupted[1] == st.received[1] && st.corrupted[0] == 0, "{st:?}");
}

#[tokio::test]
async fn nat_rebind_server_follows() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("nat-rebind:every=1000", 1).await;
    s.converge(10).await;
    for w in ["hop1", "hop2", "hop3", "hop4"] {
        // Only type once the relay has moved to a new source port: the echo can only reach us if
        // mosh-server sends to that new port.
        let before = relay.stats().rebinds;
        let deadline = Instant::now() + Duration::from_secs(5);
        while relay.stats().rebinds == before {
            assert!(Instant::now() < deadline, "the relay stopped rebinding");
            s.pump_for(Duration::from_millis(50)).await;
        }
        s.type_line(w, true);
        // Well inside the client's own 12 s auto-roam: this is the server following, not us.
        s.converge(4).await;
    }
    let ports = relay.source_ports();
    let mut uniq = ports.clone();
    uniq.sort();
    uniq.dedup();
    assert!(uniq.len() >= 5, "ports {ports:?}");
    assert!(s.raised().is_empty(), "a rebind looked like an outage: {:?}", s.stale_log);
}

#[tokio::test]
async fn clean_baseline_converges() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("clean", 1).await;
    s.converge(5).await;
    s.type_line("plain", true);
    s.type_line("burst", false);
    s.converge(5).await;
    let st = relay.stats();
    assert_eq!(st.dropped, [0, 0]);
    assert_eq!(st.received, st.sent);
}

/// The server is killed outright (its host rebooted): no shutdown handshake, and on loopback the
/// client's next datagram gets ICMP port unreachable, so `recv` fails at once instead of waiting.
/// The client must still say "no contact" within mosh's threshold, and keep saying it.
#[tokio::test]
async fn killed_server_raises_no_contact() {
    if !have_mosh() {
        return;
    }
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", PROGRAM])
        .env("LANG", "en_US.UTF-8")
        .env("MOSH_SERVER_NETWORK_TMOUT", "30")
        .output()
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let info = parse_connect(&text).unwrap_or_else(|| panic!("no MOSH CONNECT in {text:?}"));
    // "[mosh-server detached, pid = N]": the server this test started.
    let pid: i32 = text.split("pid = ").nth(1).and_then(|r| r.split(']').next()).and_then(|p| p.trim().parse().ok())
        .unwrap_or_else(|| panic!("no server pid in {text:?}"));
    let server = format!("127.0.0.1:{}", info.port).parse().unwrap();
    let client = MoshClient::connect(server, &info.key, COLS, ROWS).await.unwrap();
    // Hear from it first.
    let first = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::time::timeout_at(first, client.recv()).await {
            Ok(MoshEvent::Host(HostEvent::Bytes(_))) => break,
            Ok(MoshEvent::Closed) => panic!("closed before the server answered"),
            Ok(_) => {}
            Err(_) => panic!("the server never answered"),
        }
    }
    std::process::Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
    let killed = Instant::now();
    let deadline = tokio::time::Instant::now() + STALE_AFTER + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, client.recv()).await {
            Ok(MoshEvent::Stale(Some(_))) => break,
            Ok(MoshEvent::Closed) => panic!("the session closed instead of reporting no contact"),
            Ok(_) => {}
            Err(_) => panic!("no \"no contact\" {:?} after the server was killed", killed.elapsed()),
        }
    }
    // Still no contact a few seconds on (a socket error must not reset the silence clock).
    let later = tokio::time::Instant::now() + Duration::from_secs(4);
    let mut last = None;
    while let Ok(ev) = tokio::time::timeout_at(later, client.recv()).await {
        if let MoshEvent::Stale(s) = ev {
            last = Some(s.is_some());
        }
    }
    assert_ne!(last, Some(false), "no contact cleared although the server is dead");
}
