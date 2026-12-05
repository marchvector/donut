//! Dev-only SSH server for exercising the app shells and bindings without touching a real
//! sshd: accepts ANY public key, echoes a fake shell, serves a fake hc and an SFTP sandbox from a
//! scenario (docs/TESTING.md). Binds loopback only. Never ship or expose it.
//!
//! Usage: donut-testsshd [PORT] [--port N] [--scenario NAME|PATH[#host]] [--sandbox DIR]
//!          [--host-key PATH|generate] [--reject-keys] [--no-hc] [--no-mosh]
//!          [--drop-after SECONDS] [--mosh-chaos PROFILE[:k=v,...]] [--chaos-seed N]
//!          [--timeline-speed X] [--bind 127.0.0.1|::1] [--handshake-delay SECONDS]
//!          [--captive http|http-close|garbage]
//! Port 0 picks a free port. Prints `scenario …`, `listening ADDR:PORT` (`[::1]:PORT` with
//! `--bind ::1`), then `pin …` once it accepts connections.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use donut_testsshd::fake_run;
use donut_testsshd::scenario::{self, Hello, Scenario, StepKind, DEFAULT_MOSH_SHELL};
use russh::keys::PrivateKey;
use russh::server::{self, Auth, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use serde_json::{json, Value};

const HOST_KEY: &str = include_str!("../../../core/donut-ssh/tests/fixtures/host_ed25519");

/// Command-line behaviour flags (issue #18).
#[derive(Debug, Default)]
struct Opts {
    port: u16,
    scenario: String,
    sandbox: Option<PathBuf>,
    host_key: Option<String>,
    reject_keys: bool,
    no_hc: bool,
    no_mosh: bool,
    drop_after: Option<Duration>,
    mosh_chaos: Option<udp_chaos::Profile>,
    chaos_seed: u64,
    /// Timelines run this many times faster (tests use it to keep scenario timings short).
    timeline_speed: f64,
    /// The loopback address to listen on (`::1`: an IPv6-only host, #24).
    bind: Option<std::net::IpAddr>,
    /// Hold every new connection this long before the SSH version line (a slow handshake, #24).
    handshake_delay: Option<Duration>,
    /// Answer every connection with something that isn't SSH (a captive portal, #24).
    captive: Option<Captive>,
}

impl Opts {
    /// The loopback address everything binds to: the SSH listener and mosh-server.
    fn bind_ip(&self) -> std::net::IpAddr {
        self.bind.unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
    }
}

/// What a captive-portal host answers instead of SSH.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Captive {
    /// An HTTP redirect to a sign-in page, then the connection stays open (keep-alive).
    Http,
    /// The same redirect, then the connection is closed.
    HttpClose,
    /// Binary bytes with no newline, and the connection stays open.
    Garbage,
}

impl Captive {
    fn parse(s: &str) -> Option<Captive> {
        match s {
            "http" => Some(Captive::Http),
            "http-close" => Some(Captive::HttpClose),
            "garbage" => Some(Captive::Garbage),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Captive::Http => "http",
            Captive::HttpClose => "http-close",
            Captive::Garbage => "garbage",
        }
    }
}

/// Play a captive portal on one connection: read what the client sent (its SSH version line),
/// answer with a sign-in redirect or binary noise, then hold or close.
async fn captive(mut tcp: tokio::net::TcpStream, how: Captive) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = [0u8; 4096];
    let _ = tokio::time::timeout(Duration::from_secs(2), tcp.read(&mut buf)).await;
    let reply: Vec<u8> = match how {
        Captive::Http | Captive::HttpClose => {
            let body = "<!DOCTYPE html><html><head><title>Sign in</title></head><body>Sign in to Guest Wi-Fi</body></html>";
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://portal.invalid/login\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }
        // A TLS alert's shape, then noise with no newline, so an SSH client waits for more.
        Captive::Garbage => [0x15u8, 0x03, 0x01, 0x00, 0x02, 0x02, 0x28]
            .into_iter()
            .chain((0..200u8).map(|i| i.wrapping_mul(37) | 0x80))
            .collect(),
    };
    if tcp.write_all(&reply).await.is_err() || how == Captive::HttpClose {
        return;
    }
    // Hold the connection until the client gives up.
    while matches!(tcp.read(&mut buf).await, Ok(n) if n > 0) {}
}

fn usage(msg: &str) -> ! {
    eprintln!(
        "donut-testsshd: {msg}\nusage: donut-testsshd [PORT] [--port N] [--scenario NAME|PATH[#host]] [--sandbox DIR] \
         [--host-key PATH|generate] [--reject-keys] [--no-hc] [--no-mosh] [--drop-after SECONDS] \
         [--mosh-chaos PROFILE] [--chaos-seed N] [--timeline-speed X] [--bind 127.0.0.1|::1] \
         [--handshake-delay SECONDS] [--captive http|http-close|garbage]\nscenarios: {}\nchaos profiles: {}",
        scenario::builtin_names().join(", "),
        udp_chaos::PROFILES.join(", ")
    );
    std::process::exit(2)
}

