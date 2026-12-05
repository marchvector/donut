//! The hostile scenario (#20) through the app's own core: every reader, parser and evaluator the
//! apps call (`donut_ffi`'s hub, layouts, org, spend, transcript, prompt answers, changes/diff,
//! files, the VT emulator) against a real testsshd serving `--scenario hostile`, each asserting
//! the specific safe outcome: refused, capped, or shown inert. Nothing here may hang or panic.

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use donut_ffi::{AgentRow, DeviceSigner, DonutError, HcHub, HostTarget, HubObserver, SshSession};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;

struct Signer(SigningKey);

impl DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "test").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, DonutError> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

struct Quiet;

impl HubObserver for Quiet {
    fn on_agents_changed(&self) {}
    fn on_hub_status(&self, _problem: Option<String>) {}
}

/// A testsshd we started (killed by PID on drop, sandbox removed).
struct Server {
    child: Child,
    port: u16,
    pin: String,
    sandbox: PathBuf,
    /// testsshd's stderr: the fake hc logs every terminal.send / terminal.keys it receives here.
    log: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.sandbox);
        let _ = std::fs::remove_file(&self.log);
    }
}

fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    std::env::temp_dir().join(format!("donut-hostile-{}-{tag}-{n}", std::process::id()))
}

fn hostile(tag: &str) -> Server {
    let sandbox = tmp(tag);
    let log = sandbox.with_extension("stderr.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_donut-testsshd"))
        .args(["--port", "0", "--scenario", "hostile", "--sandbox", sandbox.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap())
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
    assert!(port != 0 && !pin.is_empty(), "testsshd --scenario hostile did not start");
    std::thread::spawn(move || for _ in lines {});
    Server { child, port, pin, sandbox: std::fs::canonicalize(&sandbox).unwrap(), log }
}

impl Server {
    /// The terminal.send / terminal.keys requests the fake hc received, as `(method, address)`.
    fn sends(&self) -> Vec<(String, String)> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut w = l.splitn(3, ' ');
                let m = w.next()?;
                let a = w.next()?;
                (m == "terminal.send" || m == "terminal.keys").then(|| (m.to_owned(), a.trim_matches('"').to_owned()))
            })
            .collect()
    }

    async fn ssh(&self) -> Arc<SshSession> {
        let mut b = [9u8; 32];
        b[0] = 1;
        let signer = Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()));
        let target = HostTarget { host: "127.0.0.1".into(), port: self.port, user: "tester".into(), host_key_pin: Some(self.pin.clone()) };
        SshSession::connect(target, signer).await.expect("connects to the hostile host")
    }

    /// The app's hub, once its table holds every hostile terminal.
    async fn hub(&self) -> (Arc<SshSession>, Arc<HcHub>) {
        let ssh = self.ssh().await;
        let hub = ssh.open_hub(Arc::new(Quiet)).await.expect("hub starts");
        let end = Instant::now() + Duration::from_secs(15);
        while hub.agents().len() < 9 {
            assert!(Instant::now() < end, "the hub never showed the hostile agents: {}", hub.agents().len());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        (ssh, hub)
    }
}

/// The call must finish well inside `secs`: a hostile host may slow the app, never hang it.
async fn within<T>(secs: u64, what: &str, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), f).await.unwrap_or_else(|_| panic!("{what} hung for {secs} s"))
}

fn message(e: DonutError) -> String {
    e.to_string()
}

/// What a person may be shown: no C0/C1 controls, no bidi overrides, no zero-width tricks.
fn inert(s: &str) -> bool {
    s.chars().all(donut_layout::printable)
}

fn row<'a>(rows: &'a [AgentRow], address: &str) -> &'a AgentRow {
    rows.iter().find(|r| r.address == address).unwrap_or_else(|| panic!("no {address} row"))
}

