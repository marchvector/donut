//! Every shipped scenario loads, materialises, and keeps its promises (`expect`) when the app's
//! own parsers and evaluators (donut-hc, donut-layout, donut-org) read it; schema errors are
//! refused with the path of the problem.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use donut_hc::prompt::Prompt;
use donut_hc::{Applied, HcTerminal, Message, Table};
use donut_org::{SpendDoc, TeamsDoc};
use donut_testsshd::fake_run::FakeHc;
use donut_testsshd::scenario::{self, load, load_str, Scenario, StepKind, BUILTIN_DIR, MARKER};
use serde_json::{json, Value};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("donut-testsshd-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(d).unwrap()
}

/// Every shipped scenario spec: plain names, and `name#host` for each host of a multi-host one.
fn all_specs() -> Vec<String> {
    let mut v = Vec::new();
    for name in scenario::builtin_names() {
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(BUILTIN_DIR).join(format!("{name}.json"))).unwrap()).unwrap();
        match raw.get("hosts").and_then(Value::as_object) {
            Some(hosts) => v.extend(hosts.keys().map(|h| format!("{name}#{h}"))),
            None => v.push(name),
        }
    }
    v
}

#[test]
fn ships_the_seven_scenarios_and_default() {
    let names = scenario::builtin_names();
    for want in ["default", "empty", "big-org", "needs-you", "live", "multi-host", "hostile", "repos", "store"] {
        assert!(names.iter().any(|n| n == want), "missing scenario {want}: {names:?}");
    }
}

fn terminals(sc: &Scenario) -> Vec<HcTerminal> {
    sc.hc.as_ref().map(|h| h.terminals.iter().map(|t| HcTerminal::from_value(t).expect("terminal parses")).collect()).unwrap_or_default()
}

fn table(sc: &Scenario) -> Table {
    let mut t = Table::default();
    if let Some(h) = &sc.hc {
        t.snapshot(h.seq, &h.terminals);
    }
    t
}

fn exp<'a>(sc: &'a Scenario, k: &str) -> Option<&'a Value> {
    sc.expect.get(k)
}

/// The `expect` keys [`check`] verifies, plus those other tests read (named beside them). Any other
/// key is a typo or an unchecked promise, and fails.
const CHECKED_KEYS: &[&str] = &[
    "hc", "agents", "blocked", "terminals", "churn_events", "host", "handshake", "one_tap", "no_one_tap", "lasting",
    "user_layouts", "teams", "members", "companies", "max_depth", "teams_depth", "spend", "repos", "dirty",
    "blocked_at_ms", "gaps_at_ms", "restart_at_ms", "removed_at_ms", "finished_at_ms", "finished",
];
/// Read by `scale_and_restart_scenarios_hold_what_they_promise`.
const READ_ELSEWHERE: &[&str] = &["renumbered"];

