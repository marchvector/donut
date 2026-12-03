//! Dev-only SSH server for exercising the app shells and bindings without touching a real
//! sshd: accepts ANY public key, echoes a fake shell. Never ship or expose it.
//! Usage: cargo run -p donut-testsshd [port]   (binds 127.0.0.1 only; prints the host pin)

mod fake_run;

use std::sync::Arc;

use russh::keys::PrivateKey;
use russh::server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};

const HOST_KEY: &str = include_str!("../../../core/donut-ssh/tests/fixtures/host_ed25519");

const LIST: &str = include_str!("../../../core/donut-hc/tests/fixtures/list.json");
const QUESTION_SCREEN: &str = include_str!("../../../core/donut-hc/tests/fixtures/prompts/question-described.handbuilt.txt");
const PERMISSION_SCREEN: &str = include_str!("../../../core/donut-hc/tests/fixtures/prompts/permission-bash-mkdir.v2.1.321.recorded.txt");

/// Per-connection state: which channels are a fake `hc connect`, with their partial input line.
#[derive(Clone, Default)]
struct Srv {
    fake_hc: std::collections::HashMap<ChannelId, Vec<u8>>,
    /// sftp subsystem channels: stdin of the sftp-server child serving that channel.
    sftp: std::collections::HashMap<ChannelId, std::sync::Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>>,
    /// Port-forward channels: their bytes belong to the Channel stream, not the fake shell.
    tunnels: std::collections::HashSet<ChannelId>,
    /// Fake `GIT_ROOTS_COMMAND` channels: partial stdin line and the next output index.
    fake_git: std::collections::HashMap<ChannelId, (Vec<u8>, usize)>,
    /// Fake hc state shared by this connection's `hc connect` channels (fake_run.rs).
    hc: fake_run::Shared<ChannelId>,
}

/// What the fake git lookup says about a cwd: everything under /home/fake/acme is one repo on
/// branch `main`; nothing else is a repo. Never runs git or touches the real filesystem.
fn fake_git_line(i: usize, dir: &str) -> String {
    if dir == "/home/fake/acme" || dir.starts_with("/home/fake/acme/") {
        format!("{i}\t/home/fake/acme\tmain\n")
    } else {
        format!("{i}\t\t\n")
    }
}

/// Sandbox the dev sftp subsystem serves (never the real home directory).
const TEAMS: &str = include_str!("../../../core/donut-org/tests/fixtures/teams.json");

/// A herdr-teams spend.json with tokens on yesterday, today and tomorrow (UTC), so the local
/// "today" of any phone has some: Ada Ceo 1500 a day, Wes Zero 2000, Oz Two (offline) none.
fn fake_spend() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let days = |n: u64| -> serde_json::Value {
        (-1..=1).map(|i| (donut_org::day_key(now + i * donut_org::DAY_MS, 0), serde_json::json!({"input": n, "output": 0, "cacheRead": 0, "cacheWrite": 0})))
            .collect::<serde_json::Map<_, _>>().into()
    };
    serde_json::json!({"v": 1, "at": "2026-12-02T10:00:00.000Z", "members": {
        "m-ceo": {"session": "00000000-0000-4000-8000-000000000001", "days": days(1500)},
        "m-w0": {"session": "00000000-0000-4000-8000-000000000002", "days": days(2000)},
    }, "cursors": {}}).to_string()
}