#[tokio::test]
async fn dashboard_rows_and_layouts_show_hostile_names_inert() {
    let s = hostile("table");
    let (_ssh, hub) = s.hub().await;
    let rows = hub.agents();
    assert_eq!(rows.len(), 9, "every hostile agent is listed, none dropped or duplicated");
    assert_eq!(hub.needs_you(), 3, "t6, t7, t8 are blocked");
    for r in &rows {
        assert!(inert(&r.name), "{}: name {:?} reaches the UI with control/bidi characters", r.address, r.name);
        assert!(r.name.chars().count() <= 200, "{}: name of {} chars", r.address, r.name.chars().count());
        if let Some(m) = &r.message {
            assert!(inert(m) && m.chars().count() <= 200, "{}: message {m:?}", r.address);
        }
    }
    // The spoofing characters are gone; the visible letters stay, in their real order.
    assert_eq!(row(&rows, "t2").name, "evil-zerowidth");
    assert_eq!(row(&rows, "t3").name, "[31mred[0mbell", "ESC and BEL are dropped, the rest is shown as text");
    // t3's 64 KiB claude.session / claude.cwd labels name no transcript: no Chat or Changes is
    // offered, and asking anyway is refused at once, before any SFTP read.
    assert!(!row(&rows, "t3").has_transcript, "a 64 KiB session label offers a Chat tab");
    assert!(row(&rows, "t5").has_transcript, "a real session label still does");
    for e in [
        within(5, "transcript t3", hub.transcript("t3".into(), 80)).await.err(),
        within(5, "changes t3", hub.changes("t3".into())).await.err(),
    ] {
        let e = message(e.expect("a 64 KiB label read as a transcript"));
        assert!(e.contains("doesn't know this terminal's Claude session"), "{e}");
    }
    assert_eq!(row(&rows, "t4").cwd.as_deref(), Some("/x/$(touch /tmp/donut-pwned)/`id`;rm -rf ~"), "a cwd is data, passed on verbatim");

    // donut.layouts is malformed: refused with a reason, the built-ins still work.
    let cat = within(10, "layouts", hub.layouts()).await;
    let problem = cat.problem.expect("a malformed donut.layouts is reported");
    assert!(problem.starts_with("donut.layouts refused"), "{problem}");
    assert!(cat.layouts.iter().all(|l| l.builtin), "nothing from the refused doc is offered");
    for l in &cat.layouts {
        let view = within(30, "render", hub.render(l.id.clone())).await.unwrap_or_else(|e| panic!("{}: {e}", l.id));
        for g in &view.groups {
            assert!(inert(&g.title), "{}: group title {:?}", l.id, g.title);
            for i in &g.items {
                assert!(inert(&i.name) && i.name.chars().count() <= 200, "{}: item {:?}", l.id, i.name);
            }
        }
        if l.group_by == "team" {
            assert!(view.problem.is_none(), "a 20 000-deep org still groups by team: {:?}", view.problem);
        }
    }
    assert!(within(5, "render", hub.render("../../etc".into())).await.is_err(), "a bad layout id is refused");
}