/// The app's readers over one scenario; panics with the scenario's name on a broken promise.
fn check(spec: &str) {
    let root = tmp(&spec.replace('#', "-"));
    let sc = load(spec, &root).unwrap_or_else(|e| panic!("{spec}: {e}"));
    assert!(!sc.description.is_empty(), "{spec}: describe the scenario");
    sc.materialise(&root).unwrap_or_else(|e| panic!("{spec}: {e}"));
    assert!(root.join(MARKER).exists());
    let name = &sc.name;
    let terms = terminals(&sc);
    let tab = table(&sc);

    let keys = sc.expect.as_object().unwrap_or_else(|| panic!("{name}: expect must be an object"));
    for k in keys.keys() {
        assert!(CHECKED_KEYS.contains(&k.as_str()) || READ_ELSEWHERE.contains(&k.as_str()), "{name}: expect.{k} is checked by nothing (a typo?)");
    }
    assert!(!keys.is_empty(), "{name}: a scenario promises something (expect is empty)");

    // hc: the table, blocked agents, and the one-tap prompt parser over every screen.
    if let Some(n) = exp(&sc, "hc") {
        assert_eq!(sc.hc.is_some(), n.as_bool().unwrap(), "{name}: hc");
    }
    if let Some(n) = exp(&sc, "terminals") {
        assert_eq!(sc.hc.as_ref().map_or(0, |h| h.terminals.len()) as u64, n.as_u64().unwrap(), "{name}: terminals");
    }
    if let Some(n) = exp(&sc, "churn_events") {
        assert_eq!(sc.hc.as_ref().map_or(0, |h| h.timeline.len()) as u64, n.as_u64().unwrap(), "{name}: timeline events");
    }
    // A host of a multi-host scenario is that host: its name, its README, its agents' homes.
    if let Some(host) = exp(&sc, "host").and_then(Value::as_str) {
        assert!(name.ends_with(&format!("#{host}")), "{name}: host {host}");
        let readme = std::fs::read_to_string(root.join("README.md")).unwrap_or_default();
        assert!(readme.starts_with(&format!("# {host}")), "{name}: README of {host}: {readme:?}");
        for t in &terms {
            if let Some(cwd) = &t.cwd {
                assert!(cwd.starts_with(&format!("/home/{host}/")), "{name}: {} works in {cwd}, not on {host}", t.address);
            }
        }
    }
    // The app's hello: generation 1 refused, or answered with another generation, is skew.
    if let Some(want) = exp(&sc, "handshake").and_then(Value::as_str) {
        use donut_testsshd::scenario::Hello;
        let h = sc.hc.as_ref().unwrap_or_else(|| panic!("{name}: a handshake needs hc"));
        let got = match h.hello(Some(donut_hc::GENERATION)) {
            Hello::Ok(r) if r["generation"].as_u64() == Some(donut_hc::GENERATION) => "ok",
            Hello::Ok(_) | Hello::Refused(_) => "unsupported",
        };
        assert_eq!(got, want, "{name}: handshake");
    }
    if let Some(n) = exp(&sc, "agents") {
        assert_eq!(tab.agents().len() as u64, n.as_u64().unwrap(), "{name}: live agents");
    }
    if let Some(n) = exp(&sc, "blocked") {
        assert_eq!(tab.agents().iter().filter(|t| t.is_blocked()).count() as u64, n.as_u64().unwrap(), "{name}: blocked agents");
    }
    let prompt_of = |addr: &str| {
        let h = sc.hc.as_ref()?;
        let t = terms.iter().find(|t| t.address == addr)?;
        let kind = t.status.as_ref().and_then(|s| s.kind.as_deref());
        Prompt::parse_for(h.screens.get(addr)?, kind)
    };
    for a in exp(&sc, "one_tap").and_then(Value::as_array).into_iter().flatten() {
        let a = a.as_str().unwrap();
        assert!(prompt_of(a).is_some(), "{name}: {a} should offer one-tap answers");
    }
    for a in exp(&sc, "no_one_tap").and_then(Value::as_array).into_iter().flatten() {
        let a = a.as_str().unwrap();
        assert!(prompt_of(a).is_none(), "{name}: {a} must not offer one-tap answers");
    }
    for (a, n) in exp(&sc, "lasting").and_then(Value::as_object).into_iter().flatten() {
        let p = prompt_of(a).unwrap_or_else(|| panic!("{name}: {a} has no prompt"));
        let o = p.options.iter().find(|o| o.n as u64 == n.as_u64().unwrap()).unwrap();
        assert!(o.lasting, "{name}: {a} option {} grants a lasting permission", o.n);
    }
    // Whatever the screen, parsing never panics.
    for s in sc.hc.iter().flat_map(|h| h.screens.values()) {
        let _ = Prompt::parse(s);
        let _ = donut_hc::focus::parse_choices(s);
    }

    // Layouts: the user doc through the app's strict parser, then every layout evaluated.
    let user = match sc.hc.as_ref().and_then(|h| h.docs.get("donut.layouts")) {
        Some(v) => donut_layout::user_layouts(v),
        None => Ok(vec![]),
    };
    match exp(&sc, "user_layouts") {
        Some(Value::String(s)) if s == "refused" => assert!(user.is_err(), "{name}: donut.layouts must be refused"),
        Some(n) => assert_eq!(user.as_ref().map(Vec::len).unwrap_or_else(|e| panic!("{name}: {e:?}")) as u64, n.as_u64().unwrap(), "{name}: user layouts"),
        None => {}
    }
    let ctx = donut_layout::Context::default();
    for spec in donut_layout::builtins().iter().chain(user.as_deref().unwrap_or(&[])) {
        let view = donut_layout::evaluate(spec, &terms, &ctx);
        let shown: usize = view.groups.iter().map(|g| g.items.len()).sum();
        assert!(shown <= donut_layout::MAX_ITEMS, "{name}: layout {} shows {shown}", spec.id);
    }

    // The org and spend files over SFTP, through donut-org.
    let teams_txt = std::fs::read_to_string(root.join(".config/herdr-app/teams/teams.json")).ok();
    let teams = teams_txt.as_deref().and_then(TeamsDoc::parse);
    if let Some(b) = exp(&sc, "teams") {
        assert_eq!(teams.is_some(), b.as_bool().unwrap(), "{name}: teams.json parses");
    }
    if let (Some(d), Some(n)) = (&teams, exp(&sc, "members")) {
        assert_eq!(d.members.len() as u64, n.as_u64().unwrap(), "{name}: members");
    }
    if let (Some(d), Some(names)) = (&teams, exp(&sc, "companies").and_then(Value::as_array)) {
        let got: BTreeSet<String> = d.companies().iter().map(|c| c.name.clone()).collect();
        let want: BTreeSet<String> = names.iter().map(|n| n.as_str().unwrap().to_owned()).collect();
        assert_eq!(got, want, "{name}: companies");
        // Every agent member's terminal is in the table.
        let status = d.status_map(&terms);
        assert!(d.members.iter().all(|m| status.contains_key(&m.id)), "{name}: a member without a terminal");
    }
    if let (Some(d), Some(n)) = (&teams, exp(&sc, "max_depth")) {
        let deepest = d.teams.iter().map(|t| d.ancestors(&t.id).len() + 1).max().unwrap();
        assert_eq!(deepest as u64, n.as_u64().unwrap(), "{name}: deepest team");
    }
    if let Some(n) = exp(&sc, "teams_depth") {
        let d = teams.as_ref().unwrap_or_else(|| panic!("{name}: a deep teams.json still parses"));
        let root_team = d.roots()[0];
        assert_eq!(d.subtree_of(root_team).len() as u64, n.as_u64().unwrap(), "{name}: walks the whole deep org");
        let leaf = format!("deep-{}", n.as_u64().unwrap() - 1);
        assert_eq!(d.top_of(&leaf), Some(root_team));
    }
    let spend_txt = std::fs::read_to_string(root.join(".config/herdr-app/teams/spend.json")).ok();
    if let Some(b) = exp(&sc, "spend") {
        assert_eq!(spend_txt.as_deref().and_then(SpendDoc::parse).is_some(), b.as_bool().unwrap(), "{name}: spend.json parses");
    }

    // Repos: real git, through the app's own git-roots command and diff command.
    for (path, branch) in exp(&sc, "repos").and_then(Value::as_object).into_iter().flatten() {
        let dirs = vec![root.join(path).to_str().unwrap().to_owned(), root.join(path).join("src").to_str().unwrap().to_owned(), "/".into()];
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s\\n' '{}' '{}' '{}' | {}", dirs[0], dirs[1], dirs[2], donut_layout::GIT_ROOTS_COMMAND)])
            .output()
            .unwrap();
        let facts = donut_layout::parse_git_roots(&dirs, &out.stdout);
        let fact = facts.iter().find(|(i, _)| *i == 0).and_then(|(_, f)| f.clone()).unwrap_or_else(|| panic!("{name}: {path} isn't a repo: {facts:?}"));
        assert_eq!((fact.root.as_str(), fact.branch.as_deref()), (dirs[0].as_str(), branch.as_str()), "{name}: {path}");
        assert!(facts.iter().any(|(i, f)| *i == 2 && f.is_none()), "{name}: / is no repo");
    }
    for (path, files) in exp(&sc, "dirty").and_then(Value::as_object).into_iter().flatten() {
        let out = std::process::Command::new("git").args(["-C", root.join(path).to_str().unwrap(), "status", "--porcelain", "-uall"]).output().unwrap();
        let got: BTreeSet<String> = String::from_utf8_lossy(&out.stdout).lines().map(|l| l[3..].to_owned()).collect();
        let want: BTreeSet<String> = files.as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_owned()).collect();
        assert_eq!(got, want, "{name}: dirty files in {path}");
        for f in &want {
            let abs = root.join(path).join(f);
            let cmd = donut_ffi::diff_command(abs.to_str().unwrap()).unwrap();
            let diff = String::from_utf8_lossy(&std::process::Command::new("/bin/sh").args(["-c", &cmd]).output().unwrap().stdout).into_owned();
            assert!(diff.contains("diff --git") || diff.contains("the file is gone"), "{name}: diff of {f}: {diff}");
        }
    }
    // The app's diff commands are what testsshd whitelists: one per working-tree file.
    for f in sc.repo_files(&root) {
        assert!(donut_ffi::diff_command(f.to_str().unwrap()).is_some(), "{name}: {f:?} has no diff command");
    }

    // When the timeline restarts hc, removes and finishes terminals; which start finished.
    let steps = sc.hc.as_ref().map(|h| h.timeline.as_slice()).unwrap_or_default();
    if let Some(at) = exp(&sc, "restart_at_ms") {
        let got: Vec<u64> = steps.iter().filter(|s| matches!(s.what, StepKind::Restart { .. })).map(|s| s.at_ms).collect();
        assert_eq!(got, vec![at.as_u64().unwrap()], "{name}: restart_at_ms");
    }
    for (key, ty) in [("removed_at_ms", "removed"), ("finished_at_ms", "finished")] {
        let Some(want) = exp(&sc, key).and_then(Value::as_object) else { continue };
        let got: BTreeMap<String, u64> = steps
            .iter()
            .filter_map(|s| match &s.what {
                StepKind::Event { terminal, kind, .. } if kind == ty => Some((terminal.clone(), s.at_ms)),
                _ => None,
            })
            .collect();
        let want: BTreeMap<String, u64> = want.iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap())).collect();
        assert_eq!(got, want, "{name}: {key}");
    }
    for a in exp(&sc, "finished").and_then(Value::as_array).into_iter().flatten() {
        let a = a.as_str().unwrap();
        let t = tab.terminals.get(a).unwrap_or_else(|| panic!("{name}: no terminal {a}"));
        assert_eq!(t.state, "finished", "{name}: {a} starts finished");
        assert!(!tab.agents().iter().any(|x| x.address == a), "{name}: a finished {a} is no live agent");
    }

    // The timeline, as a client sees it: dropped events leave a seq gap the table notices.
    if let Some(h) = &sc.hc {
        let mut client = table(&sc);
        let mut server: FakeHc<u8> = FakeHc { table: h.terminals.clone(), seq: h.seq, ..Default::default() };
        let mut gaps = Vec::new();
        let checkpoints: BTreeMap<u64, Vec<String>> = exp(&sc, "blocked_at_ms")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.parse().unwrap(), v.as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect()))
            .collect();
        let blocked = |s: &FakeHc<u8>| -> Vec<String> {
            s.table.iter().filter(|t| t["status"]["state"] == "blocked").map(|t| t["address"].as_str().unwrap().to_owned()).collect()
        };
        let mut cps = checkpoints.iter().peekable();
        for step in &h.timeline {
            while let Some((at, want)) = cps.next_if(|(at, _)| **at < step.at_ms) {
                assert_eq!(&blocked(&server), want, "{name}: blocked at {at} ms");
            }
            let msg = match &step.what {
                StepKind::Heartbeat => Some(Message::Heartbeat { seq: server.seq }),
                // Unknown notifications don't parse as anything the table models.
                StepKind::Raw(v) => donut_hc::parse_line(&v.to_string()).ok(),
                StepKind::Restart { seq, renumber } => {
                    // hc's channels end; the client subscribes to the new core afresh.
                    server.restart(*seq, renumber);
                    client.snapshot(server.seq, &server.table);
                    None
                }
                StepKind::Event { terminal, kind, data, drop, .. } => {
                    server.apply(terminal, kind, data);
                    let seq = server.next_seq();
                    (!drop).then(|| Message::Event { seq, terminal: terminal.clone(), kind: kind.clone(), data: data.clone() })
                }
            };
            if let Some(m) = msg {
                if client.apply(&m) == Applied::NeedsSnapshot {
                    gaps.push(step.at_ms);
                    // The client re-subscribes: a fresh snapshot of the server's table.
                    client.snapshot(server.seq, &server.table);
                }
            }
        }
        for (at, want) in cps {
            assert_eq!(&blocked(&server), want, "{name}: blocked at {at} ms");
        }
        let want_gaps: Vec<u64> = exp(&sc, "gaps_at_ms").and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_u64().unwrap()).collect()).unwrap_or_default();
        assert_eq!(gaps, want_gaps, "{name}: where the client notices missed events");
        // After the last step (and any re-subscribe), the client agrees with the server.
        let server_view: BTreeMap<String, Option<String>> =
            server.table.iter().map(|t| (t["address"].as_str().unwrap().to_owned(), t["status"]["state"].as_str().map(str::to_owned))).collect();
        let client_view: BTreeMap<String, Option<String>> = client.terminals.values().map(|t| (t.address.clone(), t.status.as_ref().map(|s| s.state.clone()))).collect();
        assert_eq!(client_view, server_view, "{name}: client and server tables converge");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn every_shipped_scenario_loads_and_keeps_its_promises() {
    let specs = all_specs();
    assert!(specs.len() >= 10, "{specs:?}");
    for spec in specs {
        check(&spec);
    }
}