fn sftp_root() -> std::path::PathBuf {
    let d = std::env::temp_dir().join("donut-testsshd-files");
    let proj = d.join(".claude/projects/-home-fake-acme");
    if !proj.exists() {
        std::fs::create_dir_all(&proj).unwrap();
        let lines = [
            r#"{"type":"user","message":{"content":"Can you make the login page load faster?"},"timestamp":"2026-12-02T10:00:00Z"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Sure. Profiling first."},{"type":"tool_use","name":"Bash","input":{"description":"Profile the login route","command":"npm run profile -- /login"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"The bundle pulls in all of moment.js. Swapping it for date-fns cuts 240 KB. Want me to make the change?"}]}}"#,
        ];
        std::fs::write(proj.join("00000000-0000-4000-8000-000000000001.jsonl"), lines.join("\n") + "\n").unwrap();
    }
    let teams = d.join(".config/herdr-app/teams");
    if !teams.join("teams.json").exists() {
        std::fs::create_dir_all(&teams).unwrap();
        std::fs::write(teams.join("teams.json"), TEAMS).unwrap();
    }
    // Spend (#15): rewritten every start so "today" is today wherever the phone's clock is.
    std::fs::write(teams.join("spend.json"), fake_spend()).unwrap();
    if !d.exists() {
        std::fs::create_dir_all(d.join("projects/demo")).unwrap();
        std::fs::write(d.join("README.md"), "# donut test files\n\nEdit me from the phone.\n").unwrap();
        std::fs::write(d.join("projects/demo/main.rs"), "fn main() {\n    println!(\"hello from donut\");\n}\n").unwrap();
        std::fs::write(d.join("notes.txt"), "sftp sandbox\n").unwrap();
    }
    d
}

impl server::Server for Srv {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Srv::default()
    }
}

