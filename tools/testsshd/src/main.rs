//! Dev-only SSH server for exercising the app shells and bindings without touching a real
//! sshd: accepts ANY public key, echoes a fake shell, serves a fake hc and an SFTP sandbox from a
//! scenario (docs/TESTING.md). Binds loopback only. Never ship or expose it, except as the
//! locked-down `--demo` host for App Review (DEMO.md, src/demo.rs): one user, no commands but the
//! app's own, SFTP confined to the sandbox, forwards only to `--demo-forward`, connection limits
//! and timeouts. Only `--demo` may `--bind` beyond loopback.
//!
//! Usage: donut-testsshd [PORT] [--port N] [--scenario NAME|PATH[#host]] [--sandbox DIR]
//!          [--host-key PATH|generate] [--reject-keys] [--no-hc] [--no-mosh]
//!          [--drop-after SECONDS] [--mosh-chaos PROFILE[:k=v,...]] [--chaos-seed N]
//!          [--timeline-speed X] [--bind 127.0.0.1|::1] [--handshake-delay SECONDS]
//!          [--captive http|http-close|garbage]
//!          [--demo] [--demo-user NAME] [--demo-forward HOST:PORT]... [--demo-limit KEY=VALUE]...
//! Port 0 picks a free port. Prints `scenario …`, `listening ADDR:PORT` (`[::1]:PORT` with
//! `--bind ::1`), then `pin …` once it accepts connections.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use donut_testsshd::demo::{self, Gate, Limits, SftpFilter};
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
    /// The App Review demo host (src/demo.rs): everything below applies only with it.
    demo: bool,
    /// The one user a demo host lets in (any key).
    demo_user: String,
    /// Where a demo host lets the app forward a port to (nothing by default).
    demo_forward: Vec<(String, u16)>,
    limits: Limits,
    /// mosh-server's UDP ports on a demo host (`-p LOW:HIGH`), so a firewall can open just those.
    mosh_ports: Option<(u16, u16)>,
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
         [--handshake-delay SECONDS] [--captive http|http-close|garbage] \
         [--demo] [--demo-user NAME] [--demo-forward HOST:PORT]... [--demo-limit KEY=VALUE]...\n\
         demo limits: {}\nscenarios: {}\nchaos profiles: {}",
        DEMO_LIMIT_KEYS.join(", "),
        scenario::builtin_names().join(", "),
        udp_chaos::PROFILES.join(", ")
    );
    std::process::exit(2)
}

fn parse_opts() -> Opts {
    let mut o = Opts { port: 2222, scenario: "default".into(), chaos_seed: 1, timeline_speed: 1.0, demo_user: "demo".into(), ..Default::default() };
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
                // Checked once every flag is read: only --demo may listen beyond this machine.
                o.bind = Some(ip);
            }
            "--handshake-delay" => {
                let s: f64 = val().parse().unwrap_or_else(|_| usage("--handshake-delay needs seconds"));
                o.handshake_delay = Some(Duration::from_secs_f64(s.max(0.0)));
            }
            "--captive" => o.captive = Some(Captive::parse(&val()).unwrap_or_else(|| usage("--captive is http, http-close or garbage"))),
            "--demo" => o.demo = true,
            "--demo-user" => o.demo_user = val(),
            "--demo-forward" => {
                let v = val();
                let fwd = v.rsplit_once(':').and_then(|(h, p)| Some((h.to_owned(), p.parse::<u16>().ok()?)));
                match fwd {
                    Some((h, p)) if (h == "127.0.0.1" || h == "localhost") && p != 0 => o.demo_forward.push((h, p)),
                    _ => usage("--demo-forward is 127.0.0.1:PORT (a port on the demo host itself)"),
                }
            }
            "--demo-limit" => {
                let v = val();
                let (k, x) = v.split_once('=').unwrap_or_else(|| usage("--demo-limit is KEY=VALUE"));
                set_limit(&mut o, k, x).unwrap_or_else(|e| usage(&e));
            }
            "-h" | "--help" => usage("help"),
            p if !p.starts_with('-') => o.port = p.parse().unwrap_or_else(|_| usage(&format!("not a port: {p}"))),
            _ => usage(&format!("unknown flag {a}")),
        }
    }
    check_demo(&mut o).unwrap_or_else(|e| usage(&e));
    o
}