#[test]
fn hostile_scenario_materialises_its_traps() {
    let root = tmp("hostile-traps");
    let sc = load("hostile", &root).unwrap();
    sc.materialise(&root).unwrap();
    let link = root.join(".claude/projects/-home-fake-acme/00000000-0000-4000-8000-0000000000ff.jsonl");
    assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("/dev/zero"));
    assert!(root.join("weird\nname.txt").exists());
    let h = sc.hc.as_ref().unwrap();
    assert!(h.terminals[0]["title"].as_str().unwrap().len() > 1 << 20, "a 1 MiB title");
    assert_eq!(h.terminals[2]["labels"]["claude.session"].as_str().unwrap().len(), 64 << 10, "a 64 KiB session label");
    assert!(h.screens["t6"].contains("\u{1b}]52;"), "OSC 52 in screen text");
    assert_eq!(h.endless_line.as_ref().map(|e| e.after.as_str()), Some("templates.list"));
    assert_eq!(sc.mosh.resize_flood, Some(4 << 20));
    let _ = std::fs::remove_dir_all(&root);
}

fn refused(text: &str, why: &str) {
    let root = tmp("refused");
    let e = load_str("bad", text, Path::new(BUILTIN_DIR), None, &root).expect_err(text);
    assert!(e.0.contains(why), "{text}\n  refused with {e:?}\n  expected it to mention {why:?}");
}