fn parse_opts() -> Opts {
    let mut o = Opts { port: 2222, scenario: "default".into(), chaos_seed: 1, timeline_speed: 1.0, ..Default::default() };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        // --flag=value works too.
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            _ => (a.clone(), None),
        };
        let mut val = || inline.clone().or_else(|| args.next()).unwrap_or_else(|| usage(&format!("{flag} needs a value")));
        match flag.as_str() {
            "--port" => o.port = val().parse().unwrap_or_else(|_| usage("--port needs a number")),
            "--scenario" => o.scenario = val(),
            "--sandbox" => o.sandbox = Some(PathBuf::from(val())),
            "--host-key" => o.host_key = Some(val()),
            "--reject-keys" => o.reject_keys = true,
            "--no-hc" => o.no_hc = true,
            "--no-mosh" => o.no_mosh = true,
            "--drop-after" => {
                let s: f64 = val().parse().unwrap_or_else(|_| usage("--drop-after needs seconds"));
                o.drop_after = Some(Duration::from_secs_f64(s.max(0.0)));
            }
            "--mosh-chaos" => o.mosh_chaos = Some(udp_chaos::Profile::parse(&val()).unwrap_or_else(|e| usage(&e))),
            "--chaos-seed" => o.chaos_seed = val().parse().unwrap_or_else(|_| usage("--chaos-seed needs a number")),
            "--timeline-speed" => {
                o.timeline_speed = val().parse().ok().filter(|x: &f64| *x > 0.0 && x.is_finite()).unwrap_or_else(|| usage("--timeline-speed needs a positive number"))
            }
            "--bind" => {
                let ip: std::net::IpAddr = val().parse().unwrap_or_else(|_| usage("--bind needs an IP address"));
                // Dev only: never listen beyond this machine.
                if !ip.is_loopback() {
                    usage("--bind must be a loopback address (127.0.0.1 or ::1)");
                }
                o.bind = Some(ip);
            }
            "--handshake-delay" => {
                let s: f64 = val().parse().unwrap_or_else(|_| usage("--handshake-delay needs seconds"));
                o.handshake_delay = Some(Duration::from_secs_f64(s.max(0.0)));
            }
            "--captive" => o.captive = Some(Captive::parse(&val()).unwrap_or_else(|| usage("--captive is http, http-close or garbage"))),
            "-h" | "--help" => usage("help"),
            p if !p.starts_with('-') => o.port = p.parse().unwrap_or_else(|_| usage(&format!("not a port: {p}"))),
            _ => usage(&format!("unknown flag {a}")),
        }
    }
    o
}

/// The host key: the fixed fixture key, a fresh one (`generate`: a new fingerprint every run),
/// or one kept at a path (made on first use).
fn host_key(spec: Option<&str>) -> PrivateKey {
    let fresh = || {
        let mut seed = [0u8; 32];
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut seed)).expect("read /dev/urandom");
        PrivateKey::from(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&seed))
    };
    match spec {
        None => PrivateKey::from_openssh(HOST_KEY).unwrap(),
        Some("generate") => fresh(),
        Some(path) => {
            if let Ok(text) = std::fs::read_to_string(path) {
                return PrivateKey::from_openssh(&text).unwrap_or_else(|e| usage(&format!("--host-key {path}: {e}")));
            }
            let key = fresh();
            let text = key.to_openssh(russh::keys::ssh_key::LineEnding::LF).unwrap();
            std::fs::write(path, text.as_bytes()).unwrap_or_else(|e| usage(&format!("--host-key {path}: {e}")));
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            key
        }
    }
}

/// The sandbox the dev sftp subsystem serves (never the real home directory). `default` keeps
/// the historical `$TMPDIR/donut-testsshd-files`; every other scenario gets its own.
fn sandbox_for(o: &Opts) -> PathBuf {
    if let Some(s) = &o.sandbox {
        return s.clone();
    }
    if o.scenario == "default" {
        return std::env::temp_dir().join("donut-testsshd-files");
    }
    let stem = Path::new(&o.scenario).file_stem().and_then(|s| s.to_str()).unwrap_or("scenario");
    let safe: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    std::env::temp_dir().join(format!("donut-testsshd-{safe}"))
}

