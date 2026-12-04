//! The app's mosh terminal session ([`TerminalSession::start_mosh`]: emulator, local echo
//! prediction, the "no contact" callback) against a real `mosh-server` behind the udp-chaos relay
//! (issue #19). Skipped when mosh-server isn't installed.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use udp_chaos::{Profile, Relay};

use super::{TerminalObserver, TerminalSession, RUNTIME};

#[derive(Default)]
struct Obs {
    /// Every on_connection call: (time since the relay started, stale seconds).
    connection: Mutex<Vec<(Duration, Option<u32>)>>,
    started: Mutex<Option<Instant>>,
    exited: Mutex<bool>,
}

impl TerminalObserver for Obs {
    fn on_update(&self) {}
    fn on_title(&self, _title: String) {}
    fn on_bell(&self) {}
    fn on_exit(&self, _exit_status: Option<u32>) {
        *self.exited.lock().unwrap() = true;
    }
    fn on_connection(&self, stale_seconds: Option<u32>) {
        let t = self.started.lock().unwrap().map(|s| s.elapsed()).unwrap_or_default();
        self.connection.lock().unwrap().push((t, stale_seconds));
    }
}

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

/// A mosh-server running `program`, a relay with `profile` in front of it, and the app's session
/// talking to the relay.
async fn session(program: &str, profile: &str) -> (Relay, Arc<TerminalSession>, Arc<Obs>) {
    let out = std::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", program])
        .env("LANG", "en_US.UTF-8")
        .env("MOSH_SERVER_NETWORK_TMOUT", "30")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let info = donut_mosh::parse_connect(&text).unwrap_or_else(|| panic!("no MOSH CONNECT in {text:?}"));
    let upstream = format!("127.0.0.1:{}", info.port).parse().unwrap();
    let relay = Relay::start("127.0.0.1:0".parse().unwrap(), upstream, Profile::parse(profile).unwrap(), 2).await.unwrap();
    let obs = Arc::new(Obs::default());
    *obs.started.lock().unwrap() = Some(Instant::now());
    let client = donut_mosh::MoshClient::connect(relay.addr(), &info.key, 60, 12).await.unwrap();
    let s = TerminalSession::start_mosh(Arc::new(client), 60, 12, obs.clone());
    (relay, s, obs)
}

async fn wait_until(what: &str, within: Duration, s: &TerminalSession, f: impl Fn() -> bool) {
    let end = Instant::now() + within;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}; screen: {:?}, predictor (pending, confirmed) {:?}", s.text(), s.predictor.lock().unwrap().state());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn row_text(s: &TerminalSession, row: u16) -> String {
    s.text().get(row as usize).cloned().unwrap_or_default()
}

#[test]
fn prediction_shows_at_once_and_is_confirmed_under_latency() {
    if !have_mosh() {
        return;
    }
    RUNTIME.block_on(async {
        // tty echo on: the server's echo of what we type is what confirms a prediction.
        let (_relay, s, _obs) = session("printf 'ready\\n'; exec cat", "latency:min=300,max=600").await;
        wait_until("the program", Duration::from_secs(10), &s, || s.text().iter().any(|l| l == "ready")).await;
        let (row, col) = s.term.lock().unwrap().cursor();
        let pred = || s.predictor.lock().unwrap().state();

        // A new epoch is tentative: the first key is confirmed by the server before any
        // prediction is shown.
        s.send(b"a".to_vec()).unwrap();
        assert!(s.snapshot().predictions.is_empty(), "first epoch shown before any confirmation");
        wait_until("the first prediction to be confirmed", Duration::from_secs(5), &s, || pred() == (0, true)).await;
        assert_eq!(row_text(&s, row), "a");

        // Now typing shows at once, ahead of the server...
        let typed = Instant::now();
        s.send(b"bcd".to_vec()).unwrap();
        let snap = s.snapshot();
        let cells: Vec<(u16, u16, String)> = snap.predictions.iter().map(|p| (p.row, p.col, p.text.clone())).collect();
        let want: Vec<(u16, u16, String)> = "bcd".chars().enumerate().map(|(i, c)| (row, col + 1 + i as u16, c.to_string())).collect();
        assert_eq!(cells, want, "typed keys are drawn locally at the cursor");
        assert_eq!((snap.cursor_row, snap.cursor_col), (row, col + 4), "the cursor follows the prediction");
        assert_eq!(row_text(&s, row), "a", "the server can't have echoed yet (300 ms each way)");

        // ...and the server's echo plus echo ack confirm every predicted cell, not reset it.
        wait_until("the predictions to be confirmed", Duration::from_secs(5), &s, || pred() == (0, true)).await;
        let took = typed.elapsed();
        assert!(took >= Duration::from_millis(600), "confirmed after only {took:?}");
        assert_eq!(row_text(&s, row), "abcd");
        assert!(s.snapshot().predictions.is_empty());

        // The epoch stays confirmed: the next key shows at once too.
        s.send(b"e".to_vec()).unwrap();
        assert_eq!(s.snapshot().predictions.len(), 1, "a confirmed epoch keeps predicting");
        wait_until("the last prediction", Duration::from_secs(5), &s, || pred() == (0, true)).await;
        assert_eq!(row_text(&s, row), "abcde");
    });
}

#[test]
fn no_contact_banner_survives_replays_then_clears() {
    if !have_mosh() {
        return;
    }
    RUNTIME.block_on(async {
        // Old authentic server packets are re-sent to the app every 100 ms during the outage.
        let (relay, s, obs) =
            session("printf 'ready\\n'; stty -echo; exec cat", "replay:after=1500,for=9000,interval=100").await;
        let light = Duration::from_millis(10_500);
        wait_until("the program", Duration::from_secs(5), &s, || s.text().iter().any(|l| l == "ready")).await;
        let calls = || obs.connection.lock().unwrap().clone();
        wait_until("the no-contact banner", Duration::from_secs(12), &s, || calls().iter().any(|(_, st)| st.is_some())).await;
        let (raised_at, secs) = calls().into_iter().find(|(_, st)| st.is_some()).unwrap();
        assert!(secs.unwrap() >= 6, "banner raised after {secs:?} s of silence");
        assert!(raised_at < light, "raised only at {raised_at:?}");
        wait_until("the banner to clear", Duration::from_secs(20), &s, || calls().last().is_some_and(|(_, st)| st.is_none())).await;
        let log = calls();
        let early: Vec<_> = log.iter().filter(|(t, st)| st.is_none() && *t < light).collect();
        assert!(early.is_empty(), "a replayed packet cleared the banner: {log:?}");
        assert!(relay.stats().replayed > 30, "{:?}", relay.stats());
        s.send(b"back again\r".to_vec()).unwrap();
        wait_until("typing after the outage", Duration::from_secs(10), &s, || s.text().iter().any(|l| l == "back again")).await;
        assert!(!*obs.exited.lock().unwrap());
    });
}
