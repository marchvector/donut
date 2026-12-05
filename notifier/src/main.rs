//! donut-notifier daemon. Config: ~/.config/donut/notifier.toml; devices: devices.json beside it.
//! Relay mode (`[relay]`) also keeps relay.key and relay-routes.json there.
//! Usage: donut-notifier            (run; launchd keeps it alive)
//!        donut-notifier --test     (send one test push to every device and exit)
//!        donut-notifier --dry-run  (watch hc and print what would be pushed; needs no config)

use std::time::{Duration, Instant};

use donut_notifier::apns::{payload, Apns};
use donut_notifier::fcm::Fcm;
use donut_notifier::config::{config_dir, Config};
use donut_notifier::relay::Relay;
use donut_notifier::{push, Senders};
use donut_notifier::watch::{Alert, Watcher};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--dry-run") {
        // One watcher across reconnects, like the daemon: a gap's re-subscribe still reports an
        // agent that became blocked during the gap, and the quiet period outlives a reconnect.
        let mut watcher = Watcher::new(Duration::from_secs(60));
        let mut primed = false;
        loop {
            if let Err(e) = dry_run(&mut watcher, &mut primed).await {
                eprintln!("donut-notifier: {e}");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            watcher.resubscribing();
        }
    }
    let dir = config_dir();
    let cfg_text = std::fs::read_to_string(dir.join("notifier.toml")).unwrap_or_else(|e| {
        eprintln!("donut-notifier: can't read {}: {e}", dir.join("notifier.toml").display());
        std::process::exit(2);
    });
    let cfg = Config::parse(&cfg_text).unwrap_or_else(|e| {
        eprintln!("donut-notifier: bad notifier.toml: {e}");
        std::process::exit(2);
    });
    if cfg.relay.is_none() && cfg.apns.is_none() && cfg.fcm.is_none() {
        eprintln!("donut-notifier: no [relay], [apns] or [fcm] section; nothing to push to");
        std::process::exit(2);
    }
    let mut senders = if let Some(rc) = &cfg.relay {
        if cfg.apns.is_some() || cfg.fcm.is_some() {
            eprintln!("donut-notifier: [relay] is set, so [apns] and [fcm] are ignored");
        }
        let relay = Relay::new(rc, &dir).unwrap_or_else(|e| fail(e));
        eprintln!("donut-notifier: relay mode, notifier id {}", relay.notifier_id());
        Senders { relay: Some(relay), apns: None, fcm: None }
    } else {
        let apns = cfg.apns.as_ref().map(|c| Apns::new(c).unwrap_or_else(|e| fail(e.to_string())));
        let fcm = cfg.fcm.as_ref().map(|c| Fcm::new(c).unwrap_or_else(|e| fail(e.to_string())));
        Senders { relay: None, apns, fcm }
    };
    let devices_path = dir.join("devices.json");

    if std::env::args().any(|a| a == "--test") {
        let alert = Alert { address: "t0".into(), name: "donut".into(), kind: None, blocked_now: 0 };
        let sent = push(&mut senders, &devices_path, &alert, cfg.private()).await;
        println!("test push sent to {sent} device(s)");
        return;
    }

    let mut backoff = Duration::from_secs(1);
    // One watcher for the daemon's lifetime: a reconnect diffs against what we already knew.
    let mut watcher = Watcher::new(Duration::from_secs(cfg.quiet_seconds));
    loop {
        let started = Instant::now();
        if let Err(e) = run_once(&cfg, &mut senders, &devices_path, &mut watcher).await {
            eprintln!("donut-notifier: {e}; reconnecting in {backoff:?}");
        }
        // A connection that stayed up a while was healthy: start backing off from scratch.
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
        watcher.resubscribing();
    }
}

async fn run_once(cfg: &Config, senders: &mut Senders, devices_path: &std::path::Path, watcher: &mut Watcher) -> Result<(), String> {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", &format!("{}exec hc connect", donut_hc::PATH_PREFIX)])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("can't start hc: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin.write_all(donut_hc::hello(1).as_bytes()).await.map_err(|e| e.to_string())?;
    stdin
        .write_all(donut_hc::request(2, "events.subscribe", serde_json::json!({})).as_bytes())
        .await
        .map_err(|e| e.to_string())?;

    loop {
        let line = tokio::time::timeout(Duration::from_secs(45), lines.next_line())
            .await
            .map_err(|_| "no heartbeat from hc".to_string())?
            .map_err(|e| e.to_string())?
            .ok_or("hc closed the connection")?;
        let Ok(msg) = donut_hc::parse_line(&line) else { continue };
        // The hello response (id 1) is not news.
        if let donut_hc::Message::Response { id: 1, .. } = &msg {
            continue;
        }
        let alerts = watcher.apply(&msg, Instant::now()).map_err(|_| "event gap; resubscribing".to_string())?;
        for a in alerts {
            let n = push(senders, devices_path, &a, cfg.private()).await;
            eprintln!("donut-notifier: {} blocked → {n} device(s)", a.address);
        }
    }
}

/// Read-only: subscribe like the daemon and print, instead of pushing, each push's payload.
async fn dry_run(w: &mut Watcher, primed: &mut bool) -> Result<(), String> {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", &format!("{}exec hc connect", donut_hc::PATH_PREFIX)])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    stdin.write_all(donut_hc::hello(1).as_bytes()).await.map_err(|e| e.to_string())?;
    stdin.write_all(donut_hc::request(2, "events.subscribe", serde_json::json!({})).as_bytes()).await.map_err(|e| e.to_string())?;
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let Ok(msg) = donut_hc::parse_line(&line) else { continue };
        let alerts = w.apply(&msg, Instant::now()).map_err(|_| "event gap".to_string())?;
        if !*primed && !w.table.terminals.is_empty() {
            *primed = true;
            let agents = w.table.agents();
            println!("watching {} agents ({} blocked now; those don't alert)", agents.len(), agents.iter().filter(|a| a.is_blocked()).count());
        }
        for a in alerts {
            println!("WOULD PUSH: {}", payload(&a, "dry-run", false));
        }
    }
    Ok(())
}

/// Startup errors: log and exit with 2 (launchd shows it).
fn fail(e: String) -> ! {
    eprintln!("donut-notifier: {e}");
    std::process::exit(2);
}