/// Everything shared by all connections.
struct Ctx {
    opts: Opts,
    scenario: Scenario,
    root: PathBuf,
    /// The exact diff commands the app may exec for the scenario's repo files.
    diff_commands: HashSet<String>,
    /// Chaos relays in front of mosh-servers (kept alive for the server's lifetime).
    relays: Mutex<Vec<udp_chaos::Relay>>,
    /// What the newest timeline says about each terminal: live, finished or removed. Shared by
    /// every connection, so `hc attach` on a terminal connection sees what the dashboard's
    /// connection played (#22). Reset whenever a connection starts its timeline.
    states: Mutex<BTreeMap<String, String>>,
    /// The mosh-servers this testsshd started (they detach): stopped when it is stopped.
    mosh_pids: Mutex<Vec<u32>>,
}

impl Ctx {
    /// Where a `hc attach` shell under mosh looks for "your terminal has gone" (a file per
    /// address, holding the message). Inside the sandbox, wiped when a timeline starts.
    fn marks(&self) -> PathBuf {
        self.root.join(".donut-testsshd-hc")
    }

    fn mark_path(&self, address: &str) -> PathBuf {
        self.marks().join(format!("gone-{}", address.replace('/', "_")))
    }

    /// Back to the scenario's table: what a client session starts from.
    fn reset_states(&self) {
        let mut st = self.states.lock().unwrap();
        st.clear();
        for t in self.scenario.hc.iter().flat_map(|h| &h.terminals) {
            if let Some(a) = t["address"].as_str() {
                st.insert(a.to_owned(), t["state"].as_str().unwrap_or("live").to_owned());
            }
        }
        let _ = std::fs::remove_dir_all(self.marks());
        let _ = std::fs::create_dir_all(self.marks());
    }

    /// A timeline event changed a terminal's lifetime: record it, and tell attach shells.
    fn set_state(&self, address: &str, state: &str) {
        self.states.lock().unwrap().insert(address.to_owned(), state.to_owned());
        let mark = self.mark_path(address);
        match state {
            "live" => {
                let _ = std::fs::remove_file(mark);
            }
            "removed" => {
                let _ = std::fs::write(mark, format!("{address} was removed"));
            }
            _ => {
                let _ = std::fs::write(mark, format!("{address} has {state}"));
            }
        }
    }

    fn state_of(&self, address: &str) -> Option<String> {
        self.states.lock().unwrap().get(address).cloned()
    }
}

/// Per-connection state: which channels are a fake `hc connect`, with their partial input line.
struct Srv {
    ctx: Arc<Ctx>,
    fake_hc: std::collections::HashMap<ChannelId, Vec<u8>>,
    /// sftp subsystem channels: stdin of the sftp-server child serving that channel.
    sftp: std::collections::HashMap<ChannelId, Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>>,
    /// Port-forward channels: their bytes belong to the Channel stream, not the fake shell.
    tunnels: HashSet<ChannelId>,
    /// Fake `GIT_ROOTS_COMMAND` channels: partial stdin line and the next output index.
    fake_git: std::collections::HashMap<ChannelId, (Vec<u8>, usize)>,
    /// Fake hc state shared by this connection's `hc connect` channels (fake_run.rs).
    hc: fake_run::Shared<ChannelId>,
    /// The plain shell's unfinished input line, redrawn after a window change as a real line
    /// editor does on SIGWINCH (so text typed across a resize still reads as one line).
    shell_line: std::collections::HashMap<ChannelId, Vec<u8>>,
}

impl Srv {
    fn new(ctx: Arc<Ctx>) -> Srv {
        let hc: fake_run::Shared<ChannelId> = Default::default();
        if let Some(h) = &ctx.scenario.hc {
            let mut g = hc.lock().unwrap();
            g.table = h.terminals.clone();
            g.screens = h.screens.clone().into_iter().collect();
            g.seq = h.seq;
        }
        Srv { ctx, fake_hc: Default::default(), sftp: Default::default(), tunnels: Default::default(), fake_git: Default::default(), hc, shell_line: Default::default() }
    }
}

/// What the git lookup says about a cwd: inside the sandbox, ask real git (the scenario's repos
/// are real); elsewhere the scenario's `git` map (a dir prefix → branch) answers.
fn git_line(i: usize, dir: &str, ctx: &Ctx) -> String {
    let root = ctx.root.to_str().unwrap_or("");
    if dir == root || dir.starts_with(&format!("{root}/")) {
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .env("GIT_OPTIONAL_LOCKS", "0")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        };
        if let Some(top) = run(&["rev-parse", "--show-toplevel"]) {
            let b = run(&["symbolic-ref", "-q", "--short", "HEAD"]).or_else(|| run(&["rev-parse", "-q", "--short", "HEAD"])).unwrap_or_default();
            return format!("{i}\t{top}\t{b}\n");
        }
        return format!("{i}\t\t\n");
    }
    let hit: Option<(&String, &String)> =
        ctx.scenario.git.iter().filter(|(p, _)| dir == p.as_str() || dir.starts_with(&format!("{p}/"))).max_by_key(|(p, _)| p.len());
    match hit {
        Some((p, b)) => format!("{i}\t{p}\t{b}\n"),
        None => format!("{i}\t\t\n"),
    }
}