const DEMO_LIMIT_KEYS: [&str; 12] = ["max_conns", "max_conns_per_ip", "conns_per_ip_per_min", "max_channels", "max_mosh",
    "login_timeout", "idle_timeout", "max_session", "mosh_idle", "max_line", "max_sftp_packet", "mosh_ports"];

/// One `--demo-limit KEY=VALUE` (counts, sizes in bytes, timeouts in seconds, ports LOW:HIGH).
fn set_limit(o: &mut Opts, k: &str, v: &str) -> Result<(), String> {
    let n = || v.parse::<usize>().ok().filter(|n| *n > 0).ok_or(format!("--demo-limit {k} needs a positive number"));
    let secs = || v.parse::<f64>().ok().filter(|s| *s > 0.0 && s.is_finite()).map(Duration::from_secs_f64)
        .ok_or(format!("--demo-limit {k} needs seconds"));
    let l = &mut o.limits;
    match k {
        "max_conns" => l.max_conns = n()?,
        "max_conns_per_ip" => l.max_conns_per_ip = n()?,
        "conns_per_ip_per_min" => l.conns_per_ip_per_min = n()?,
        "max_channels" => l.max_channels = n()?,
        "max_mosh" => l.max_mosh = n()?,
        "login_timeout" => l.login_timeout = secs()?,
        "idle_timeout" => l.idle_timeout = secs()?,
        "max_session" => l.max_session = secs()?,
        "mosh_idle" => l.mosh_idle = secs()?,
        "max_line" => l.max_line = n()?,
        "max_sftp_packet" => l.max_sftp_packet = n()?,
        "mosh_ports" => {
            let r = v.split_once(':').and_then(|(a, b)| Some((a.parse::<u16>().ok()?, b.parse::<u16>().ok()?)));
            o.mosh_ports = Some(r.filter(|(a, b)| *a > 0 && a <= b).ok_or("--demo-limit mosh_ports is LOW:HIGH")?);
        }
        _ => return Err(format!("unknown --demo-limit {k} (one of {})", DEMO_LIMIT_KEYS.join(", "))),
    }
    Ok(())
}

