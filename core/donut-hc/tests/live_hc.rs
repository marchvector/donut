//! Read-only check against the real local hc: `hello` + `events.subscribe` snapshot only.
//! Opt in with DONUT_LIVE_HC=1 (never touches terminals, docs or files).

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use donut_hc::{hello, parse_line, request, Message, Table};

#[test]
fn live_snapshot_models_real_terminals() {
    if std::env::var("DONUT_LIVE_HC").is_err() {
        eprintln!("set DONUT_LIVE_HC=1 to run against the local hc");
        return;
    }
    let mut child = Command::new("sh")
        .args(["-c", &format!("{}exec hc connect", donut_hc::PATH_PREFIX)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("hc");
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    stdin.write_all(hello(1).as_bytes()).unwrap();
    stdin.write_all(request(2, "events.subscribe", serde_json::json!({})).as_bytes()).unwrap();
    let mut table = Table::default();
    let mut line = String::new();
    loop {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0, "hc closed");
        if let Ok(Message::Response { id: 2, result }) = parse_line(&line) {
            table.snapshot(result["seq"].as_u64().unwrap_or(0), result["terminals"].as_array().unwrap());
            break;
        }
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let agents = table.agents();
    println!("live: {} terminals, {} agents, {} blocked", table.terminals.len(), agents.len(), agents.iter().filter(|a| a.is_blocked()).count());
    for a in agents.iter().take(5) {
        println!("  {} {:?} {}", a.address, a.status.as_ref().map(|s| &s.state), a.display_name().chars().take(30).collect::<String>());
    }
    assert!(!table.terminals.is_empty());
}