fn rpc_reply(id: &Value, result: Value) -> String {
    format!("{}\n", json!({"id": id, "jsonrpc": "2.0", "result": result}))
}

fn rpc_error(id: &Value, kind: &str) -> String {
    format!("{}\n", json!({"id": id, "jsonrpc": "2.0", "error": {"code": -32000, "message": kind, "data": {"kind": kind}}}))
}

/// Play the scenario timeline on this connection, from its first `events.subscribe`.
fn start_timeline(ctx: Arc<Ctx>, hc: fake_run::Shared<ChannelId>, handle: server::Handle) {
    let Some(h) = &ctx.scenario.hc else { return };
    // A new client session: terminals are back where the scenario starts them.
    ctx.reset_states();
    if h.timeline.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let t0 = tokio::time::Instant::now();
        let steps = ctx.scenario.hc.as_ref().unwrap().timeline.clone();
        for step in steps {
            tokio::time::sleep_until(t0 + Duration::from_secs_f64(step.at_ms as f64 / 1000.0 / ctx.opts.timeline_speed)).await;
            let (line, ended) = {
                let mut g = hc.lock().unwrap();
                let (ev, ended) = match &step.what {
                    StepKind::Heartbeat => (Some(json!({"jsonrpc": "2.0", "method": "heartbeat", "params": {"seq": g.seq}})), vec![]),
                    StepKind::Raw(v) => (Some(v.clone()), vec![]),
                    StepKind::Restart { seq, renumber } => {
                        // All at once (a renumbering may swap two addresses).
                        let moved: Vec<(String, String)> = {
                            let mut st = ctx.states.lock().unwrap();
                            renumber.iter().filter_map(|(old, new)| Some((new.clone(), st.remove(old)?))).collect()
                        };
                        for (new, state) in moved {
                            ctx.set_state(&new, &state);
                        }
                        (None, g.restart(*seq, renumber))
                    }
                    StepKind::Event { terminal, kind, data, drop, screen } => {
                        g.apply(terminal, kind, data);
                        match kind.as_str() {
                            "created" | "restarted" => ctx.set_state(terminal, "live"),
                            "removed" | "finished" => ctx.set_state(terminal, kind),
                            _ => {}
                        }
                        if let Some(s) = screen {
                            g.screens.insert(terminal.clone(), s.clone());
                        }
                        let seq = g.next_seq();
                        let ev = json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": seq, "terminal": terminal, "type": kind, "data": data}});
                        ((!drop).then_some(ev), vec![])
                    }
                };
                (ev.and_then(|ev| g.events.map(|ch| (ch, format!("{ev}\n")))), ended)
            };
            // A restart: hc's process is gone, so every `hc connect` it served ends.
            for ch in ended {
                let _ = handle.extended_data(ch, 1, b"hc: the core restarted\n".to_vec()).await;
                let _ = handle.exit_status_request(ch, 1).await;
                let _ = handle.eof(ch).await;
                let _ = handle.close(ch).await;
            }
            // A subscriber that went away (hc's events channel closed, as when a client kills its
            // `hc connect` after a gap) misses events, as with hc; the timeline keeps playing
            // so a re-subscribe on this connection sees a snapshot of where it got to.
            if let Some((ch, line)) = line {
                let _ = handle.data(ch, line.into_bytes()).await;
            }
        }
    });
}

/// The terminal a `hc attach` command (as the app builds it, over SSH or under mosh) is for.
fn attach_target(cmd: &str) -> Option<String> {
    let rest = &cmd[cmd.find("exec hc attach ")? + "exec hc attach ".len()..];
    let a = &rest[..rest.find('\'')?];
    let plain = donut_hc::attach_command(Some(a));
    (donut_hc::is_address(a) && (cmd == plain || cmd == donut_mosh::server_command(Some(&plain)))).then(|| a.to_owned())
}

/// Stream `bytes` bytes with no newline (a hostile hc that never ends its line).
fn endless(handle: server::Handle, ch: ChannelId, bytes: u64) {
    tokio::spawn(async move {
        let chunk = vec![b'x'; 64 * 1024];
        let mut left = bytes;
        while left > 0 {
            let n = left.min(chunk.len() as u64) as usize;
            if handle.data(ch, chunk[..n].to_vec()).await.is_err() {
                return;
            }
            left -= n as u64;
        }
    });
}