/// What `--demo` requires and refuses; and without it, the old rule that nothing listens beyond
/// loopback.
fn check_demo(o: &mut Opts) -> Result<(), String> {
    if !o.demo {
        if o.bind.is_some_and(|ip| !ip.is_loopback()) {
            return Err("--bind must be a loopback address (127.0.0.1 or ::1); only --demo may listen beyond it".into());
        }
        if !o.demo_forward.is_empty() || o.mosh_ports.is_some() {
            return Err("--demo-forward and --demo-limit need --demo".into());
        }
        return Ok(());
    }
    // The fixture key's private half is in this public repo: anyone could pose as the host.
    if o.host_key.is_none() {
        return Err("--demo needs --host-key PATH (kept across restarts, so the fingerprint in the review notes holds)".into());
    }
    let test_only = [
        ("--reject-keys", o.reject_keys),
        ("--drop-after", o.drop_after.is_some()),
        ("--mosh-chaos", o.mosh_chaos.is_some()),
        ("--handshake-delay", o.handshake_delay.is_some()),
        ("--captive", o.captive.is_some()),
        ("--timeline-speed", o.timeline_speed != 1.0),
    ];
    if let Some((flag, _)) = test_only.iter().find(|(_, on)| *on) {
        return Err(format!("{flag} is a test flag; not with --demo"));
    }
    if o.demo_user.is_empty() || !o.demo_user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("--demo-user needs a plain name (letters, digits, - or _)".into());
    }
    if o.sandbox.is_none() {
        return Err("--demo needs --sandbox DIR (a folder only the demo uses; it is wiped and refilled at start)".into());
    }
    let hi = 60000 + o.limits.max_mosh.min(5000) as u16;
    o.mosh_ports.get_or_insert((60001, hi));
    Ok(())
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
    /// Admission control for `--demo` (unused otherwise).
    gate: Gate,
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
    sftp: std::collections::HashMap<ChannelId, SftpChan>,
    /// Port-forward channels: their bytes belong to the Channel stream, not the fake shell.
    tunnels: HashSet<ChannelId>,
    /// Fake `GIT_ROOTS_COMMAND` channels: partial stdin line and the next output index.
    fake_git: std::collections::HashMap<ChannelId, (Vec<u8>, usize)>,
    /// The worktree command's stdin so far (fakes/worktree.rs), answered at its EOF.
    fake_worktree: std::collections::HashMap<ChannelId, Vec<u8>>,
    /// Fakes that answer once stdin ends (fakes::stdin_fake): the fake and the stdin so far.
    fake_stdin: std::collections::HashMap<ChannelId, (donut_testsshd::fakes::StdinFake, Vec<u8>)>,
    /// Fake hc state shared by this connection's `hc connect` channels (fake_run.rs).
    hc: fake_run::Shared<ChannelId>,
    /// The plain shell's unfinished input line, redrawn after a window change as a real line
    /// editor does on SIGWINCH (so text typed across a resize still reads as one line).
    shell_line: std::collections::HashMap<ChannelId, Vec<u8>>,
    /// Fake guided-setup steps (fakes/setup.rs): waiting for their stdin, or streaming.
    setup: donut_testsshd::fakes::setup::Channels,
    /// Channels opened so far (`--demo` caps them).
    channels: usize,
    /// Set once the client has logged in (`--demo` drops a connection that hasn't in time).
    authed: Arc<std::sync::atomic::AtomicBool>,
}

/// An sftp subsystem channel: the sftp-server child's stdin and, on a demo host, the filter its
/// requests pass first and the queue its refusals go out on (with sftp-server's own replies).
struct SftpChan {
    stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
    filter: Option<(SftpFilter, tokio::sync::mpsc::UnboundedSender<Vec<u8>>)>,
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
        Srv { ctx, fake_hc: Default::default(), sftp: Default::default(), tunnels: Default::default(), fake_git: Default::default(), fake_worktree: Default::default(), fake_stdin: Default::default(), hc,
            shell_line: Default::default(), setup: Default::default(), channels: 0, authed: Default::default() }
    }
}