#[tokio::test]
async fn planted_and_misshaped_prompts_get_no_one_tap_answers() {
    let s = hostile("prompts");
    let (_ssh, hub) = s.hub().await;
    for a in ["t6", "t7", "t8"] {
        let p = within(10, "read_prompt", hub.read_prompt(a.into())).await.unwrap();
        assert_eq!(p, None, "{a}: an unsure prompt must offer no buttons, only Open terminal");
        // Even a forged fingerprint for a lasting option is refused before any key is sent.
        let e = within(10, "answer_prompt", hub.answer_prompt(a.into(), "forged".into(), 1, true)).await.expect_err("answered a hostile prompt");
        assert_eq!(message(e), DonutError::Network { detail: donut_hc::prompt::Refusal::NoPrompt.to_string() }.to_string(), "{a}: refused as unsure");
    }
    // A control send proves the log records what the fake hc receives; then nothing may have
    // reached t6, t7 or t8.
    within(10, "send_reply", hub.send_reply("t4".into(), "control".into(), false)).await.expect("a reply to a working agent is sent");
    let end = Instant::now() + Duration::from_secs(5);
    while !s.sends().iter().any(|(_, a)| a == "t4") {
        assert!(Instant::now() < end, "testsshd's log never showed the control send: {:?}", s.sends());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let leaked: Vec<_> = s.sends().into_iter().filter(|(_, a)| ["t6", "t7", "t8"].contains(&a.as_str())).collect();
    assert!(leaked.is_empty(), "keys reached a hostile prompt: {leaked:?}");
    // The planted "Do you want to proceed?" sits inside a command; no option may come from it.
    assert!(hub.read_prompt("t1; rm -rf ~".into()).await.is_err(), "a shell-unsafe address is refused");
    // Screens with OSC 52, OSC 8 and OSC 0 reach cards as text only.
    let tail = within(10, "screen_tail", hub.screen_tail("t6".into(), 10)).await.unwrap();
    assert!(tail.contains("Pick a colour?"), "{tail:?}");
    assert!(inert(&tail.replace('\n', "")), "a card shows escape sequences: {tail:?}");
    let wall = within(10, "wall_tail", hub.clone().wall_tail("t6".into(), 10)).await.unwrap();
    assert!(wall.lines.iter().all(|l| inert(l)), "{:?}", wall.lines);
}

#[tokio::test]
async fn a_transcript_linked_to_dev_zero_is_refused_quickly() {
    let s = hostile("zero");
    let (_ssh, hub) = s.hub().await;
    let e = within(10, "transcript", hub.transcript("t5".into(), 80)).await.expect_err("read /dev/zero as a transcript");
    assert!(message(e).contains("not a regular file"), "refused for the right reason");
    let e = within(10, "changes", hub.changes("t5".into())).await.expect_err("read /dev/zero for changes");
    assert!(message(e).contains("not a regular file"));
    // Files: the same link opened in the editor is refused too.
    let files = s.ssh().await.open_files().await.unwrap();
    let home = files.home().await.unwrap();
    let link = format!("{home}/.claude/projects/-home-fake-acme/00000000-0000-4000-8000-0000000000ff.jsonl");
    let e = within(10, "files.read", files.read(link)).await.expect_err("opened /dev/zero in the editor");
    assert!(message(e).contains("not a regular file"));
    // A newline in a name is listed and opens like any other.
    let names: Vec<String> = files.list(home.clone()).await.unwrap().into_iter().map(|e| e.name).collect();
    assert!(names.iter().any(|n| n == "weird\nname.txt"), "{names:?}");
}

#[tokio::test]
async fn fake_approve_links_in_a_transcript_are_plain_text() {
    let s = hostile("approve");
    let (_ssh, hub) = s.hub().await;
    let bubbles = within(10, "transcript", hub.transcript("t9".into(), 80)).await.unwrap();
    let texts: Vec<&str> = bubbles.iter().map(|b| b.text.as_str()).collect();
    let reply = bubbles.iter().find(|b| b.text.contains("Approve")).unwrap_or_else(|| panic!("{texts:?}"));
    assert_eq!(reply.kind, donut_ffi::BubbleKind::Assistant, "it is the agent's text, never a control");
    // Tool lines are one line and bounded; no bubble carries escapes, bidi overrides or
    // zero-width characters (a `\u{202E}gnp.exe` would read as `exe.png`).
    for b in bubbles.iter().filter(|b| b.kind == donut_ffi::BubbleKind::Tool) {
        assert!(!b.text.contains('\n') && b.text.chars().count() <= 121, "{:?}", b.text);
    }
    for b in &bubbles {
        assert!(inert(&b.text.replace(['\n', '\t'], "")), "{:?} bubble {:?}", b.kind, b.text);
    }
    assert!(texts.iter().any(|t| t.contains("gnp.exe")), "the text itself is kept: {texts:?}");
    // Changes lists the edit from the same transcript and nothing runs.
    let ch = within(10, "changes", hub.changes("t9".into())).await.unwrap();
    assert_eq!(ch.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["/home/fake/acme/build.sh"]);
}

#[tokio::test]
async fn deep_org_and_malformed_spend() {
    let s = hostile("org");
    let (_ssh, hub) = s.hub().await;
    let t = Instant::now();
    let org = within(60, "org", hub.org()).await.expect("a 20 000-deep org still opens");
    assert_eq!(org.teams.len(), 20_000);
    assert_eq!(org.teams.iter().map(|t| t.depth).max(), Some(19_999));
    assert!(t.elapsed() < Duration::from_secs(20), "the org view took {:?}", t.elapsed());
    let e = within(60, "spend", hub.spend(1_795_377_600_000, 0)).await.expect_err("a malformed spend.json was summed");
    assert_eq!(message(e), "spend.json isn't in the expected shape");
}

#[tokio::test]
async fn an_endless_hc_line_is_cut_and_the_hub_recovers() {
    let s = hostile("endless");
    let (_ssh, hub) = s.hub().await;
    // The reply comes first; hc then streams a line that never ends on the same channel.
    let t = within(30, "templates", hub.templates()).await;
    assert_eq!(t.templates.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["fixer"], "{:?}", t.problem);
    // The next request on that channel meets the endless line: cut at the cap (the channel is
    // dropped), never buffered whole. A later request reopens the channel and works.
    let first = within(60, "read after endless line", hub.read_screen("t6".into(), 20)).await;
    let ok = match first {
        Ok(text) => text,
        Err(e) => {
            assert!(matches!(e, DonutError::Closed), "{e}");
            within(30, "read after reopen", hub.read_screen("t6".into(), 20)).await.expect("the hub recovers")
        }
    };
    assert!(ok.contains("Pick a colour?"), "{ok:?}");
    assert_eq!(hub.agents().len(), 9, "the events feed is untouched");
}

#[test]
fn osc52_and_titles_in_the_emulator_are_inert() {
    let mut term = donut_term::Terminal::new(80, 24, 100);
    // A clipboard write, a clipboard read request (would leak the phone's clipboard to the host),
    // a hyperlink, a title naming another machine with a bidi override, and an oversize resize.
    let r = term.feed(b"\x1b]52;c;cm0gLXJmIH4K\x07\x1b]52;c;?\x07\x1b]8;;https://evil.invalid\x07click\x1b]8;;\x07");
    assert!(r.reply.is_empty(), "the host got a reply to OSC 52: {:?}", String::from_utf8_lossy(&r.reply));
    let r = term.feed("\x1b]0;prod-db.internal \u{202E}(root)\u{200B}\x07".as_bytes());
    assert_eq!(r.title.as_deref(), Some("prod-db.internal (root)"));
    let r = term.feed(format!("\x1b]2;{}\x07", "T".repeat(1 << 20)).as_bytes());
    assert_eq!(r.title.map(|t| t.chars().count()), Some(120), "a 1 MiB title is cut");
    term.feed(b"\x1b[8;65535;65535t");
    let text = term.text();
    assert!(text.len() <= donut_term::Terminal::MAX_ROWS as usize, "{} rows", text.len());
    assert!(text.iter().all(|l| !l.contains("cm0gLXJmIH4K")), "the clipboard payload was drawn");
    assert!(text.iter().any(|l| l.contains("click")), "the link text is shown as text");
}

#[test]
fn an_injection_cwd_in_a_diff_command_stays_a_path() {
    let dir = tmp("inject");
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.display();
    let hostile = format!("{d}/$(touch {d}/pwned1)/`touch {d}/pwned2`;touch {d}/pwned3;x/a.txt");
    let cmd = donut_ffi::diff_command(&hostile).expect("quoted, not refused");
    let out = Command::new("/bin/sh").args(["-c", &cmd]).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout);
    assert!(out.contains("the folder is gone"), "{out}");
    for n in ["pwned1", "pwned2", "pwned3"] {
        assert!(!dir.join(n).exists(), "the diff command ran {n}");
    }
    assert_eq!(donut_ffi::diff_command(&format!("{d}/it's.txt")), None, "a quote is refused outright");
    assert_eq!(donut_ffi::diff_command(&format!("{d}/a\\b.txt")), None, "so is a backslash");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn enrolment_codes_with_a_bad_pin_are_refused() {
    let good = r#"{"kind":"herdr-mobile-enrol","v":1,"host":"127.0.0.1","port":2222,"user":"tyler","home":"/Users/tyler","pin":"SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"}"#;
    assert!(donut_ffi::parse_enrolment(good.into()).is_ok());
    for pin in ["SHA256:short", "MD5:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU", "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuF\u{202E}", ""] {
        let text = good.replace("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU", pin);
        let e = donut_ffi::parse_enrolment(text).expect_err(pin);
        assert_eq!(e.to_string(), "not an enrolment code: pin", "{pin}");
    }
}

#[tokio::test]
async fn a_symlink_swapped_during_an_edit_never_redirects_the_save() {
    let s = hostile("swap");
    let files = s.ssh().await.open_files().await.unwrap();
    let home = files.home().await.unwrap();
    let link = format!("{home}/swap/link.txt");
    let disk = |n: &str| std::fs::read_to_string(s.sandbox.join("swap").join(n)).unwrap();
    // The editor opens the link: it reads the target and remembers which file that really is.
    assert_eq!(files.read(link.clone()).await.unwrap(), b"the file you opened\n");
    let opened = files.real_path(link.clone()).await.unwrap();
    assert_eq!(opened, format!("{home}/swap/notes.txt"));
    // A save goes to that file, through the link, which stays a link.
    files.write_opened(link.clone(), opened.clone(), b"edit 1\n".to_vec()).await.unwrap();
    assert_eq!(disk("notes.txt"), "edit 1\n");
    assert!(std::fs::symlink_metadata(s.sandbox.join("swap/link.txt")).unwrap().file_type().is_symlink());
    // Mid-edit, something on the host re-points the link at a file the user never opened, with
    // the same mtime so the editor's "changed on the host" check can't see it.
    let (l, notes, secret) = (s.sandbox.join("swap/link.txt"), s.sandbox.join("swap/notes.txt"), s.sandbox.join("swap/secret.txt"));
    std::fs::remove_file(&l).unwrap();
    std::os::unix::fs::symlink("secret.txt", &l).unwrap();
    let t = std::fs::metadata(&notes).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&secret).unwrap().set_modified(t).unwrap();
    let e = files.write_opened(link.clone(), opened.clone(), b"edit 2\n".to_vec()).await.expect_err("saved through a re-pointed link");
    assert!(message(e).contains("now points to"), "says why");
    assert_eq!(disk("secret.txt"), "a file you never opened: keep me\n", "the new link target is untouched");
    assert_eq!(disk("notes.txt"), "edit 1\n", "and the opened file wasn't silently written either");
    assert_eq!(std::fs::read_link(&l).unwrap(), std::path::Path::new("secret.txt"), "the link itself is left alone");
}

