//! The app's real dashboard feed (`donut_ffi::HcHub`, through `SshSession::open_hub`) against
//! testsshd's fake hc in the #22 scenarios: an older and a newer hc, a newer hc's unknown fields
//! and event types, a restart mid-session, terminals removed or finished while someone views
//! them (with a fake `hc attach` over SSH and mosh), and 1,000 terminals under churn.

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use donut_ffi::{AgentRow, DonutError, HcHub, HostTarget, HubObserver, SshSession, TerminalObserver, TerminalSession};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;
use serde_json::json;

struct Signer(SigningKey);

impl donut_ffi::DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "test").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, DonutError> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

fn signer() -> Arc<dyn donut_ffi::DeviceSigner> {
    let mut b = [9u8; 32];
    b[0] = 2;
    Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))
}

/// A testsshd we started (killed by PID on drop).
struct Server {
    child: Child,
    port: u16,
    pin: String,
    sandbox: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.sandbox);
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    std::env::temp_dir().join(format!("donut-testsshd-hub-{}-{tag}-{n}", std::process::id()))
}

fn start(tag: &str, args: &[&str]) -> Server {
    let sandbox = tmp(tag);
    let mut child = Command::new(env!("CARGO_BIN_EXE_donut-testsshd"))
        .args(["--port", "0", "--sandbox", sandbox.to_str().unwrap()])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut port, mut pin) = (0, String::new());
    for l in lines.by_ref() {
        let l = l.unwrap();
        if let Some(p) = l.strip_prefix("listening 127.0.0.1:") {
            port = p.parse().unwrap();
        }
        if let Some(p) = l.strip_prefix("pin ") {
            pin = p.to_owned();
            break;
        }
    }
    assert!(port != 0 && !pin.is_empty(), "testsshd {args:?} did not start");
    std::thread::spawn(move || for _ in lines {});
    Server { child, port, pin, sandbox }
}

impl Server {
    async fn ssh(&self) -> Arc<SshSession> {
        let t = HostTarget { host: "127.0.0.1".into(), port: self.port, user: "tester".into(), host_key_pin: Some(self.pin.clone()) };
        SshSession::connect(t, signer()).await.expect("ssh connects")
    }
}

/// What the hub told the app: every status (problem or healthy) and how many redraws.
#[derive(Default)]
struct Watch {
    statuses: Mutex<Vec<(Instant, Option<String>)>>,
    changes: AtomicU64,
}

impl HubObserver for Watch {
    fn on_agents_changed(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
    }
    fn on_hub_status(&self, problem: Option<String>) {
        self.statuses.lock().unwrap().push((Instant::now(), problem));
    }
}

impl Watch {
    fn problems(&self) -> Vec<String> {
        self.statuses.lock().unwrap().iter().filter_map(|(_, p)| p.clone()).collect()
    }
    fn healthy_now(&self) -> bool {
        self.statuses.lock().unwrap().last().is_some_and(|(_, p)| p.is_none())
    }
}

async fn open_hub(s: &Server) -> (Arc<SshSession>, Arc<HcHub>, Arc<Watch>) {
    let ssh = s.ssh().await;
    let watch = Arc::new(Watch::default());
    let hub = ssh.open_hub(watch.clone()).await.expect("hub opens");
    (ssh, hub, watch)
}

/// Poll `f` every 20 ms until it holds or `secs` pass; true when it held.
async fn until(secs: f64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f()
}

/// CPU time this thread has used (see donut-hc's skew tests).
fn cpu() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime only writes the timespec it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

fn row<'a>(agents: &'a [AgentRow], name: &str) -> Option<&'a AgentRow> {
    agents.iter().find(|a| a.name == name)
}

fn message(e: DonutError) -> String {
    match e {
        DonutError::Network { detail } => detail,
        other => other.to_string(),
    }
}

// ------------------------------------------------------------------ startup

/// The hub opens with its table filled: the first `agents()` after `open_hub` is hc's list, with
/// no redraw needed. On a host with no timeline (multi-host#beta) a list that waited for the
/// first `on_agents_changed` stayed empty for good when the app missed that one call.
#[tokio::test]
async fn the_hub_opens_with_its_agents_already_listed() {
    let s = start("beta-open", &["--scenario", "multi-host#beta"]);
    for i in 0..10 {
        let (_ssh, hub, _w) = open_hub(&s).await;
        let names: Vec<String> = hub.agents().into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["beta-builder", "beta-tester"], "open {i}: the first read after open_hub");
        assert_eq!(hub.needs_you(), 1, "open {i}");
        hub.stop();
    }
}