/// What the git lookup says about a cwd: inside the sandbox, ask real git (the scenario's repos
/// are real); elsewhere the scenario's `git` map (a dir prefix → branch) answers.
fn git_line(i: usize, dir: &str, ctx: &Ctx) -> String {
    let root = ctx.root.to_str().unwrap_or("");
    let inside = if ctx.opts.demo {
        // Resolved, so `root/../..` or a link can't take git out of the sandbox.
        demo::confine(&ctx.root, dir.as_bytes()).is_some_and(|p| !demo::in_git_dir(&p))
    } else {
        dir == root || dir.starts_with(&format!("{root}/"))
    };
    if inside {
        let run = |args: &[&str]| {
            let mut git = std::process::Command::new("git");
            git.arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").env("GIT_CONFIG_NOSYSTEM", "1");
            demo_git_env(ctx, &mut git);
            git.output()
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

/// On a demo host git reads no config but the repo's own (which SFTP can't write: `.git` is
/// refused): not a `~/.gitconfig` a reviewer could upload to the sandbox.
fn demo_git_env(ctx: &Ctx, cmd: &mut std::process::Command) {
    if ctx.opts.demo {
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("HOME", "/nonexistent").env("GIT_TERMINAL_PROMPT", "0");
    }
}

/// The mosh-servers this testsshd started that are still running.
fn live_mosh(ctx: &Ctx) -> usize {
    let mut pids = ctx.mosh_pids.lock().unwrap();
    // SAFETY: kill with signal 0 only checks that the process exists.
    pids.retain(|&p| unsafe { libc::kill(p as libc::pid_t, 0) } == 0);
    pids.len()
}

/// The sftp-server to run behind the subsystem: macOS's, or a Linux distribution's.
fn sftp_server_path() -> Option<&'static str> {
    ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/libexec/openssh/sftp-server", "/usr/lib/ssh/sftp-server"]
        .into_iter()
        .find(|p| Path::new(p).exists())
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
    if let Some(out) = donut_testsshd::fakes::herdr::handle(&req, ch, &srv.ctx.scenario, hc) {
        return out.into_iter().try_for_each(|(c, line)| s.data(c, line.into_bytes()));
    }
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

/// A fake program's whole answer (fakes/): its stdout and exit status, then the channel ends.
fn answer(ch: ChannelId, s: &mut Session, (out, code): (Vec<u8>, u32)) -> Result<(), russh::Error> {
    s.data(ch, out)?;
    s.exit_status_request(ch, code)?;
    s.eof(ch)?;
    s.close(ch)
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
    if ctx.opts.demo && live_mosh(ctx) >= ctx.opts.limits.max_mosh {
        return b"mosh-server: the demo host is busy (too many sessions); try again in a few minutes\n".to_vec();
    }
    let mut cmd = tokio::process::Command::new("mosh-server");
    cmd.args(["new", "-i", &ip.to_string()]);
    if let Some((lo, hi)) = ctx.opts.mosh_ports {
        cmd.args(["-p", &format!("{lo}:{hi}")]);
    }
    let out = cmd
        .args(["-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c", &script])
        .env("LANG", "en_US.UTF-8")
        // No idle timeout: mosh-server counts "idle" from the client's last *new* state, so a
        // tab nobody types into (a background tab in a soak, a phone left for ten minutes) would
        // die after the timeout although the client heartbeats and acks the whole time. The
        // servers stop with testsshd instead (`mosh_pids`); a day is only the net for a
        // testsshd that was SIGKILLed.
        .env("MOSH_SERVER_NETWORK_TMOUT", if ctx.opts.demo { ctx.opts.limits.mosh_idle.as_secs().max(1).to_string() } else { "86400".into() })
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

impl Srv {
    /// Count a new channel; false once a demo connection has used its share.
    fn take_channel(&mut self) -> bool {
        self.channels += 1;
        let ok = !self.ctx.opts.demo || self.channels <= self.ctx.opts.limits.max_channels;
        if !ok {
            eprintln!("demo: refused channel {} (limit {})", self.channels, self.ctx.opts.limits.max_channels);
        }
        ok
    }
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        eprintln!("auth {user} {}", donut_ssh::fingerprint(key.public_key));
        if self.ctx.opts.reject_keys || (self.ctx.opts.demo && user != self.ctx.opts.demo_user) {
            return Ok(Auth::Reject { proceed_with_methods: None, partial_success: false });
        }
        self.authed.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(Auth::Accept)
    }

    async fn channel_open_session(&mut self, _: Channel<Msg>, reply: server::ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        if !self.take_channel() {
            return Ok(()); // dropped unanswered: refused
        }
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
        if let Some(out) = donut_testsshd::fakes::herdr::exec(&cmd, &self.ctx.scenario) {
            return answer(ch, s, out);
        }
        if let Some(r) = self.setup.exec(&self.ctx.scenario, donut_testsshd::fakes::setup::global(), &cmd, ch, s) {
            return r;
        }
        if cmd == donut_ffi::probe_command() {
            return answer(ch, s, donut_testsshd::fakes::probe::output(&self.ctx.scenario));
        }
        if let Some(out) = donut_testsshd::fakes::cswap::answer(&self.ctx.scenario, &cmd) {
            return answer(ch, s, out);
        }
        if donut_testsshd::fakes::worktree::is_command(&cmd) {
            self.fake_worktree.insert(ch, Vec::new());
            return Ok(());
        }
        if let Some(fake) = donut_testsshd::fakes::stdin_fake(&cmd) {
            self.fake_stdin.insert(ch, (fake, Vec::new()));
            return Ok(());
        }
        if cmd == donut_layout::GIT_ROOTS_COMMAND {
            self.fake_git.insert(ch, (Vec::new(), 0));
            return Ok(());
        }
        if self.ctx.diff_commands.contains(&cmd) {
            // One of the app's own diff commands for a scenario repo file: run it for real.
            let mut sh = std::process::Command::new("/bin/sh");
            sh.arg("-c").arg(&cmd);
            demo_git_env(&self.ctx, &mut sh);
            let out = tokio::process::Command::from(sh).output().await;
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
        if cmd.contains("mosh-server new") && (!self.ctx.opts.demo || cmd == donut_mosh::server_command(None) || attach_target(&cmd).is_some()) {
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
        if self.ctx.opts.demo {
            // Nothing but the app's own commands runs on a demo host.
            eprintln!("demo: refused exec {:?}", cmd.chars().take(200).collect::<String>());
            let name: String = cmd.split_whitespace().next().unwrap_or("command").chars().filter(|c| !c.is_control()).take(40).collect();
            return missing_command(ch, s, &name);
        }
        s.data(ch, format!("exec: {cmd}\n").into_bytes())?;
        s.exit_status_request(ch, 0)?;
        s.eof(ch)?;
        s.close(ch)?;
        Ok(())
    }

    async fn data(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
        if self.tunnels.contains(&ch) || self.setup.data(ch, data) {
            return Ok(());
        }
        if let Some(chan) = self.sftp.get_mut(&ch) {
            use tokio::io::AsyncWriteExt;
            let stdin = chan.stdin.clone();
            let Some((filter, replies)) = &mut chan.filter else {
                let _ = stdin.lock().await.write_all(data).await;
                return Ok(());
            };
            for v in filter.feed(data) {
                match v {
                    demo::Verdict::Forward(p) => {
                        let _ = stdin.lock().await.write_all(&p).await;
                    }
                    demo::Verdict::Reply(p) => {
                        let _ = replies.send(p);
                    }
                    demo::Verdict::Close => {
                        self.sftp.remove(&ch);
                        s.close(ch)?;
                        return Ok(());
                    }
                }
            }
            return Ok(());
        }
        let max_line = if self.ctx.opts.demo { self.ctx.opts.limits.max_line } else { usize::MAX };
        if let Some(buf) = self.fake_worktree.get_mut(&ch) {
            // Kept to one byte past the cap, so the fake still sees it was too long.
            let room = (donut_testsshd::fakes::worktree::MAX_INPUT + 1).saturating_sub(buf.len());
            buf.extend_from_slice(&data[..data.len().min(room)]);
            return Ok(());
        }
        if let Some((_, buf)) = self.fake_stdin.get_mut(&ch) {
            let room = donut_testsshd::fakes::MAX_STDIN.saturating_sub(buf.len());
            buf.extend_from_slice(&data[..data.len().min(room)]);
            return Ok(());
        }
        if let Some((buf, next)) = self.fake_git.get_mut(&ch) {
            buf.extend_from_slice(data);
            if buf.len() > max_line && !buf.contains(&b'\n') {
                buf.clear(); // a line too long to be a path: dropped
            }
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
            if buf.len() > max_line && !buf.contains(&b'\n') {
                buf.clear(); // longer than any request the app sends: dropped
            }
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
        self.setup.close(ch);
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
        if let Some(input) = self.fake_worktree.remove(&ch) {
            let root = self.ctx.root.clone();
            let out = tokio::task::spawn_blocking(move || donut_testsshd::fakes::worktree::answer(&root, &input)).await.unwrap_or_default();
            return answer(ch, s, (out, 0));
        }
        if let Some((fake, stdin)) = self.fake_stdin.remove(&ch) {
            return answer(ch, s, fake(&self.ctx.scenario, &stdin));
        }
        self.setup.eof(donut_testsshd::fakes::setup::global(), ch, s)?;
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
        if self.ctx.opts.demo && !demo::forward_allowed(&self.ctx.opts.demo_forward, host, port) {
            eprintln!("demo: refused forward to {host}:{port}");
            return Ok(());
        }
        if !self.take_channel() {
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
        let Some(server) = sftp_server_path() else {
            s.channel_failure(ch)?;
            return Ok(());
        };
        let Ok(mut child) = tokio::process::Command::new(server)
            .args(["-d", self.ctx.root.to_str().unwrap()])
            .current_dir(&self.ctx.root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        else {
            s.channel_failure(ch)?;
            return Ok(());
        };
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take().unwrap()));
        let mut stdout = child.stdout.take().unwrap();
        let handle = s.handle();
        if self.ctx.opts.demo {
            // sftp-server's replies, as whole packets, and the filter's refusals share one queue,
            // so a refusal never lands inside a reply.
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
            let filter = SftpFilter::new(self.ctx.root.clone(), self.ctx.opts.limits.max_sftp_packet);
            self.sftp.insert(ch, SftpChan { stdin, filter: Some((filter, tx.clone())) });
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut framer = demo::Framer::default();
                let mut buf = vec![0u8; 32768];
                while let Ok(n) = stdout.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    for p in framer.feed(&buf[..n]) {
                        if tx.send(p).is_err() {
                            return;
                        }
                    }
                }
                drop(child);
            });
            let h = handle.clone();
            tokio::spawn(async move {
                while let Some(p) = rx.recv().await {
                    if h.data(ch, p).await.is_err() {
                        break;
                    }
                }
                let _ = h.close(ch).await;
            });
            s.channel_success(ch)?;
            return Ok(());
        }
        self.sftp.insert(ch, SftpChan { stdin, filter: None });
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
    let mut config = server::Config { keys: vec![key], ..Default::default() };
    if opts.demo {
        println!("demo user {} limits {:?} forwards {:?} mosh ports {:?}", opts.demo_user, opts.limits, opts.demo_forward, opts.mosh_ports);
        config.inactivity_timeout = Some(opts.limits.idle_timeout);
        config.keepalive_interval = Some(Duration::from_secs(30));
        config.max_auth_attempts = 3;
        config.auth_rejection_time = Duration::from_secs(1);
    }
    let config = Arc::new(config);
    let gate = Gate::new(opts.limits.clone());
    let ctx = Arc::new(Ctx { opts, scenario: sc, root, diff_commands, relays: Mutex::new(Vec::new()), states: Mutex::new(BTreeMap::new()),
        mosh_pids: Mutex::new(Vec::new()), gate });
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
        let Ok((stream, peer)) = listener.accept().await else { continue };
        let (config, ctx) = (config.clone(), ctx.clone());
        if ctx.opts.demo {
            tokio::spawn(demo_connection(config, ctx, stream, peer));
            continue;
        }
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

/// One connection to a demo host: admitted by the gate (its slot held until it ends), dropped if
/// it hasn't finished the handshake and logged in within the login timeout, and after the
/// longest session whatever it is doing. Idle connections are russh's inactivity timeout.
async fn demo_connection(config: Arc<server::Config>, ctx: Arc<Ctx>, stream: tokio::net::TcpStream, peer: std::net::SocketAddr) {
    let _ticket = match ctx.gate.admit(peer.ip(), std::time::Instant::now()) {
        Ok(t) => t,
        Err(why) => {
            eprintln!("demo: refused a connection from {} ({why:?})", peer.ip());
            return; // dropped: the client sees the connection close before any SSH
        }
    };
    let limits = ctx.opts.limits.clone();
    let srv = Srv::new(ctx.clone());
    let authed = srv.authed.clone();
    let Ok(Ok(session)) = tokio::time::timeout(limits.login_timeout, server::run_stream(config, stream, srv)).await else { return };
    let handle = session.handle();
    let login = async {
        tokio::time::sleep(limits.login_timeout).await;
        if authed.load(std::sync::atomic::Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        _ = session => return,
        _ = login => eprintln!("demo: {} didn't log in within {:?}", peer.ip(), limits.login_timeout),
        _ = tokio::time::sleep(limits.max_session) => eprintln!("demo: {} reached the session limit", peer.ip()),
    }
    let _ = handle.disconnect(russh::Disconnect::ByApplication, "demo host limit".into(), "en".into()).await;
}