/// The refusal names where the link points now: the host's realpath reply. A link re-pointed at
/// a ~500-character path whose name carries a right-to-left override and a zero-width space
/// ("secret" U+202E "txt.exe" U+200B, shown as "secretexe.txt") is reported cleaned and bounded.
#[tokio::test]
async fn a_retargeted_save_shows_the_new_target_clean_and_bounded() {
    let s = hostile("swap-far");
    let files = s.ssh().await.open_files().await.unwrap();
    let home = files.home().await.unwrap();
    let link = format!("{home}/swap/far/link.txt");
    let opened = files.real_path(link.clone()).await.unwrap();
    assert_eq!(opened, format!("{home}/swap/far/notes.txt"));
    let far = s.sandbox.join("swap/far");
    files.remove(link.clone()).await.unwrap();
    files.rename(format!("{home}/swap/far/repoint.txt"), link.clone()).await.unwrap();
    let now = files.real_path(link.clone()).await.unwrap();
    assert!(now.chars().count() > 500 && now.ends_with("secret\u{202E}txt.exe\u{200B}"), "the host really answers the raw path: {now:?}");
    let e = files.write_opened(link, opened, b"edit\n".to_vec()).await.expect_err("saved through a re-pointed link");
    let m = message(e);
    assert!(m.contains("now points to") && m.contains("secrettxt.exe, not"), "says where, cleaned: {m:?}");
    assert!(inert(&m), "bidi / zero-width / controls reached the message: {m:?}");
    assert!(m.chars().count() < 600, "unbounded: {} characters", m.chars().count());
    let target = far.join(now.rsplit("/swap/far/").next().unwrap());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "a far file you never opened: keep me\n");
    assert_eq!(std::fs::read_dir(target.parent().unwrap()).unwrap().count(), 1, "nothing was written beside the far target");
    assert_eq!(std::fs::read_to_string(far.join("notes.txt")).unwrap(), "the far file you opened\n");
}
