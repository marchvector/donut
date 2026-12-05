//! `donut-notifier --dry-run` against a scenario timeline (#26): the real notifier binary, the
//! real testsshd fake hc, and OpenSSH in between. The notifier runs `hc connect` as it does on a
//! host (`$HOME/.local/bin` comes first on its PATH); there, a stand-in `hc` is `ssh` into one
//! multiplexed testsshd connection, so a re-subscribe after a gap reaches the same hc state, as
//! with a real hc. The test asserts the exact pushes printed, in order, and that nothing else
//! would be pushed.
//!
//! Needs the testsshd binary beside the notifier's (`cargo test --workspace` builds both).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// A process we started, killed by PID on drop.
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A scratch dir, removed on drop. Short: it holds an ssh ControlPath socket (104-byte limit).
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        // A counter as well as the clock: the tests start on parallel threads within the same
        // microsecond (macOS clock resolution), and two that shared a dir deleted each other's key
        // and ssh socket, so one notifier watched the other test's testsshd.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
        let p = std::env::temp_dir().join(format!("dn-{tag}-{}-{k}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn testsshd_bin() -> PathBuf {
    let p = Path::new(env!("CARGO_BIN_EXE_donut-notifier")).with_file_name("donut-testsshd");
    assert!(p.exists(), "{} is missing: run `cargo test --workspace` (or `cargo build -p donut-testsshd`) first", p.display());
    p
}

/// A testsshd serving `scenario`; returns it and its port.
fn testsshd(scenario: &str, dir: &Path) -> (Proc, u16) {
    let mut child = Command::new(testsshd_bin())
        .args(["--port", "0", "--scenario", scenario, "--no-mosh", "--sandbox"])
        .arg(dir.join("sandbox"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut port = 0;
    for l in lines.by_ref() {
        let l = l.unwrap();
        if let Some(p) = l.strip_prefix("listening 127.0.0.1:") {
            port = p.parse().unwrap();
        }
        if l.starts_with("pin ") {
            break;
        }
    }
    assert!(port != 0, "testsshd {scenario} did not start");
    std::thread::spawn(move || for _ in lines {});
    (Proc(child), port)
}

fn ssh_opts(sock: &Path, port: u16) -> Vec<String> {
    ["-F", "/dev/null", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
     "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o"]
        .iter()
        .map(|s| s.to_string())
        .chain([format!("ControlPath={}", sock.display()), "-p".into(), port.to_string()])
        .collect()
}

/// One OpenSSH master connection to testsshd, and a `$HOME/.local/bin/hc` that runs the app's
/// exact `hc connect` command over it.
fn mux_and_fake_hc(dir: &Path, port: u16) -> Proc {
    let key = dir.join("id");
    // A key left by an earlier run makes ssh-keygen stop and ask "Overwrite (y/n)?".
    let _ = std::fs::remove_file(&key);
    let _ = std::fs::remove_file(dir.join("id.pub"));
    let _ = std::fs::remove_file(dir.join("cm"));
    let st = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key).status().unwrap();
    assert!(st.success(), "ssh-keygen");
    let sock = dir.join("cm");
    let master = Command::new("ssh")
        .args(ssh_opts(&sock, port))
        .arg("-i")
        .arg(&key)
        .args(["-o", "ControlMaster=yes", "-N", "donut@127.0.0.1"])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let master = Proc(master);
    let ready = Instant::now();
    loop {
        let ok = Command::new("ssh").args(ssh_opts(&sock, port)).args(["-O", "check", "donut@127.0.0.1"]).stderr(Stdio::null()).status();
        if ok.is_ok_and(|s| s.success()) {
            break;
        }
        assert!(ready.elapsed() < Duration::from_secs(15), "the ssh master to testsshd never came up");
        std::thread::sleep(Duration::from_millis(100));
    }
    let bin = dir.join("home/.local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(dir.join("connect"), donut_hc::connect_command()).unwrap();
    let quoted: Vec<String> = ssh_opts(&sock, port).iter().map(|a| format!("'{a}'")).collect();
    let script = format!(
        "#!/bin/sh\nexec ssh {} -o ControlMaster=no donut@127.0.0.1 \"$(cat '{}')\"\n",
        quoted.join(" "),
        dir.join("connect").display()
    );
    let hc = bin.join("hc");
    std::fs::write(&hc, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hc, std::fs::Permissions::from_mode(0o755)).unwrap();
    master
}

/// What `--dry-run` printed in `run_for`: stdout lines with when they came, and all of stderr.
struct Run {
    out: Vec<(Duration, String)>,
    err: String,
}

impl Run {
    fn pushes(&self) -> Vec<(Duration, Value)> {
        self.out
            .iter()
            .filter_map(|(t, l)| l.strip_prefix("WOULD PUSH: ").map(|p| (*t, serde_json::from_str(p).expect("a push is its JSON payload"))))
            .collect()
    }
}

fn dry_run(scenario: &str, run_for: Duration) -> Run {
    let dir = Dir::new("nt");
    let (_sshd, port) = testsshd(scenario, &dir.0);
    let _master = mux_and_fake_hc(&dir.0, port);
    let mut child = Command::new(env!("CARGO_BIN_EXE_donut-notifier"))
        .arg("--dry-run")
        .env("HOME", dir.0.join("home"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let t0 = Instant::now();
    let out = Arc::new(Mutex::new(Vec::new()));
    let err = Arc::new(Mutex::new(String::new()));
    let (o, e) = (out.clone(), err.clone());
    let so = child.stdout.take().unwrap();
    let se = child.stderr.take().unwrap();
    std::thread::spawn(move || BufReader::new(so).lines().map_while(Result::ok).for_each(|l| o.lock().unwrap().push((t0.elapsed(), l))));
    std::thread::spawn(move || BufReader::new(se).lines().map_while(Result::ok).for_each(|l| e.lock().unwrap().push_str(&(l + "\n"))));
    let notifier = Proc(child);
    std::thread::sleep(run_for);
    drop(notifier);
    std::thread::sleep(Duration::from_millis(100));
    let out = out.lock().unwrap().clone();
    let err = err.lock().unwrap().clone();
    Run { out, err }
}

/// The payload donut-notifier pushes for one agent (route `dry-run`).
fn push(name: &str, body: &str, badge: u32, address: &str) -> Value {
    json!({
        "aps": {"alert": {"title": name, "body": body}, "sound": "default", "badge": badge,
                "thread-id": "donut-needs-you", "interruption-level": "time-sensitive"},
        "donut": {"route": "dry-run", "address": address},
    })
}

/// Already blocked at start: no push. A flap inside the quiet period: one push. Each agent has its
/// own quiet period, and one blocked at start pushes when it blocks again. Badges count every
/// blocked agent at that moment. A shell is never an agent.
#[test]
fn dry_run_pushes_exactly_the_new_blocks_of_a_timeline() {
    let scenario = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/push-timeline.json");
    let run = dry_run(scenario, Duration::from_millis(6500));
    let ctx = format!("stdout {:?}\nstderr {}", run.out, run.err);
    assert_eq!(run.out.first().map(|l| l.1.as_str()), Some("watching 3 agents (1 blocked now; those don't alert)"), "{ctx}");
    let pushes: Vec<Value> = run.pushes().into_iter().map(|p| p.1).collect();
    assert_eq!(
        pushes,
        vec![
            push("flapper", "flapper wants permission", 2, "t1"),
            push("helper", "helper has a question", 3, "t3"),
            push("waiter", "waiter needs you to sign in", 3, "t2"),
        ],
        "{ctx}"
    );
    assert!(!run.err.contains("gap"), "no gap in this timeline: {ctx}");
    // t3 (an agent) set the title "Your bank: enter PIN" before it blocked: its push above is
    // named by its folder, and the title is in no line at all.
    assert!(!run.out.iter().any(|l| l.1.contains("Your bank")), "titles never reach a push: {ctx}");
}

/// testsshd's `live` scenario: builder blocks at 2 s; reviewer's block at 3 s is never sent, so
/// the 4 s event shows a gap and the notifier re-subscribes; the fresh snapshot shows reviewer
/// blocked, which must push (once, with builder already working again: badge 1), and builder,
/// still inside its quiet period and no longer blocked, must not push again. The dropped 10 s
/// event, revealed by the 11 s heartbeat, is a second gap that pushes nothing.
#[test]
fn dry_run_recovers_a_gap_in_the_live_scenario() {
    let run = dry_run("live", Duration::from_millis(15_000));
    let ctx = format!("stdout {:?}\nstderr {}", run.out, run.err);
    assert_eq!(run.out.first().map(|l| l.1.as_str()), Some("watching 2 agents (0 blocked now; those don't alert)"), "{ctx}");
    let pushes = run.pushes();
    let payloads: Vec<&Value> = pushes.iter().map(|p| &p.1).collect();
    assert_eq!(
        payloads,
        vec![&push("builder", "builder has a question", 1, "t1"), &push("reviewer", "reviewer wants permission", 1, "t2")],
        "{ctx}"
    );
    assert!(pushes[0].0 >= Duration::from_millis(1900) && pushes[0].0 < Duration::from_millis(4000), "builder at ~2 s: {ctx}");
    assert!(pushes[1].0 >= Duration::from_millis(5900), "reviewer only after the 4 s gap and the 2 s back-off: {ctx}");
    assert_eq!(run.err.matches("event gap").count(), 2, "the gaps at 4 s and 11 s: {ctx}");
    assert_eq!(run.out.iter().filter(|l| l.1.starts_with("watching")).count(), 1, "one watch across re-subscribes: {ctx}");
}
