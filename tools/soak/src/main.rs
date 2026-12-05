//! donut-soak: the core half of the overnight soak (#28). It opens `--tabs` real `mosh-server`
//! sessions running the `soak` scenario's streaming shell, each behind its own udp-chaos relay,
//! and drives them with the app's own mosh client and terminal emulator for `--seconds`.
//! Every tab must keep streaming (its `soak NNNNNN` counter keeps rising) and keep echoing what
//! is typed. `scripts/soak.sh --core` runs it and records this process's memory and CPU.
//!
//! ```text
//! donut-soak [--tabs 8] [--seconds 60] [--chaos lossy:rate=0.1] [--seed 1] [--interval 10]
//!            [--stall 120] [--scenario soak]
//! ```
//! Prints `ready pid <pid>` once every tab streams, one `tick …` line per interval, and a final
//! `result ok|FAIL …` line; exits 1 when a tab stalled, closed, stopped echoing, could not be
//! typed into, or never echoed at all.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use donut_mosh::{parse_connect, HostEvent, MoshClient, MoshEvent};
use donut_term::Terminal;
use udp_chaos::{Profile, Relay};

const COLS: u16 = 100;
const ROWS: u16 = 60;

struct Args {
    tabs: usize,
    seconds: u64,
    chaos: String,
    seed: u64,
    interval: u64,
    stall: u64,
    scenario: String,
}

fn args() -> Args {
    let mut a = Args { tabs: 8, seconds: 60, chaos: "lossy:rate=0.1".into(), seed: 1, interval: 10, stall: 120, scenario: "soak".into() };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let (k, inline) = match k.split_once('=') {
            Some((k, v)) => (k.to_owned(), Some(v.to_owned())),
            None => (k, None),
        };
        let mut v = || inline.clone().or_else(|| it.next()).unwrap_or_else(|| die(&format!("{k} needs a value")));
        let num = |s: String| s.parse::<u64>().unwrap_or_else(|_| die(&format!("{k}: not a number: {s}")));
        match k.as_str() {
            "--tabs" => a.tabs = num(v()) as usize,
            "--seconds" => a.seconds = num(v()),
            "--chaos" => a.chaos = v(),
            "--seed" => a.seed = num(v()),
            "--interval" => a.interval = num(v()).max(1),
            "--stall" => a.stall = num(v()).max(5),
            "--scenario" => a.scenario = v(),
            "-h" | "--help" => {
                println!("donut-soak [--tabs N] [--seconds S] [--chaos PROFILE] [--seed N] [--interval S] [--stall S] [--scenario NAME]");
                std::process::exit(0);
            }
            _ => die(&format!("unknown flag {k}")),
        }
    }
    if a.tabs == 0 {
        die("--tabs must be at least 1");
    }
    a
}

fn die(msg: &str) -> ! {
    eprintln!("donut-soak: {msg}");
    std::process::exit(2)
}

/// What a tab has seen, shared between its pump task and the reporter.
#[derive(Default)]
struct TabStats {
    /// Highest `soak NNNNNN` counter on screen so far.
    counter: Option<u64>,
    last_progress: Option<Instant>,
    bytes: u64,
    stale_events: u64,
    stale: bool,
    closed: bool,
    /// The word typed last and whether its echo showed.
    ping: Option<(String, Instant)>,
    pings_sent: u64,
    pings_echoed: u64,
    last_echo: Option<Instant>,
}

fn max_counter(lines: &[String]) -> Option<u64> {
    lines
        .iter()
        .filter_map(|l| l.trim().strip_prefix("soak ")?.split_whitespace().next()?.parse::<u64>().ok())
        .max()
}

struct Tab {
    client: Arc<MoshClient>,
    relay: Relay,
    stats: Arc<Mutex<TabStats>>,
    server_pid: Option<u32>,
}