#[test]
fn schema_errors_are_refused() {
    refused("[]", "a JSON object");
    refused("{not json", "not JSON");
    refused(r#"{"description": "x", "colour": "red"}"#, "unknown field `colour`");
    refused(r#"{"hc": {"terminals": [], "extra": 1}}"#, "unknown field `extra`");
    refused(r#"{"hc": {"terminals": [{"name": "no address"}]}}"#, "terminals[0].address: required");
    refused(r#"{"hc": {"terminals": [{"address": "t1; rm -rf ~"}]}}"#, "isn't an hc address");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}, {"address": "t1"}]}}"#, "appears twice");
    refused(r#"{"hc": {"terminals": [{"address": "t1", "labels": {"a": 1}}]}}"#, "labels: an object of strings");
    refused(r#"{"hc": {"terminals": [{"address": "t1", "status": 5}]}}"#, "status");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 5, "terminal": "t2", "status": "done"}]}}"#, "isn't a terminal of this scenario");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"terminal": "t1", "status": "done"}]}}"#, "at_ms: required");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 9, "terminal": "t1", "status": "done"}, {"at_ms": 2, "terminal": "t1", "status": "idle"}]}}"#, "before the step above");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "terminal": "t1", "type": "explode"}]}}"#, "unknown event type");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "terminal": "t1", "type": "status", "wat": 1}]}}"#, "unknown key \"wat\"");
    refused(r#"{"hc": {"templates": {"nope": []}}}"#, "templates.list result");
    refused(r#"{"files": [{"path": "../escape.txt", "text": "x"}]}"#, "inside the sandbox");
    refused(r#"{"files": [{"path": "/etc/passwd", "text": "x"}]}"#, "inside the sandbox");
    refused(r#"{"files": [{"path": "a.txt"}]}"#, "exactly one of text, json, symlink");
    refused(r#"{"files": [{"path": "a.txt", "text": "x", "symlink": "/dev/zero"}]}"#, "exactly one of");
    refused(r#"{"repos": [{"path": "r", "commits": []}]}"#, "at least one commit");
    refused(r#"{"repos": [{"path": "r", "branch": "--upload-pack=x", "commits": [{"message": "m", "files": {}}]}]}"#, "plain branch name");
    refused(r#"{"repos": [{"path": "r", "commits": [{"message": "m", "files": {"../../x": "y"}}]}]}"#, "inside the sandbox");
    refused(r#"{"git": {"relative/dir": "main"}}"#, "absolute dir");
    refused(r#"{"files": [{"path": "a", "text": {"$gen": "nope"}}]}"#, "unknown generator");
    refused(r#"{"files": [{"path": "a", "text": {"$gen": "repeat", "text": "x", "times": 999999999}}]}"#, "over the cap");
    refused(r#"{"files": [{"path": "a", "text": {"$file": "/etc/passwd"}}]}"#, "not absolute");
    refused(r#"{"files": [{"path": "a", "text": {"$file": "no-such-file.txt"}}]}"#, "no-such-file.txt");
    refused(r#"{"files": [{"path": "a", "text": {"$file": "x", "extra": 1}}]}"#, "unknown key \"extra\"");
    refused(r#"{"files": [{"path": "a", "text": "x", "mode": "rwx"}]}"#, "isn't an octal mode");
    refused(r#"{"files": [{"path": "a", "text": "x", "mode": "0800"}]}"#, "isn't an octal mode");
    refused(r#"{"files": [{"path": "a", "text": "x", "mode": "177777"}]}"#, "isn't an octal mode");
    refused(r#"{"files": [{"path": "a", "symlink": "b", "mode": "0600"}]}"#, "no mode of its own");
    refused(r#"{"hosts": {"a": {}}}"#, "pick one host");
    refused(r#"{"mosh": {"resize_flood": "big"}}"#, "resize_flood");
}

#[test]
fn hosts_are_picked_by_name() {
    let root = tmp("hosts");
    let e = load("multi-host#delta", &root).unwrap_err();
    assert!(e.0.contains("no host \"delta\""), "{e}");
    let e = load("empty#alpha", &root).unwrap_err();
    assert!(e.0.contains("has no hosts"), "{e}");
    let gamma = load("multi-host#gamma", &root).unwrap();
    assert!(gamma.hc.is_none(), "gamma has no hc");
    assert_eq!(gamma.name, "multi-host#gamma");
    let e = load("no-such-scenario", &root).unwrap_err();
    assert!(e.0.contains("built-ins:") && e.0.contains("big-org"), "{e}");
}

#[test]
fn sandbox_placeholder_and_generators_expand() {
    let root = tmp("expand");
    let sc = load_str(
        "x",
        r#"{"description": "d", "hc": {"terminals": [{"address": "t1", "cwd": "${SANDBOX}/a", "status": "working", "agent": true,
            "status_ms": {"$gen": "now_ms", "offset_ms": -1000}}]},
            "files": [{"path": "s.json", "json": {"$gen": "spend", "members": {"m1": 7}}}]}"#,
        Path::new(BUILTIN_DIR),
        None,
        &root,
    )
    .unwrap();
    let t = &sc.hc.as_ref().unwrap().terminals[0];
    assert_eq!(t["cwd"], json!(format!("{}/a", root.display())));
    assert_eq!(t["status"], json!({"state": "working", "app": "claude"}));
    assert_eq!(t["foreground"]["argv"], json!(["claude"]));
    assert!(t["status_ms"].as_i64().unwrap() > 1_700_000_000_000);
    let spend = serde_json::to_string(sc.files[0].json.as_ref().unwrap()).unwrap();
    assert!(SpendDoc::parse(&spend).is_some(), "a generated spend.json parses: {spend}");
}

#[test]
fn generated_spend_keys_the_devices_local_days() {
    // 2026-12-04T01:30Z is still the 3rd in Los Angeles (UTC-8): the 7-day view there must count
    // yesterday (the 2nd) and today (the 3rd). Keyed in UTC (the 3rd..5th) it counted only one.
    let now = 1_796_347_800_000;
    assert_eq!(donut_org::day_key(now, 0), "2026-12-04");
    let doc = scenario::gen_spend(&[("m1".into(), 7)], now, -480);
    let days: BTreeSet<&str> = doc["members"]["m1"]["days"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(days, BTreeSet::from(["2026-12-02", "2026-12-03", "2026-12-04"]));
    let w = donut_org::Window::at(now, -480);
    assert_eq!(w.today, "2026-12-03");
    assert_eq!(w.week.iter().filter(|d| days.contains(d.as_str())).count(), 2);
    // The offset testsshd uses is this Mac's, which the simulators and the emulator share.
    let z = std::process::Command::new("date").arg("+%z").output().unwrap();
    let z = String::from_utf8(z.stdout).unwrap();
    let (sign, hm) = z.trim().split_at(1);
    let mins = hm[..2].parse::<i32>().unwrap() * 60 + hm[2..].parse::<i32>().unwrap();
    assert_eq!(scenario::local_offset_min(), if sign == "-" { -mins } else { mins });
}

#[test]
fn a_file_mode_is_set_on_every_start() {
    use std::os::unix::fs::PermissionsExt;
    let root = tmp("mode");
    let sc = load_str("x", r#"{"description": "d", "fresh": false, "files": [{"path": "run.sh", "text": "x", "mode": "0751"}]}"#, Path::new(BUILTIN_DIR), None, &root).unwrap();
    let mode = || std::fs::metadata(root.join("run.sh")).unwrap().permissions().mode() & 0o7777;
    sc.materialise(&root).unwrap();
    assert_eq!(mode(), 0o751);
    // A run that changed it (the Documents provider test checks a save keeps it) is reset.
    std::fs::set_permissions(root.join("run.sh"), std::fs::Permissions::from_mode(0o644)).unwrap();
    sc.materialise(&root).unwrap();
    assert_eq!(mode(), 0o751, "the mode comes back on the next start");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_fresh_start_only_wipes_its_own_sandboxes() {
    let root = tmp("wipe");
    std::fs::write(root.join("precious.txt"), "mine").unwrap();
    let sc = load_str("x", r#"{"description": "d", "files": [{"path": "a.txt", "text": "a"}]}"#, Path::new(BUILTIN_DIR), None, &root).unwrap();
    let e = sc.materialise(&root).unwrap_err();
    assert!(e.0.contains("refusing to wipe"), "{e}");
    assert!(root.join("precious.txt").exists());
    std::fs::remove_file(root.join("precious.txt")).unwrap();
    sc.materialise(&root).unwrap();
    std::fs::write(root.join("stale.txt"), "old run").unwrap();
    sc.materialise(&root).unwrap();
    assert!(!root.join("stale.txt").exists(), "a fresh start wipes the last run");
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "a");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ships_the_skew_restart_and_scale_scenarios() {
    let names = scenario::builtin_names();
    for want in ["older-hc", "newer-hc", "future-hc", "restart", "removed", "scale"] {
        assert!(names.iter().any(|n| n == want), "missing scenario {want}: {names:?}");
    }
}

/// The #22 schema: hello generations and extras, raw lines, restarts, future event types, and
/// the fleet / churn generators. Mistakes are refused like the rest of the schema.
#[test]
fn skew_schema_is_strict() {
    refused(r#"{"hc": {"generations": []}}"#, "at least one generation");
    refused(r#"{"hc": {"hello": [1]}}"#, "extra hello result fields");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "raw": "line"}]}}"#, "raw: a JSON object");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "hc_restart": true}]}}"#, "hc_restart: an object");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "hc_restart": {"when": 1}}]}}"#, "unknown key \"when\"");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "hc_restart": {"renumber": {"t9": "t1"}}}]}}"#, "\"t9\" isn't a terminal");
    refused(r#"{"hc": {"terminals": [{"address": "t1"}], "timeline": [{"at_ms": 1, "hc_restart": {"renumber": {"t1": "t1; id"}}}]}}"#, "an hc address");
    refused(r#"{"hc": {"terminals": {"$gen": "fleet", "terminals": 10, "agents": 11, "blocked": 0}}}"#, "over the cap 10");
    refused(r#"{"hc": {"terminals": {"$gen": "fleet", "terminals": 20000, "agents": 1, "blocked": 0}}}"#, "over the cap");
    // A future type is allowed only when marked (the unmarked one is refused above).
    let root = tmp("future-ok");
    let sc = load_str(
        "x",
        r#"{"description": "d", "hc": {"terminals": [{"address": "t1"}], "timeline": [
            {"at_ms": 1, "terminal": "t1", "type": "progress", "future": true},
            {"at_ms": 2, "raw": {"jsonrpc": "2.0", "method": "omens"}},
            {"at_ms": 3, "hc_restart": {"seq": 7, "renumber": {"t1": "t4"}}},
            {"at_ms": 4, "terminal": "t4", "type": "turn", "data": {"turn": 1}}]}}"#,
        Path::new(BUILTIN_DIR),
        None,
        &root,
    )
    .unwrap();
    let tl = &sc.hc.as_ref().unwrap().timeline;
    assert!(matches!(&tl[0].what, StepKind::Event { kind, .. } if kind == "progress"));
    assert!(matches!(&tl[1].what, StepKind::Raw(v) if v["method"] == "omens"));
    assert!(matches!(&tl[2].what, StepKind::Restart { seq: 7, renumber } if renumber["t1"] == "t4"));
}

#[test]
fn hello_answers_by_generation() {
    use donut_testsshd::scenario::Hello;
    let root = tmp("hello");
    let hc = |spec: &str| load(spec, &root).unwrap().hc.unwrap();
    // Today's hc (every scenario that doesn't say otherwise) speaks 1 only.
    let today = hc("default");
    assert!(matches!(today.hello(Some(1)), Hello::Ok(r) if r["generation"] == 1));
    assert_eq!(today.hello(Some(2)), Hello::Refused("unsupported_generation"));
    // Older: predates the parameter, so it answers with its own generation.
    let old = hc("older-hc");
    assert!(matches!(old.hello(Some(1)), Hello::Ok(r) if r["generation"] == 0 && r["version"] == "0.0.9"));
    // Newer: refuses generation 1.
    assert_eq!(hc("newer-hc").hello(Some(1)), Hello::Refused("unsupported_generation"));
    // A newer hc that still speaks 1 answers 1, with fields today's hc doesn't send.
    let future = hc("future-hc");
    let Hello::Ok(r) = future.hello(Some(1)) else { panic!("future-hc refused generation 1") };
    assert_eq!((r["generation"].as_u64(), r["omens"]["flag"].as_bool()), (Some(1), Some(true)));
    assert!(matches!(future.hello(None), Hello::Ok(r) if r["generation"] == 2), "no generation asked: its newest");
}

#[test]
fn scale_and_restart_scenarios_hold_what_they_promise() {
    let root = tmp("scale-restart");
    let scale = load("scale", &root).unwrap();
    let h = scale.hc.as_ref().unwrap();
    assert_eq!(h.terminals.len() as u64, scale.expect["terminals"].as_u64().unwrap());
    assert_eq!(h.timeline.len() as u64, scale.expect["churn_events"].as_u64().unwrap());
    let snapshot = json!({"jsonrpc": "2.0", "id": 2, "result": {"seq": h.seq, "channel": null, "terminals": h.terminals}}).to_string();
    assert!(snapshot.len() < 4 << 20, "the scale snapshot fits the hub's 4 MiB line cap: {}", snapshot.len());
    // The restart renumbers: after it, the client's table has builder at t2.
    let restart = load("restart", &root).unwrap();
    let h = restart.hc.as_ref().unwrap();
    let mut server: FakeHc<u8> = FakeHc { table: h.terminals.clone(), seq: h.seq, channels: vec![1, 2], ..Default::default() };
    for step in &h.timeline {
        match &step.what {
            StepKind::Restart { seq, renumber } => {
                assert_eq!(server.restart(*seq, renumber), vec![1, 2], "a restart ends every hc channel");
                assert_eq!(server.seq + 1, *seq, "the new core's first event is seq {seq}");
            }
            StepKind::Event { terminal, kind, data, .. } => {
                server.apply(terminal, kind, data);
                server.next_seq();
            }
            _ => {}
        }
    }
    let mut client = Table::default();
    client.snapshot(server.seq, &server.table);
    for (name, addr) in restart.expect["renumbered"].as_object().unwrap() {
        assert_eq!(client.terminals[addr.as_str().unwrap()].display_name(), *name);
    }
    assert_eq!(client.terminals["t3"].state, "live", "the lost shell came back with restarted");
    let _ = std::fs::remove_dir_all(&root);
}
