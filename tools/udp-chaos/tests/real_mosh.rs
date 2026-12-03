//! donut-mosh against the real `mosh-server` through the chaos relay (skipped when mosh-server
//! isn't installed). Each profile's promise from issue #19, end to end.

use std::time::Duration;

use donut_mosh::{parse_connect, HostEvent, MoshClient, MoshEvent};
use donut_term::Terminal;
use udp_chaos::{Profile, Relay};

fn have_mosh() -> bool {
    let ok = std::process::Command::new("mosh-server").arg("--version").output().is_ok();
    if !ok {
        eprintln!("mosh-server not installed; skipping");
    }
    ok
}

/// A mosh-server running `cat` behind a relay with `profile`; the client talks to the relay.
async fn session(profile: &str, seed: u64) -> (Relay, Screen) {
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", "printf 'chaos ready\\n'; stty -echo; cat"])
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
    let client = MoshClient::connect(relay.addr(), &info.key, 60, 12).await.unwrap();
    (relay, Screen { client, term: Terminal::new(60, 12, 100), stale: false, ever_stale: false })
}

struct Screen {
    client: MoshClient,
    term: Terminal,
    /// The client currently reports no contact.
    stale: bool,
    ever_stale: bool,
}

impl Screen {
    async fn pump_until(&mut self, what: &str, secs: u64, f: impl Fn(&Self) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        while !f(self) {
            let ev = tokio::time::timeout_at(deadline, self.client.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}; screen: {:?}", self.term.text()));
            match ev {
                MoshEvent::Host(HostEvent::Bytes(b)) => {
                    self.term.feed(&b);
                }
                MoshEvent::Host(HostEvent::Resize { cols, rows }) => self.term.resize(cols, rows),
                MoshEvent::Host(_) => {}
                MoshEvent::Stale(s) => {
                    self.stale = s.is_some();
                    self.ever_stale |= self.stale;
                }
                MoshEvent::Closed => panic!("session closed while waiting for {what}"),
            }
        }
    }

    fn has(&self, needle: &str) -> bool {
        self.term.text().join("\n").contains(needle)
    }

    async fn wait_text(&mut self, needle: &str, secs: u64) {
        let n = needle.to_string();
        self.pump_until(needle, secs, move |s| s.has(&n)).await;
    }

    /// Type `word` and wait for cat to echo it back exactly once.
    async fn round_trip(&mut self, word: &str, secs: u64) {
        self.client.send_keys(format!("{word}\r").into_bytes()).unwrap();
        self.wait_text(word, secs).await;
        let n = self.term.text().join("\n").matches(word).count();
        assert_eq!(n, 1, "{word} shown {n} times: {:?}", self.term.text());
    }
}

#[tokio::test]
async fn lossy_typing_arrives_and_screen_converges() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("lossy:rate=0.3", 7).await;
    s.wait_text("chaos ready", 15).await;
    for w in ["alpha", "bravo", "charlie"] {
        s.round_trip(w, 15).await;
    }
    assert!(relay.stats().dropped.iter().sum::<u64>() > 0, "nothing was dropped: {:?}", relay.stats());
}

#[tokio::test]
async fn reorder_dup_never_repeats_keystrokes() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("reorder-dup:reorder=0.5,dup=0.3", 4).await;
    s.wait_text("chaos ready", 10).await;
    for w in ["one1", "two2", "three3", "four4", "five5", "six6"] {
        s.round_trip(w, 10).await;
    }
    let st = relay.stats();
    assert!(st.duplicated.iter().sum::<u64>() > 0 && st.reordered.iter().sum::<u64>() > 0, "{st:?}");
}

#[tokio::test]
async fn corrupt_packets_are_rejected_and_the_session_continues() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("corrupt:rate=0.3,bits=4", 5).await;
    s.wait_text("chaos ready", 15).await;
    for w in ["intact1", "intact2"] {
        s.round_trip(w, 15).await;
    }
    assert!(relay.stats().corrupted.iter().sum::<u64>() > 0);
}

#[tokio::test]
async fn nat_rebind_server_follows() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("nat-rebind:every=700", 1).await;
    s.wait_text("chaos ready", 10).await;
    for w in ["hop1", "hop2", "hop3"] {
        s.round_trip(w, 10).await;
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    assert!(relay.source_ports().len() >= 3, "ports {:?}", relay.source_ports());
}

#[tokio::test]
async fn blackout_reports_no_contact_then_resumes() {
    if !have_mosh() {
        return;
    }
    let (_relay, mut s) = session("blackout:after=1500,for=9000", 1).await;
    s.wait_text("chaos ready", 10).await;
    s.pump_until("no contact", 15, |s| s.stale).await;
    s.pump_until("contact again", 15, |s| !s.stale).await;
    s.round_trip("resumed", 10).await;
}

#[tokio::test]
async fn replayed_packets_do_not_hide_a_blackout() {
    if !have_mosh() {
        return;
    }
    let (relay, mut s) = session("replay:after=1500,for=9000,interval=100", 1).await;
    s.wait_text("chaos ready", 10).await;
    s.pump_until("no contact despite replays", 15, |s| s.stale).await;
    assert!(relay.stats().replayed > 10, "{:?}", relay.stats());
    s.pump_until("contact again", 15, |s| !s.stale).await;
    s.round_trip("resumed", 10).await;
}

#[tokio::test]
async fn latency_still_delivers() {
    if !have_mosh() {
        return;
    }
    let (_relay, mut s) = session("latency:min=300,max=800", 2).await;
    s.wait_text("chaos ready", 15).await;
    let t = std::time::Instant::now();
    s.round_trip("slowpoke", 15).await;
    assert!(t.elapsed() >= Duration::from_millis(600), "round trip took only {:?}", t.elapsed());
}