/// The fake hc: answers hello / events.subscribe (a snapshot of the scenario table, then its
/// timeline) / terminal.read (scenario screens) / terminal.send / terminal.keys (logged only,
/// never typed) / doc.get (scenario docs) / templates.list / terminal.run (fake_run.rs). Never
/// runs or reaches a real hc.
fn fake_hc_reply(line: &str, ch: ChannelId, s: &mut Session, srv: &Srv) -> Result<(), russh::Error> {
    let Ok(req) = serde_json::from_str::<Value>(line) else { return Ok(()) };
    let Some(h) = &srv.ctx.scenario.hc else { return Ok(()) };
    let hc = &srv.hc;
    let id = req["id"].clone();
    let method = req["method"].as_str().unwrap_or("").to_owned();
    match method.as_str() {
        "hello" => match h.hello(req["params"]["generation"].as_u64()) {
            Hello::Ok(r) => s.data(ch, rpc_reply(&id, r).into_bytes())?,
            Hello::Refused(kind) => s.data(ch, rpc_error(&id, kind).into_bytes())?,
        },
        "events.subscribe" => {
            let (snapshot, start) = {
                let mut g = hc.lock().unwrap();
                g.events = Some(ch);
                let start = !g.timeline_started;
                g.timeline_started = true;
                let mut r = json!({"seq": g.seq, "channel": null, "terminals": g.table});
                if let Some(m) = &h.machines {
                    r["machines"] = m.clone();
                }
                (r, start)
            };
            s.data(ch, rpc_reply(&id, snapshot).into_bytes())?;
            if start {
                start_timeline(srv.ctx.clone(), hc.clone(), s.handle());
            }
        }
        "terminal.read" => {
            let who = req["params"]["terminal"].as_str().unwrap_or("?");
            let (known, screen) = {
                let g = hc.lock().unwrap();
                (g.table.iter().any(|t| t["address"] == who), g.screens.get(who).cloned().unwrap_or_else(|| "> ".into()))
            };
            if known {
                let text = if h.screen_header { format!("fake screen of {who}\n{screen}") } else { screen };
                s.data(ch, rpc_reply(&id, json!({"complete": true, "how": "screen", "text": text})).into_bytes())?
            } else {
                // Like hc: a removed (or never seen) terminal can't be read.
                s.data(ch, rpc_error(&id, "not_found").into_bytes())?
            }
        }
        // Quick replies: like hc, a blocked terminal refuses a send unless forced. Nothing is typed.
        "terminal.send" | "terminal.keys" => {
            let p = &req["params"];
            eprintln!("{method} {} {}", p["terminal"], p["keys"]);
            let blocked = hc.lock().unwrap().status_of(p["terminal"].as_str().unwrap_or("")) == Some("blocked");
            let out = if method == "terminal.send" && h.refuse_send_when_blocked && blocked && p["force"] != true {
                json!({"id": id, "jsonrpc": "2.0", "error": {"code": -32000, "message": "blocked", "data": {"kind": "blocked"}}})
            } else {
                json!({"id": id, "jsonrpc": "2.0", "result": {"turn": 5, "status": "idle", "started": true, "sent": true}})
            };
            s.data(ch, format!("{out}\n").into_bytes())?
        }
        "doc.get" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let r = match h.docs.get(name) {
                Some(v) => json!({"value": v, "version": 1}),
                None => json!({"value": null, "version": 0}),
            };
            s.data(ch, rpc_reply(&id, r).into_bytes())?
        }
        "templates.list" => s.data(ch, rpc_reply(&id, h.templates.clone()).into_bytes())?,
        "terminal.run" => {
            let taken: Vec<String> = h.terminals.iter().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect();
            match fake_run::run(hc, &req["params"], &taken, srv.ctx.root.to_str().unwrap(), &h.templates) {
                Ok((result, event)) => {
                    if let Some(a) = result["address"].as_str() {
                        srv.ctx.set_state(a, "live");
                    }
                    s.data(ch, rpc_reply(&id, result).into_bytes())?;
                    if let Some((events, line)) = event {
                        s.data(events, line.into_bytes())?;
                    }
                }
                Err(kind) => s.data(ch, rpc_error(&id, kind).into_bytes())?,
            }
        }
        m => s.data(ch, format!("{}\n", json!({"id": id, "jsonrpc": "2.0",
            "error": {"code": -32000, "message": "refused", "data": {"kind": "refused"}}, "method": m})).into_bytes())?,
    }
    if let Some(e) = &h.endless_line {
        if e.after == method {
            endless(s.handle(), ch, e.bytes);
        }
    }
    Ok(())
}