/// A fake hc: answers hello / events.subscribe (snapshot from the fixture, then one status
/// event making t1 blocked) / terminal.read (prompt screens for t1 and lab-box/t9) /
/// terminal.send / terminal.keys (logged only, never typed) / doc.get / templates.list / terminal.run
/// (fake_run.rs). Never runs or reaches the real hc.
fn fake_hc_reply(line: &str, ch: ChannelId, s: &mut Session, hc: &fake_run::Shared<ChannelId>) -> Result<(), russh::Error> {
    let Ok(req) = serde_json::from_str::<serde_json::Value>(line) else { return Ok(()) };
    let id = req["id"].clone();
    let reply = |result: serde_json::Value| format!("{}\n", serde_json::json!({"id": id, "jsonrpc": "2.0", "result": result}));
    match req["method"].as_str().unwrap_or("") {
        "hello" => s.data(ch, reply(serde_json::json!({"generation": 1, "version": "fake", "framed": false})).into_bytes())?,
        "events.subscribe" => {
            let list: serde_json::Value = serde_json::from_str(LIST).unwrap();
            let mut terminals = list["result"]["terminals"].clone();
            // t1 is a Claude session whose transcript sits in the sftp sandbox.
            if let Some(t1) = terminals.as_array_mut().and_then(|a| a.iter_mut().find(|t| t["address"] == "t1")) {
                t1["labels"]["claude.session"] = "00000000-0000-4000-8000-000000000001".into();
                t1["labels"]["claude.cwd"] = "/home/fake/acme".into();
            }
            {
                let mut g = hc.lock().unwrap();
                (g.events, g.seq) = (Some(ch), 100);
                terminals.as_array_mut().unwrap().extend(g.started.iter().cloned());
            }
            s.data(ch, reply(serde_json::json!({"seq": 100, "channel": null, "terminals": terminals})).into_bytes())?;
            let handle = s.handle();
            let hc = hc.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let seq = hc.lock().unwrap().next_seq();
                let ev = serde_json::json!({"jsonrpc": "2.0", "method": "event", "params": {
                    "seq": seq, "terminal": "t1", "type": "status",
                    "data": {"status": {"app": "claude", "state": "blocked", "kind": "question", "msg": "Pick one"}}}});
                let _ = handle.data(ch, format!("{ev}\n").into_bytes()).await;
            });
        }
        "terminal.read" => {
            // Blocked agents show a Claude Code prompt (one-tap answers, issue #8).
            let who = req["params"]["terminal"].as_str().unwrap_or("?");
            let prompt = match who {
                "t1" => QUESTION_SCREEN,
                "lab-box/t9" => PERMISSION_SCREEN,
                _ => "> ",
            };
            let text = format!("fake screen of {who}\n{prompt}");
            s.data(ch, reply(serde_json::json!({"complete": true, "how": "screen", "text": text})).into_bytes())?
        }
        // Quick replies: like hc, a blocked terminal refuses a send unless forced. Nothing is typed.
        "terminal.send" | "terminal.keys" => {
            let p = &req["params"];
            eprintln!("{} {} {}", req["method"], p["terminal"], p["keys"]);
            let refuse = req["method"] == "terminal.send" && p["terminal"] == "t1" && p["force"] != true;
            let out = if refuse {
                serde_json::json!({"id": id, "jsonrpc": "2.0", "error": {"code": -32000, "message": "blocked", "data": {"kind": "blocked"}}})
            } else {
                serde_json::json!({"id": id, "jsonrpc": "2.0", "result": {"turn": 5, "status": "idle", "started": true, "sent": true}})
            };
            s.data(ch, format!("{out}\n").into_bytes())?
        }
        "doc.get" => {
            // A sample donut.layouts doc (docs/LAYOUTS.md); any other doc doesn't exist yet.
            let value = match req["params"]["name"].as_str() {
                Some("donut.layouts") => serde_json::json!({"version": 1, "layouts": [
                    {"id": "acme", "name": "Acme work", "description": "Everything under ~/acme",
                     "filter": {"cwd_prefix": "/home/fake/acme"}, "group_by": "label:team.member", "card": "tail", "tail_lines": 3},
                    {"id": "remote", "name": "Remote agents", "filter": {"agents": true, "machine": "lab-box"}, "card": "metrics"}
                ]}),
                _ => serde_json::Value::Null,
            };
            let version = if value.is_null() { 0 } else { 1 };
            s.data(ch, reply(serde_json::json!({"value": value, "version": version})).into_bytes())?
        }
        "templates.list" => s.data(ch, reply(fake_run::templates_result()).into_bytes())?,
        "terminal.run" => {
            let list: serde_json::Value = serde_json::from_str(LIST).unwrap();
            let taken: Vec<String> = list["result"]["terminals"].as_array().unwrap().iter()
                .filter_map(|t| t["name"].as_str().map(str::to_owned)).collect();
            match fake_run::run(hc, &req["params"], &taken, sftp_root().to_str().unwrap()) {
                Ok((result, event)) => {
                    s.data(ch, reply(result).into_bytes())?;
                    if let Some((events, line)) = event {
                        s.data(events, line.into_bytes())?;
                    }
                }
                Err(kind) => s.data(ch, format!("{}\n", serde_json::json!({"id": id, "jsonrpc": "2.0",
                    "error": {"code": -32000, "message": kind, "data": {"kind": kind}}})).into_bytes())?,
            }
        }
        m => s.data(ch, format!("{}\n", serde_json::json!({"id": id, "jsonrpc": "2.0",
            "error": {"code": -32000, "message": "refused", "data": {"kind": "refused"}}, "method": m})).into_bytes())?,
    }
    Ok(())
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        eprintln!("auth {user} {}", donut_ssh::fingerprint(key.public_key));
        Ok(Auth::Accept)
    }

    async fn channel_open_session(&mut self, _: Channel<Msg>, reply: server::ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(&mut self, ch: ChannelId, term: &str, c: u32, r: u32, _: u32, _: u32, _: &[(russh::Pty, u32)], s: &mut Session) -> Result<(), Self::Error> {
        s.data(ch, format!("\x1b[1;32mdonut testsshd\x1b[0m {term} {c}x{r}\r\n$ ").into_bytes())?;
        s.channel_success(ch)?;
        Ok(())
    }

    async fn shell_request(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        Ok(())
    }

    async fn exec_request(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        let cmd = String::from_utf8_lossy(data).to_string();
        if cmd == donut_hc::connect_command() {
            self.fake_hc.insert(ch, Vec::new());
            return Ok(());
        }
        if cmd == donut_layout::GIT_ROOTS_COMMAND {
            self.fake_git.insert(ch, (Vec::new(), 0));
            return Ok(());
        }
        if cmd.contains("mosh-server new") {
            // Fixed command on loopback: the client's requested command is deliberately ignored.
            let out = std::process::Command::new("mosh-server")
                .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c",
                       "printf 'donut mosh ok\\n'; stty -echo; cat"])
                .env("LANG", "en_US.UTF-8")
                .output();
            let text = match out {
                Ok(o) => [o.stdout, o.stderr].concat(),
                Err(e) => format!("mosh-server: not found ({e})\n").into_bytes(),
            };
            s.data(ch, text)?;
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
            return Ok(());
        }
        s.data(ch, format!("exec: {cmd}\n").into_bytes())?;
        s.exit_status_request(ch, 0)?;
        s.eof(ch)?;
        s.close(ch)?;
        Ok(())
    }

    async fn data(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
        if self.tunnels.contains(&ch) {
            return Ok(());
        }
        if let Some(stdin) = self.sftp.get(&ch).cloned() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.lock().await.write_all(data).await;
            return Ok(());
        }
        if let Some((buf, next)) = self.fake_git.get_mut(&ch) {
            buf.extend_from_slice(data);
            while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                let dir = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                s.data(ch, fake_git_line(*next, &dir).into_bytes())?;
                *next += 1;
            }
            return Ok(());
        }
        if let Some(buf) = self.fake_hc.get_mut(&ch) {
            buf.extend_from_slice(data);
            while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                fake_hc_reply(&String::from_utf8_lossy(&line), ch, s, &self.hc)?;
            }
            return Ok(());
        }
        let echo: Vec<u8> = data.iter().flat_map(|&b| if b == b'\r' { b"\r\n$ ".to_vec() } else { vec![b] }).collect();
        s.data(ch, echo)?;
        Ok(())
    }

    /// End of the fake git lookup's stdin: it exits like the real script would.
    async fn channel_eof(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), Self::Error> {
        if self.fake_git.remove(&ch).is_some() {
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
        }
        Ok(())
    }

    /// `ssh -L` to loopback only (dev): lets the app's port-forward screen be tested locally.
    async fn channel_open_direct_tcpip(&mut self, channel: Channel<Msg>, host: &str, port: u32, _: &str, _: u32,
        reply: server::ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        if host != "localhost" && host != "127.0.0.1" {
            return Ok(());
        }
        self.tunnels.insert(channel.id());
        reply.accept().await;
        tokio::spawn(async move {
            let Ok(mut tcp) = tokio::net::TcpStream::connect(("127.0.0.1", port as u16)).await else { return };
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
        });
        Ok(())
    }

    async fn subsystem_request(&mut self, ch: ChannelId, name: &str, s: &mut Session) -> Result<(), Self::Error> {
        if name != "sftp" {
            s.channel_failure(ch)?;
            return Ok(());
        }
        let root = sftp_root();
        let Ok(mut child) = tokio::process::Command::new("/usr/libexec/sftp-server")
            .args(["-d", root.to_str().unwrap()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        else {
            s.channel_failure(ch)?;
            return Ok(());
        };
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        self.sftp.insert(ch, std::sync::Arc::new(tokio::sync::Mutex::new(stdin)));
        let handle = s.handle();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = vec![0u8; 32768];
            while let Ok(n) = stdout.read(&mut buf).await {
                if n == 0 || handle.data(ch, buf[..n].to_vec()).await.is_err() { break; }
            }
            let _ = handle.close(ch).await;
            drop(child);
        });
        s.channel_success(ch)?;
        Ok(())
    }

    async fn window_change_request(&mut self, ch: ChannelId, c: u32, r: u32, _: u32, _: u32, s: &mut Session) -> Result<(), Self::Error> {
        s.data(ch, format!("\r\n[resize {c}x{r}]\r\n$ ").into_bytes())?;
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(2222);
    let key = PrivateKey::from_openssh(HOST_KEY).unwrap();
    println!("pin {}", donut_ssh::fingerprint(key.public_key()));
    let config = Arc::new(server::Config { keys: vec![key], ..Default::default() });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("listening 127.0.0.1:{port}");
    Srv::default().run_on_socket(config, &listener).await.unwrap();
}