// ------------------------------------------------------------------ version skew

#[tokio::test]
async fn older_and_newer_hc_are_refused_with_a_clear_message() {
    for scenario in ["older-hc", "newer-hc"] {
        let s = start(scenario, &["--scenario", scenario]);
        let ssh = s.ssh().await;
        let e = ssh.open_hub(Arc::new(Watch::default())).await.err().unwrap_or_else(|| panic!("{scenario}: the hub opened"));
        let m = message(e);
        assert!(m.contains("protocol generation"), "{scenario}: says what is wrong: {m:?}");
        assert!(!m.contains("unsupported_generation"), "{scenario}: hc's error kind is not a message: {m:?}");
        // The host is still usable: the shell works.
        assert_eq!(ssh.exec("uname".into()).await.unwrap().trim_end(), "exec: uname");
    }
}

#[tokio::test]
async fn a_newer_hc_that_still_speaks_generation_one_is_used() {
    let s = start("future-gen", &["--scenario", "future-hc"]);
    let (_ssh, hub, _) = open_hub(&s).await;
    assert!(until(5.0, || hub.agents().len() == 3).await, "agents: {:?}", hub.agents().iter().map(|a| &a.name).collect::<Vec<_>>());
    hub.stop();
}

/// A newer hc sends unknown fields, words, event types and notifications. The dashboard never
/// goes blank, never reports trouble or resubscribes, and the known events around the unknown
/// ones still land on time.
#[tokio::test]
async fn unknown_data_never_blanks_the_dashboard_or_resubscribes() {
    let s = start("future", &["--scenario", "future-hc"]);
    let (_ssh, hub, watch) = open_hub(&s).await;
    let t0 = Instant::now();
    assert!(until(2.0, || !hub.agents().is_empty()).await, "the dashboard never filled");
    // Watch every 20 ms for the whole timeline (2.7 s) and a bit: never empty.
    let mut empty_at = None;
    let mut blocked_by: Option<Duration> = None;
    while t0.elapsed() < Duration::from_millis(4000) {
        let agents = hub.agents();
        if agents.is_empty() && empty_at.is_none() {
            empty_at = Some(t0.elapsed());
        }
        if blocked_by.is_none() && row(&agents, "navigator").is_some_and(|a| a.blocked) {
            blocked_by = Some(t0.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(empty_at, None, "the agent list went blank");
    assert_eq!(watch.problems(), Vec::<String>::new(), "unknown data made the hub report trouble (and resubscribe)");
    let agents = hub.agents();
    let names: Vec<&str> = agents.iter().map(|a| a.name.as_str()).collect();
    assert!(names.contains(&"newcomer"), "the created event after the unknown ones landed: {names:?}");
    assert_eq!(row(&agents, "dreamer").map(|a| a.state.as_str()), Some("working"), "a status event with extra keys landed");
    assert_eq!(row(&agents, "asker").map(|a| a.blocked), Some(false));
    assert!(!names.contains(&"sleeper"), "an unknown terminal state is not a live agent");
    // The question was sent at 2.7 s; seen promptly, not after a resubscribe's backoff.
    let by = blocked_by.expect("navigator never turned blocked");
    assert!(by < Duration::from_millis(3500), "navigator's question showed only after {by:?}");
    hub.stop();
}

// ------------------------------------------------------------------ restart

/// hc restarts at 6.1 s after two earlier gaps. The hub must be back within about a second of
/// backoff (not the growing backoff of the earlier gaps), with builder at its new address.
#[tokio::test]
async fn a_restart_mid_session_recovers_quickly_with_the_new_addresses() {
    let s = start("restart", &["--scenario", "restart"]);
    let (_ssh, hub, watch) = open_hub(&s).await;
    let t0 = Instant::now();
    // Pinned before the restart: builder at t1.
    assert!(until(3.0, || hub.agents().len() == 2).await);
    assert_eq!(hub.pinned("t1".into(), "builder".into()).map(|r| r.name), Some("builder".into()));
    let blocked = until(12.0, || row(&hub.agents(), "builder").is_some_and(|a| a.blocked)).await;
    let took = t0.elapsed();
    assert!(blocked, "builder never showed its post-restart question; statuses: {:?}", watch.problems());
    // Restart at 6.1 s, question at 6.7 s: allow the first retry's second and some slack.
    assert!(took < Duration::from_millis(6100 + 2500), "back only {took:?} after subscribing (restart at 6.1 s)");
    // The two gaps (0.7 s, 2.7 s) report problems of their own; the restart's must be a new
    // one, after them: hc's channel ending, not a gap.
    let statuses = watch.statuses.lock().unwrap().clone();
    let (early, late): (Vec<_>, Vec<_>) = statuses.iter().filter_map(|(at, p)| Some((*at, p.clone()?))).partition(|(at, _)| *at < t0 + Duration::from_millis(4500));
    let gaps = early.iter().filter(|(_, p)| p == "hc event gap; resubscribing").count();
    assert_eq!(gaps, 2, "the two gaps before the restart: {early:?}");
    assert_eq!(late.first().map(|(_, p)| p.as_str()), Some("hc events channel closed"), "the restart was reported: {late:?}");
    assert!(until(2.0, || watch.healthy_now()).await, "the hub still reports trouble: {:?}", watch.problems());
    let agents = hub.agents();
    assert_eq!(row(&agents, "builder").map(|a| a.address.as_str()), Some("t2"), "builder's new address");
    assert_eq!(row(&agents, "reviewer").map(|a| a.address.as_str()), Some("t1"));
    // A pin follows the agent by name, never onto the agent now at its old address.
    let pin = hub.pinned("t1".into(), "builder".into()).expect("builder pin resolves");
    assert_eq!((pin.address.as_str(), pin.blocked), ("t2", true));
    // Requests work on the first try after the restart (their old channel died with hc).
    let screen = hub.read_screen("t2".into(), 40).await.expect("Peek after a restart");
    assert!(screen.starts_with("fake screen of t2"), "{screen}");
    let prompt = hub.read_prompt("t2".into()).await.expect("read_prompt after a restart");
    assert!(prompt.is_some(), "builder's question offers its answers");
    hub.stop();
}

// ------------------------------------------------------------------ removed / finished

#[derive(Default)]
struct Term {
    exit: Mutex<Option<Option<u32>>>,
    updates: AtomicU64,
    ended: AtomicBool,
}

impl TerminalObserver for Term {
    fn on_update(&self) {
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
    fn on_title(&self, _: String) {}
    fn on_bell(&self) {}
    fn on_exit(&self, exit_status: Option<u32>) {
        *self.exit.lock().unwrap() = Some(exit_status);
        self.ended.store(true, Ordering::SeqCst);
    }
    fn on_connection(&self, _: Option<u32>) {}
}

fn screen(t: &TerminalSession) -> String {
    t.text().join("\n")
}

/// mosh-server is required: a missing one fails the test rather than passing it unrun, unless
/// DONUT_ALLOW_NO_MOSH=1 says skipping is intended (a machine that can't install mosh).
fn have_mosh() -> bool {
    if Command::new("mosh-server").arg("--version").output().is_ok() {
        return true;
    }
    assert!(
        std::env::var_os("DONUT_ALLOW_NO_MOSH").is_some(),
        "mosh-server is not installed: brew install mosh, or set DONUT_ALLOW_NO_MOSH=1 to skip the mosh tests"
    );
    eprintln!("mosh-server not installed; skipping (DONUT_ALLOW_NO_MOSH=1)");
    false
}

/// doomed (t1) is removed at 2 s (12 s at speed 6) while its terminal is open over SSH; the
/// attach ends with hc's note, the dashboard drops it, and every request about it fails cleanly.
#[tokio::test]
async fn a_terminal_removed_while_viewed_ends_cleanly() {
    let s = start("removed", &["--scenario", "removed", "--timeline-speed", "6"]);
    let (ssh, hub, watch) = open_hub(&s).await;
    assert!(until(3.0, || row(&hub.agents(), "doomed").is_some()).await);
    let obs = Arc::new(Term::default());
    let term = ssh.open_terminal(80, 24, Some(hub.attach_command(Some("t1".into()))), obs.clone()).await.unwrap();
    assert!(until(3.0, || screen(&term).contains("[hc] attached to t1")).await, "{}", screen(&term));
    assert!(until(5.0, || row(&hub.agents(), "doomed").is_none()).await, "doomed is still listed");
    assert!(until(3.0, || obs.ended.load(Ordering::SeqCst)).await, "the attach outlived its terminal");
    assert!(until(2.0, || screen(&term).contains("[hc] t1 was removed")).await, "{}", screen(&term));
    assert_eq!(*obs.exit.lock().unwrap(), Some(Some(1)));
    // Asking about it now: errors, never a panic or another terminal's data.
    let e = message(hub.read_screen("t1".into(), 40).await.unwrap_err());
    assert!(e.contains("not_found"), "{e}");
    assert!(hub.read_prompt("t1".into()).await.unwrap().is_none());
    assert!(hub.transcript("t1".into(), 10).await.is_err());
    assert!(hub.pinned("t1".into(), "doomed".into()).is_none(), "a pin of a removed agent resolves to nothing");
    assert!(hub.choices("t1".into()).await.unwrap().is_empty());
    // A removal is a normal event: no trouble reported, the rest of the list intact.
    assert_eq!(watch.problems(), Vec::<String>::new());
    assert!(row(&hub.agents(), "survivor").is_some());
    hub.stop();
}

/// wrapped-up (t6) finishes at 2.33 s (14 s at speed 6) while attached under mosh.
#[tokio::test]
async fn a_terminal_finished_while_viewed_over_mosh_says_so() {
    if !have_mosh() {
        eprintln!("mosh-server not installed; skipping");
        return;
    }
    let s = start("finished-mosh", &["--scenario", "removed", "--timeline-speed", "6"]);
    let (ssh, hub, _) = open_hub(&s).await;
    let obs = Arc::new(Term::default());
    let term = ssh.open_mosh(80, 24, Some(hub.attach_command(Some("t6".into()))), obs.clone()).await.unwrap();
    assert!(until(5.0, || screen(&term).contains("donut mosh ok")).await, "the live attach shows the shell: {}", screen(&term));
    assert!(until(8.0, || screen(&term).contains("[hc] t6 has finished")).await, "{}", screen(&term));
    assert!(until(2.0, || row(&hub.agents(), "wrapped-up").is_none()).await, "a finished agent left the list");
    let pin = hub.pinned("t6".into(), "wrapped-up".into()).expect("a pin of a finished agent shows it as ended");
    assert_eq!(pin.state, "finished");
    term.end();
    hub.stop();
}

/// Attaching to a terminal that has already finished (t5), or was removed, is refused with hc's
/// note, over SSH and under mosh; the hub never lists them as live agents.
#[tokio::test]
async fn attaching_to_a_finished_or_removed_terminal_is_refused() {
    let s = start("finished", &["--scenario", "removed", "--timeline-speed", "6"]);
    let (ssh, hub, _) = open_hub(&s).await;
    assert!(until(3.0, || !hub.agents().is_empty()).await);
    assert!(row(&hub.agents(), "finished-job").is_none(), "a finished terminal is not a live agent");
    let obs = Arc::new(Term::default());
    let term = ssh.open_terminal(80, 24, Some(hub.attach_command(Some("t5".into()))), obs.clone()).await.unwrap();
    assert!(until(3.0, || obs.ended.load(Ordering::SeqCst)).await, "attach to a finished terminal didn't end");
    assert!(until(2.0, || screen(&term).contains("[hc] t5 has finished; nothing to attach")).await, "{}", screen(&term));
    assert_eq!(*obs.exit.lock().unwrap(), Some(Some(1)));
    // Peek still reads a finished terminal (hc keeps it until it's removed).
    assert!(hub.read_screen("t5".into(), 10).await.unwrap().contains("All done."));
    // After doomed's removal, attaching to it is refused as not_found.
    assert!(until(5.0, || row(&hub.agents(), "doomed").is_none()).await);
    let obs = Arc::new(Term::default());
    let term = ssh.open_terminal(80, 24, Some(hub.attach_command(Some("t1".into()))), obs.clone()).await.unwrap();
    assert!(until(3.0, || screen(&term).contains("[hc] no terminal t1 (not_found)")).await, "{}", screen(&term));
    if have_mosh() {
        let obs = Arc::new(Term::default());
        let term = ssh.open_mosh(80, 24, Some(hub.attach_command(Some("t5".into()))), obs).await.unwrap();
        assert!(until(5.0, || screen(&term).contains("[hc] t5 has finished; nothing to attach")).await, "{}", screen(&term));
        term.end();
    }
    hub.stop();
}

// ------------------------------------------------------------------ scale

/// 1,000 terminals / 200 agents, then 600 status events at 60 a second (speed 3). The hub fills
/// promptly, the app's per-redraw calls stay inside a frame, nothing resubscribes, and the end
/// state matches the server's.
#[tokio::test]
async fn scale_stays_responsive_under_churn() {
    let s = start("scale", &["--scenario", "scale", "--timeline-speed", "3"]);
    let t0 = Instant::now();
    let (_ssh, hub, watch) = open_hub(&s).await;
    assert!(until(10.0, || hub.agents().len() == 200).await, "only {} agents", hub.agents().len());
    let filled = t0.elapsed();
    assert!(filled < Duration::from_secs(5), "1,000 terminals took {filled:?} to show");
    assert_eq!(hub.needs_you(), 20);
    // While the churn runs (1 s .. 11 s): what HubController.refresh does on every change.
    let mut times = Vec::new();
    let end = Instant::now() + Duration::from_secs(11);
    while Instant::now() < end {
        let one = cpu();
        let agents = hub.agents();
        let _ = hub.needs_you();
        times.push(cpu() - one);
        assert_eq!(agents.len(), 200);
        tokio::time::sleep(Duration::from_millis(16)).await;
    }
    // CPU time (not wall time, which a loaded machine inflates), 95th percentile.
    times.sort();
    let p95 = times[times.len() * 95 / 100];
    assert!(p95 < Duration::from_millis(16), "agents() + needs_you() took {p95:?} (p95), over a frame");
    let render = Instant::now();
    let view = hub.render("kanban".into()).await.expect("kanban renders");
    assert!(render.elapsed() < Duration::from_secs(2), "kanban over 1,000 terminals took {:?}", render.elapsed());
    assert!(view.total >= 200);
    assert_eq!(watch.problems(), Vec::<String>::new(), "churn made the hub resubscribe");
    assert!(watch.changes.load(Ordering::SeqCst) >= 600, "every churn event redraws");
    // The end state is the server's: replay the scenario's timeline on its table.
    let sc = donut_testsshd::scenario::load("scale", &tmp("scale-replay")).unwrap();
    let h = sc.hc.unwrap();
    let mut server: donut_testsshd::fake_run::FakeHc<u8> = donut_testsshd::fake_run::FakeHc { table: h.terminals.clone(), ..Default::default() };
    for step in &h.timeline {
        if let donut_testsshd::scenario::StepKind::Event { terminal, kind, data, .. } = &step.what {
            server.apply(terminal, kind, data);
        }
    }
    let agents = hub.agents();
    for t in server.table.iter().take(200) {
        let a = agents.iter().find(|a| a.address == t["address"]).unwrap();
        assert_eq!(json!(a.state), t["status"]["state"], "{}", a.address);
    }
    hub.stop();
}

// ------------------------------------------------------------------ repos: Changes over real git

/// repos.json: alpha-agent's transcript edited src/app.py and wrote notes/new.md in the real
/// alpha repo. Changes lists both (newest first), and each diff comes from git in the sandbox.
#[tokio::test]
async fn repos_changes_list_the_transcripts_edits_with_real_diffs() {
    let s = start("repos-changes", &["--scenario", "repos"]);
    let (_ssh, hub, _) = open_hub(&s).await;
    assert!(until(5.0, || row(&hub.agents(), "alpha-agent").is_some_and(|a| a.has_transcript)).await, "alpha-agent offers no Changes");
    let ch = hub.changes("t1".into()).await.expect("changes");
    let names: Vec<&str> = ch.files.iter().map(|f| f.path.rsplit("/repos/").next().unwrap()).collect();
    assert_eq!(names, ["alpha/notes/new.md", "alpha/src/app.py"], "{:?}", ch.files);
    let app = ch.files.iter().find(|f| f.path.ends_with("src/app.py")).unwrap();
    let diff = hub.file_diff(app.path.clone()).await.expect("diff of app.py");
    let text: Vec<String> = diff.hunks.iter().flat_map(|h| &h.lines).map(|l| l.spans.iter().map(|s| s.text.as_str()).collect()).collect();
    assert!(text.iter().any(|l| l.contains("hello, donut")), "{text:?}");
    assert_eq!((diff.added, diff.removed), (2, 2), "{text:?}");
    hub.stop();
}