/// `hc attach <address>` over SSH: a live terminal is "attached" (typing echoes) until the
/// timeline removes or finishes it, then the stream ends with hc's note and exit status 1; a
/// finished or unknown terminal is refused at once.
fn fake_attach(ctx: Arc<Ctx>, address: &str, ch: ChannelId, s: &mut Session) -> Result<(), russh::Error> {
    match ctx.state_of(address).as_deref() {
        Some("live") => {
            s.data(ch, format!("[hc] attached to {address}\r\n").into_bytes())?;
            let (handle, address) = (s.handle(), address.to_owned());
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let gone = match ctx.state_of(&address).as_deref() {
                        Some("live") => continue,
                        Some("removed") | None => format!("{address} was removed"),
                        Some(st) => format!("{address} has {st}"),
                    };
                    let _ = handle.data(ch, format!("\r\n[hc] {gone}\r\n").into_bytes()).await;
                    let _ = handle.exit_status_request(ch, 1).await;
                    let _ = handle.eof(ch).await;
                    let _ = handle.close(ch).await;
                    return;
                }
            });
            Ok(())
        }
        state => {
            let why = match state {
                Some("removed") | None => format!("no terminal {address} (not_found)"),
                Some(st) => format!("{address} has {st}; nothing to attach"),
            };
            s.data(ch, format!("[hc] {why}\r\n").into_bytes())?;
            s.exit_status_request(ch, 1)?;
            s.eof(ch)?;
            s.close(ch)
        }
    }
}

/// Like a shell that lacks the program: stderr, exit 127.
fn missing_command(ch: ChannelId, s: &mut Session, what: &str) -> Result<(), russh::Error> {
    s.extended_data(ch, 1, format!("sh: {what}: command not found\n").into_bytes())?;
    s.exit_status_request(ch, 127)?;
    s.eof(ch)?;
    s.close(ch)
}

/// The mosh shell script: the scenario's (default: a banner, then cat), with a WINCH hook when
/// the scenario floods on resize.
fn mosh_script(sc: &Scenario) -> String {
    let shell = sc.mosh.shell.as_deref().unwrap_or(DEFAULT_MOSH_SHELL);
    match sc.mosh.resize_flood {
        Some(n) => format!("trap 'printf \"\\033[8;65535;65535t\"; head -c {n} /dev/zero | tr \"\\000\" R' WINCH; {shell}"),
        None => shell.to_owned(),
    }
}

/// The shell a fake `hc attach <address>` runs under mosh: for a live terminal the scenario's
/// shell, ended with a note once the timeline removes or finishes the terminal; otherwise hc's
/// refusal, kept on screen until a key is pressed. Only a validated address and our own sandbox
/// path are put in the script.
fn attach_script(ctx: &Ctx, address: &str) -> String {
    let mark = ctx.mark_path(address);
    let mark = mark.to_str().filter(|m| !m.contains('\'')).unwrap_or("/nonexistent");
    match ctx.state_of(address).as_deref() {
        Some("live") => format!(
            "( {} ) <&0 & s=$!; while kill -0 $s 2>/dev/null && [ ! -e '{mark}' ]; do sleep 0.2; done; \
             if [ -e '{mark}' ]; then kill $s 2>/dev/null; printf '\\r\\n[hc] '; cat '{mark}'; printf '\\r\\n'; sleep 1; exit 1; fi",
            mosh_script(&ctx.scenario)
        ),
        Some("removed") | None => format!("printf '[hc] no terminal {address} (not_found)\\r\\n'; head -c 1 >/dev/null; exit 1"),
        Some(st) => format!("printf '[hc] {address} has {st}; nothing to attach\\r\\n'; head -c 1 >/dev/null; exit 1"),
    }
}