async fn open_tab(i: usize, shell: &str, profile: &Profile, seed: u64, dir: &std::path::Path) -> Tab {
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", shell])
        .env("LANG", "en_US.UTF-8")
        // An orphaned server (a killed soak) exits after a minute without contact.
        .env("MOSH_SERVER_NETWORK_TMOUT", "60")
        .current_dir(dir)
        .output()
        .await
        .unwrap_or_else(|e| die(&format!("mosh-server: {e} (brew install mosh)")));
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let info = parse_connect(&text).unwrap_or_else(|| die(&format!("tab {i}: no MOSH CONNECT in {text:?}")));
    let server_pid = text.split("detached, pid = ").nth(1).and_then(|s| s.trim_end_matches(|c: char| !c.is_ascii_digit()).split(']').next()?.trim().parse().ok());
    let upstream = format!("127.0.0.1:{}", info.port).parse().unwrap();
    let relay = Relay::start("127.0.0.1:0".parse().unwrap(), upstream, profile.clone(), seed.wrapping_add(i as u64)).await.unwrap();
    let client = Arc::new(MoshClient::connect(relay.addr(), &info.key, COLS, ROWS).await.unwrap_or_else(|e| die(&format!("tab {i}: {e}"))));
    let stats = Arc::new(Mutex::new(TabStats::default()));
    let (c, s) = (client.clone(), stats.clone());
    tokio::spawn(async move {
        let mut term = Terminal::new(COLS, ROWS, 200);
        loop {
            match c.recv().await {
                MoshEvent::Host(HostEvent::Bytes(b)) => {
                    term.feed(&b);
                    let lines = term.text();
                    let mut st = s.lock().unwrap();
                    st.bytes += b.len() as u64;
                    if let Some(n) = max_counter(&lines) {
                        if st.counter.is_none_or(|old| n > old) {
                            st.counter = Some(n);
                            st.last_progress = Some(Instant::now());
                        }
                    }
                    if let Some((word, _)) = st.ping.clone() {
                        if lines.iter().any(|l| l.contains(&word)) {
                            st.ping = None;
                            st.pings_echoed += 1;
                            st.last_echo = Some(Instant::now());
                        }
                    }
                }
                MoshEvent::Host(HostEvent::Resize { cols, rows }) => term.resize(cols, rows),
                MoshEvent::Host(_) => {}
                MoshEvent::Stale(s2) => {
                    let mut st = s.lock().unwrap();
                    st.stale = s2.is_some();
                    st.stale_events += u64::from(st.stale);
                }
                MoshEvent::Closed => {
                    s.lock().unwrap().closed = true;
                    return;
                }
            }
        }
    });
    Tab { client, relay, stats, server_pid }
}

#[tokio::main]
async fn main() {
    let a = args();
    let profile = Profile::parse(&a.chaos).unwrap_or_else(|e| die(&format!("--chaos: {e}")));
    let dir = std::env::temp_dir().join(format!("donut-soak-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sc = donut_testsshd::scenario::load(&a.scenario, &dir).unwrap_or_else(|e| die(&e.to_string()));
    let shell = sc.mosh.shell.clone().unwrap_or_else(|| die(&format!("scenario {} has no mosh.shell", a.scenario)));

    let mut tabs = Vec::new();
    for i in 0..a.tabs {
        tabs.push(open_tab(i, &shell, &profile, a.seed, &dir).await);
    }
    // Every tab streams before the clock starts.
    let warm = Instant::now();
    while tabs.iter().any(|t| t.stats.lock().unwrap().counter.is_none()) {
        if warm.elapsed() > Duration::from_secs(60) {
            finish(&tabs, &a, &dir, warm.elapsed(), Some("a tab never started streaming".into())).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("ready pid {} tabs {} chaos {} seed {}", std::process::id(), a.tabs, a.chaos, a.seed);

    let start = Instant::now();
    let end = start + Duration::from_secs(a.seconds);
    let stall = Duration::from_secs(a.stall);
    let mut tick = start;
    let mut k = 0u64;
    let mut failure = None;
    while Instant::now() < end && failure.is_none() {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let now = Instant::now();
        // Type into every tab every interval; the shell's `cat` echoes it among the stream.
        if now >= tick {
            k += 1;
            for (i, t) in tabs.iter().enumerate() {
                let word = format!("ping{i}x{k}z");
                let mut st = t.stats.lock().unwrap();
                if st.ping.is_none() {
                    // Typing that can't be sent is a failure, not a ping skipped.
                    match t.client.send_keys(format!("{word}\r").into_bytes()) {
                        Ok(_) => {
                            st.ping = Some((word, now));
                            st.pings_sent += 1;
                        }
                        Err(e) => failure = Some(format!("tab {i}: typing {word} failed: {e}")),
                    }
                }
            }
            report(&tabs, start.elapsed());
            tick = now + Duration::from_secs(a.interval);
        }
        for (i, t) in tabs.iter().enumerate() {
            let st = t.stats.lock().unwrap();
            if st.closed {
                failure = Some(format!("tab {i} closed"));
            } else if st.last_progress.is_some_and(|p| now.duration_since(p) > stall) {
                failure = Some(format!("tab {i} stopped streaming at soak {:?} ({}s ago)", st.counter, now.duration_since(st.last_progress.unwrap()).as_secs()));
            } else if let Some((w, at)) = &st.ping {
                if now.duration_since(*at) > stall {
                    failure = Some(format!("tab {i}: typed {w} never echoed in {}s", stall.as_secs()));
                }
            }
        }
    }
    finish(&tabs, &a, &dir, start.elapsed(), failure).await;
}

fn report(tabs: &[Tab], elapsed: Duration) {
    let mut line = format!("tick {:>7}s", elapsed.as_secs());
    let (mut bytes, mut echoed, mut sent, mut stale) = (0, 0, 0, 0);
    for t in tabs {
        let st = t.stats.lock().unwrap();
        bytes += st.bytes;
        echoed += st.pings_echoed;
        sent += st.pings_sent;
        stale += u64::from(st.stale);
    }
    let counters: Vec<String> = tabs.iter().map(|t| t.stats.lock().unwrap().counter.map_or("-".into(), |c| c.to_string())).collect();
    let dropped: u64 = tabs.iter().map(|t| t.relay.stats().dropped.iter().sum::<u64>()).sum();
    line += &format!(" bytes {bytes} echoed {echoed}/{sent} stale_now {stale} relay_dropped {dropped} counters {}", counters.join(","));
    println!("{line}");
}

async fn finish(tabs: &[Tab], a: &Args, dir: &std::path::Path, elapsed: Duration, failure: Option<String>) -> ! {
    report(tabs, elapsed);
    // soak-report.py: this process vanishing after this line is the run ending, not a crash.
    println!("alive_at_end {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    for t in tabs {
        t.client.close();
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    // The servers this run started (and only those): a closed session normally ends them.
    for t in tabs {
        if let Some(pid) = t.server_pid {
            let _ = std::process::Command::new("kill").arg(pid.to_string()).stderr(std::process::Stdio::null()).status();
        }
    }
    let _ = std::fs::remove_dir_all(dir);
    let stale: u64 = tabs.iter().map(|t| t.stats.lock().unwrap().stale_events).sum();
    let echoed: u64 = tabs.iter().map(|t| t.stats.lock().unwrap().pings_echoed).sum();
    // Every tab must have echoed at least once: a run where no typing was ever checked is no pass.
    let failure = failure.or_else(|| {
        tabs.iter().position(|t| t.stats.lock().unwrap().pings_echoed == 0).map(|i| format!("tab {i} never echoed what was typed"))
    });
    match failure {
        None => {
            println!("result ok tabs {} seconds {} chaos {} echoed {echoed} stale_events {stale}", a.tabs, a.seconds, a.chaos);
            std::process::exit(0)
        }
        Some(why) => {
            println!("result FAIL {why}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_counter_off_the_screen() {
        let lines = vec!["donut soak".into(), "soak 000041 10:00:00".into(), "soak 000042 10:00:00".into(), "ping0x1z".into()];
        assert_eq!(max_counter(&lines), Some(42));
        assert_eq!(max_counter(&["soaked 9".into()]), None);
    }
}