/// `mosh-server new` on loopback. The client's requested command is ignored, except for the
/// app's own `hc attach <address>`, which gets a fake attach (`attach_script`). With
/// --mosh-chaos the MOSH CONNECT line names a chaos relay's port instead of the server's.
async fn mosh_bootstrap(ctx: &Ctx, attach: Option<&str>) -> Vec<u8> {
    let script = match attach {
        Some(a) => attach_script(ctx, a),
        None => mosh_script(&ctx.scenario),
    };
    let ip = ctx.opts.bind_ip();
    let out = tokio::process::Command::new("mosh-server")
        .args(["new", "-i", &ip.to_string(), "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", &script])
        .env("LANG", "en_US.UTF-8")
        // No idle timeout: mosh-server counts "idle" from the client's last *new* state, so a
        // tab nobody types into (a background tab in a soak, a phone left for ten minutes) would
        // die after the timeout although the client heartbeats and acks the whole time. The
        // servers stop with testsshd instead (`mosh_pids`); a day is only the net for a
        // testsshd that was SIGKILLed.
        .env("MOSH_SERVER_NETWORK_TMOUT", "86400")
        .current_dir(&ctx.root)
        .output()
        .await;
    let text = match out {
        Ok(o) => String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned(),
        Err(e) => return format!("mosh-server: not found ({e})\n").into_bytes(),
    };
    // "[mosh-server detached, pid = 12345]"
    if let Some(pid) = text.split("detached, pid = ").nth(1).and_then(|r| r.split(']').next()).and_then(|p| p.trim().parse().ok()) {
        eprintln!("mosh-server pid {pid}");
        ctx.mosh_pids.lock().unwrap().push(pid);
    }
    let Some(profile) = &ctx.opts.mosh_chaos else { return text.into_bytes() };
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let mut it = line.trim().strip_prefix("MOSH CONNECT ").map(|r| r.split_whitespace()).into_iter().flatten();
        if let (Some(port), Some(key)) = (it.next().and_then(|p| p.parse::<u16>().ok()), it.next()) {
            let up = std::net::SocketAddr::new(ip, port);
            match udp_chaos::Relay::start(std::net::SocketAddr::new(ip, 0), up, profile.clone(), ctx.opts.chaos_seed).await {
                Ok(r) => {
                    eprintln!("mosh-chaos {profile}: {} -> {up}", r.addr());
                    out.push_str(&format!("MOSH CONNECT {} {key}\n", r.addr().port()));
                    ctx.relays.lock().unwrap().push(r);
                    continue;
                }
                Err(e) => eprintln!("mosh-chaos: {e}"),
            }
        }
        out.push_str(line);
    }
    out.into_bytes()
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        eprintln!("auth {user} {}", donut_ssh::fingerprint(key.public_key));
        if self.ctx.opts.reject_keys {
            return Ok(Auth::Reject { proceed_with_methods: None, partial_success: false });
        }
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
            if self.ctx.opts.no_hc || self.ctx.scenario.hc.is_none() {
                return missing_command(ch, s, "hc");
            }
            self.fake_hc.insert(ch, Vec::new());
            self.hc.lock().unwrap().channels.push(ch);
            return Ok(());
        }
        if cmd == donut_layout::GIT_ROOTS_COMMAND {
            self.fake_git.insert(ch, (Vec::new(), 0));
            return Ok(());
        }
        if self.ctx.diff_commands.contains(&cmd) {
            // One of the app's own diff commands for a scenario repo file: run it for real.
            let out = tokio::process::Command::new("/bin/sh").arg("-c").arg(&cmd).output().await;
            let (bytes, code) = match out {
                Ok(o) => ([o.stdout, o.stderr].concat(), o.status.code().unwrap_or(1) as u32),
                Err(e) => (format!("{e}\n").into_bytes(), 1),
            };
            s.data(ch, bytes)?;
            s.exit_status_request(ch, code)?;
            s.eof(ch)?;
            s.close(ch)?;
            return Ok(());
        }
        if cmd.contains("mosh-server new") {
            if self.ctx.opts.no_mosh {
                return missing_command(ch, s, "mosh-server");
            }
            let attach = attach_target(&cmd).filter(|_| self.ctx.scenario.hc.is_some() && !self.ctx.opts.no_hc);
            let text = mosh_bootstrap(&self.ctx, attach.as_deref()).await;
            s.data(ch, text)?;
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
            return Ok(());
        }
        if let Some(a) = attach_target(&cmd).filter(|_| self.ctx.scenario.hc.is_some() && !self.ctx.opts.no_hc) {
            return fake_attach(self.ctx.clone(), &a, ch, s);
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
                s.data(ch, git_line(*next, &dir, &self.ctx).into_bytes())?;
                *next += 1;
            }
            return Ok(());
        }
        if self.fake_hc.contains_key(&ch) {
            let buf = self.fake_hc.get_mut(&ch).unwrap();
            buf.extend_from_slice(data);
            let mut lines = Vec::new();
            while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                lines.push(buf.drain(..=i).collect::<Vec<u8>>());
            }
            for line in lines {
                fake_hc_reply(&String::from_utf8_lossy(&line), ch, s, self)?;
            }
            return Ok(());
        }
        let echo: Vec<u8> = data.iter().flat_map(|&b| if b == b'\r' { b"\r\n$ ".to_vec() } else { vec![b] }).collect();
        let line = self.shell_line.entry(ch).or_default();
        for &b in data {
            match b {
                b'\r' | b'\n' => line.clear(),
                0x7f | 0x08 => {
                    line.pop();
                }
                _ if line.len() < 4096 => line.push(b),
                _ => {}
            }
        }
        s.data(ch, echo)?;
        Ok(())
    }

    /// A closed `hc connect` stops being the events subscriber (its client went away).
    async fn channel_close(&mut self, ch: ChannelId, _: &mut Session) -> Result<(), Self::Error> {
        if self.fake_hc.remove(&ch).is_some() {
            let mut g = self.hc.lock().unwrap();
            if g.events == Some(ch) {
                g.events = None;
            }
        }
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
        let Ok(mut child) = tokio::process::Command::new("/usr/libexec/sftp-server")
            .args(["-d", self.ctx.root.to_str().unwrap()])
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
        self.sftp.insert(ch, Arc::new(tokio::sync::Mutex::new(stdin)));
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
        let mut out = format!("\r\n[resize {c}x{r}]\r\n$ ").into_bytes();
        out.extend_from_slice(self.shell_line.get(&ch).map_or(&[][..], |l| &l[..]));
        s.data(ch, out)?;
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    let opts = parse_opts();
    let root = sandbox_for(&opts);
    std::fs::create_dir_all(&root).unwrap_or_else(|e| usage(&format!("sandbox {}: {e}", root.display())));
    // Canonical, so paths in the scenario match what git and the sftp server report.
    let root = std::fs::canonicalize(&root).unwrap();
    let sc = scenario::load(&opts.scenario, &root).unwrap_or_else(|e| usage(&e.to_string()));
    sc.materialise(&root).unwrap_or_else(|e| usage(&e.to_string()));
    let diff_commands = sc.repo_files(&root).iter().filter_map(|p| donut_ffi::diff_command(p.to_str()?)).collect();
    let key = host_key(opts.host_key.as_deref());
    let pin = donut_ssh::fingerprint(key.public_key());
    let listener = tokio::net::TcpListener::bind((opts.bind_ip(), opts.port)).await.unwrap_or_else(|e| usage(&format!("bind: {e}")));
    let local = listener.local_addr().unwrap();
    let flags: BTreeMap<&str, String> = [
        ("reject-keys", opts.reject_keys.then(String::new)),
        ("no-hc", opts.no_hc.then(String::new)),
        ("no-mosh", opts.no_mosh.then(String::new)),
        ("drop-after", opts.drop_after.map(|d| format!("{}s", d.as_secs_f64()))),
        ("mosh-chaos", opts.mosh_chaos.as_ref().map(|p| p.to_string())),
        ("timeline-speed", (opts.timeline_speed != 1.0).then(|| opts.timeline_speed.to_string())),
        ("bind", opts.bind.map(|ip| ip.to_string())),
        ("handshake-delay", opts.handshake_delay.map(|d| format!("{}s", d.as_secs_f64()))),
        ("captive", opts.captive.map(|c| c.name().to_owned())),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k, v?)))
    .collect();
    println!("scenario {} sandbox {}", sc.name, root.display());
    if !flags.is_empty() {
        println!("flags {}", flags.iter().map(|(k, v)| if v.is_empty() { k.to_string() } else { format!("{k}={v}") }).collect::<Vec<_>>().join(" "));
    }
    println!("listening {local}");
    println!("pin {pin}");
    let config = Arc::new(server::Config { keys: vec![key], ..Default::default() });
    let ctx = Arc::new(Ctx { opts, scenario: sc, root, diff_commands, relays: Mutex::new(Vec::new()), states: Mutex::new(BTreeMap::new()), mosh_pids: Mutex::new(Vec::new()) });
    ctx.reset_states();
    // Stopped (SIGTERM from the scripts, Ctrl-C by hand): stop the mosh-servers it started.
    {
        let ctx = ctx.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            for pid in ctx.mosh_pids.lock().unwrap().iter() {
                let _ = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status();
            }
            std::process::exit(0);
        });
    }
    loop {
        let Ok((stream, _)) = listener.accept().await else { continue };
        let (config, ctx) = (config.clone(), ctx.clone());
        tokio::spawn(async move {
            if let Some(how) = ctx.opts.captive {
                return captive(stream, how).await;
            }
            if let Some(d) = ctx.opts.handshake_delay {
                // A slow host: the client has sent its version line; ours comes after the delay.
                tokio::time::sleep(d).await;
            }
            let Some(d) = ctx.opts.drop_after else {
                if let Ok(session) = server::run_stream(config, stream, Srv::new(ctx)).await {
                    let _ = session.await;
                }
                return;
            };
            // Flaky host: the session runs over an in-process pipe; after N seconds the TCP side
            // is simply closed, with no SSH goodbye, like a network that died (mosh lives on).
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let pump = tokio::spawn(async move {
                let (mut tcp, mut theirs) = (stream, theirs);
                let _ = tokio::io::copy_bidirectional(&mut tcp, &mut theirs).await;
            });
            let Ok(session) = server::run_stream(config, ours, Srv::new(ctx)).await else { return };
            tokio::spawn(session);
            if tokio::time::timeout(d, async { while !pump.is_finished() { tokio::time::sleep(Duration::from_millis(50)).await } }).await.is_err() {
                eprintln!("drop-after: dropping a connection after {}s", d.as_secs_f64());
                pump.abort();
            }
        });
    }
}
