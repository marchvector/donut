//! The seed corpora, built from the repo's own fixtures: the shipped testsshd scenarios (loaded
//! by testsshd's own loader, so `$file`/`$gen` directives are expanded), the hc/org/prompt test
//! fixtures, docs/LAYOUTS.md's examples, and hand-built mosh datagrams. `fuzz/corpus/<target>/`
//! holds them; `DONUT_WRITE_SEEDS=1 cargo test -p donut-fuzz --test corpus` rewrites them.

use std::path::{Path, PathBuf};

use donut_mosh::crypto::Session;
use donut_mosh::wire::{self, Instruction};
use donut_testsshd::scenario;
use serde_json::{json, Value};

/// Seeds bigger than this are left out (a fuzzer wants many small inputs).
const MAX_SEED: usize = 96 * 1024;

pub struct Seed {
    pub target: &'static str,
    pub name: String,
    pub bytes: Vec<u8>,
}

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

pub fn corpus_dir(target: &str) -> PathBuf {
    repo().join("fuzz/corpus").join(target)
}

fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '-' }).collect();
    s.trim_matches('-').chars().take(80).collect()
}

struct Seeds(Vec<Seed>);

impl Seeds {
    fn add(&mut self, target: &'static str, name: &str, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if bytes.len() <= MAX_SEED && !self.0.iter().any(|s| s.target == target && s.bytes == bytes) {
            let mut name = slug(name);
            while self.0.iter().any(|s| s.target == target && s.name == name) {
                name.push('_');
            }
            self.0.push(Seed { target, name, bytes });
        }
    }
}

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(repo().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn files_in(rel: &str) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(repo().join(rel))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect();
    v.sort();
    v
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn pb_bytes(out: &mut Vec<u8>, field: u64, b: &[u8]) {
    varint(out, (field << 3) | 2);
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

fn pb_uint(out: &mut Vec<u8>, field: u64, v: u64) {
    varint(out, field << 3);
    varint(out, v);
}

/// `HostBuffers.HostMessage` with terminal bytes, a resize and an echo ack.
pub fn host_message(text: &[u8], cols: u64, rows: u64, ack: u64) -> Vec<u8> {
    let mut msg = Vec::new();
    let (mut inst, mut h) = (Vec::new(), Vec::new());
    pb_bytes(&mut h, 4, text);
    pb_bytes(&mut inst, 2, &h);
    pb_bytes(&mut msg, 1, &inst);
    let (mut inst, mut r) = (Vec::new(), Vec::new());
    pb_uint(&mut r, 5, cols);
    pb_uint(&mut r, 6, rows);
    pb_bytes(&mut inst, 3, &r);
    pb_bytes(&mut msg, 1, &inst);
    let (mut inst, mut e) = (Vec::new(), Vec::new());
    pb_uint(&mut e, 8, ack);
    pb_bytes(&mut inst, 7, &e);
    pb_bytes(&mut msg, 1, &inst);
    msg
}

fn with_mode(mode: u8, b: &[u8]) -> Vec<u8> {
    let mut v = vec![mode];
    v.extend_from_slice(b);
    v
}

pub fn seeds() -> Vec<Seed> {
    let mut s = Seeds(Vec::new());
    // Only `${SANDBOX}` strings use it; nothing is created there.
    let tmp = Path::new("/home/fake/sandbox");

    // Scenarios: layouts docs, screens, teams/spend, transcripts, snapshots.
    for name in scenario::builtin_names() {
        let raw: Value = serde_json::from_slice(&read(&format!("tools/testsshd/scenarios/{name}.json"))).unwrap();
        let specs: Vec<String> = match raw.get("hosts").and_then(Value::as_object) {
            Some(h) => h.keys().map(|k| format!("{name}#{k}")).collect(),
            None => vec![name.clone()],
        };
        for spec in specs {
            let sc = scenario::load(&spec, tmp).unwrap_or_else(|e| panic!("{spec}: {e}"));
            let tag = spec.replace('#', "-");
            if let Some(hc) = &sc.hc {
                if let Some(doc) = hc.docs.get("donut.layouts") {
                    let text = match doc {
                        Value::String(t) => t.clone(),
                        v => v.to_string(),
                    };
                    s.add("layout_spec", &format!("scenario-{tag}"), text);
                }
                let mut screens: Vec<_> = hc.screens.iter().collect();
                screens.sort();
                // One seed per screen shape: `scale`'s 1,000 "shell N" screens differ only in
                // their digits and would add nothing to the corpus but files.
                let mut shapes = std::collections::HashSet::new();
                for (addr, screen) in screens {
                    let shape: String = screen.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
                    if shapes.insert(shape) {
                        s.add("prompt", &format!("scenario-{tag}-{addr}"), screen.as_bytes());
                    }
                }
                let snap = json!({"seq": hc.seq, "terminals": hc.terminals});
                s.add("hc_lines", &format!("scenario-{tag}-snapshot"), format!("{snap}\n"));
                if !hc.templates.is_null() {
                    s.add("hc_lines", &format!("scenario-{tag}-templates"), format!("{}\n", json!({"id": 3, "result": hc.templates})));
                }
            }
            let file = |suffix: &str| sc.files.iter().find(|f| f.path.ends_with(suffix)).and_then(|f| f.json.as_ref().map(Value::to_string).or(f.text.clone()));
            match (file("teams/teams.json"), file("teams/spend.json")) {
                (Some(t), Some(sp)) => s.add("teams_spend", &format!("scenario-{tag}"), [t.as_bytes(), b"\0", sp.as_bytes()].concat()),
                (Some(t), None) => s.add("teams_spend", &format!("scenario-{tag}"), t),
                _ => {}
            }
            for f in sc.files.iter().filter(|f| f.path.ends_with(".jsonl")) {
                if let Some(t) = &f.text {
                    s.add("transcript", &format!("scenario-{tag}"), [&[0u8, 50][..], t.as_bytes()].concat());
                    s.add("transcript", &format!("scenario-{tag}-tail"), [&[1u8, 3][..], &t.as_bytes()[t.len() / 3..]].concat());
                }
            }
        }
    }

    // Layouts: docs/LAYOUTS.md's examples, an empty doc, and a doc that hits every option.
    let md = String::from_utf8(read("docs/LAYOUTS.md")).unwrap();
    for (i, block) in md.split("```json").skip(1).enumerate() {
        let body = block.split("```").next().unwrap_or("");
        if serde_json::from_str::<Value>(body).is_ok_and(|v| v.get("layouts").is_some()) {
            s.add("layout_spec", &format!("layouts-md-{i}"), body.trim());
        }
    }
    s.add("layout_spec", "empty", r#"{"version":1,"layouts":[]}"#);
    let every = json!({"version": 1, "layouts": [
        {"id": "by-label", "name": "By team", "style": "board", "group_by": "label:team", "sort": "name", "card": "tail", "tail_lines": 12, "empty_groups": true,
         "filter": {"agents": true, "status": ["blocked", "working"], "labels": {"lane": "blocked"}, "has_labels": ["team"]}},
        {"id": "repos", "name": "Repos", "style": "grid", "group_by": "repo", "sort": "recent", "card": "chat"},
        {"id": "teams", "name": "Teams", "style": "focus", "group_by": "team", "sort": "address", "card": "metrics", "filter": {"states": ["live", "finished"]}},
        {"id": "lanes", "name": "Lanes", "group_by": "lane", "empty_groups": true},
        {"id": "machines", "name": "Machines", "group_by": "machine"},
        {"id": "status", "name": "Status", "group_by": "status", "empty_groups": true}]});
    s.add("layout_spec", "every-option", every.to_string());

    // Prompts: the recorded and attack fixtures.
    for (name, b) in files_in("core/donut-hc/tests/fixtures/prompts") {
        s.add("prompt", &name, b);
    }

    // Transcripts.
    let edits = read("core/donut-ffi/tests/fixtures/edits.jsonl");
    s.add("transcript", "edits", [&[0u8, 50][..], &edits].concat());
    s.add("transcript", "edits-tail", [&[1u8, 2][..], &edits[edits.len() / 2..]].concat());

    // Teams + spend: the OrgKit golden fixtures, and a 300-deep chain and a cycle.
    let org = |f: &str| read(&format!("core/donut-org/tests/fixtures/{f}"));
    s.add("teams_spend", "org-fixtures", [org("teams.json"), b"\0".to_vec(), org("spend.json")].concat());
    let mut teams = serde_json::Map::new();
    for i in 0..300 {
        teams.insert(format!("t{i}"), if i == 0 { json!({}) } else { json!({"parent": format!("t{}", i - 1)}) });
    }
    teams.insert("loop-a".into(), json!({"parent": "loop-b"}));
    teams.insert("loop-b".into(), json!({"parent": "loop-a", "lead": "m1"}));
    s.add("teams_spend", "deep-and-cycle", json!({"members": {"m1": {"team": "loop-a", "state": "active"}}, "teams": teams}).to_string());

    // hc: the recorded connect/event fixtures, whole and line by line.
    for (name, b) in files_in("core/donut-hc/tests/fixtures") {
        s.add("hc_lines", &name, b.clone());
        if name.ends_with(".jsonl") {
            for (i, line) in String::from_utf8_lossy(&b).lines().enumerate() {
                s.add("hc_lines", &format!("{name}-{i}"), format!("{line}\n"));
            }
        }
    }

    // Mosh: sealed datagrams, instructions, host messages, fragment streams, connect lines.
    let session = Session::from_printable_key(donut_fuzz::MOSH_KEY).unwrap();
    let small = host_message(b"\x1b[H\x1b[2Jdonut mosh ok\r\n", 80, 24, 3);
    let big = host_message(&b"0123456789abcdef".repeat(400), 200, 60, 9);
    for (name, msg) in [("small", &small), ("big", &big)] {
        let inst = Instruction { old_num: 0, new_num: 2, ack_num: 1, throwaway_num: 0, diff: msg.clone() }.encode();
        s.add("mosh_frames", &format!("host-{name}"), with_mode(2, msg));
        s.add("mosh_frames", &format!("instruction-{name}"), with_mode(1, &inst));
        let frags = wire::fragment(5, &inst);
        let mut stream = Vec::new();
        for f in &frags {
            stream.extend_from_slice(&(f.len() as u16).to_be_bytes());
            stream.extend_from_slice(f);
        }
        s.add("mosh_frames", &format!("fragments-{name}"), with_mode(3, &stream));
        if frags.len() == 1 {
            let dgram = session.seal_to_client(1, &wire::encode_packet(100, wire::NO_TIMESTAMP, &frags[0]));
            s.add("mosh_frames", &format!("datagram-{name}"), with_mode(0, &dgram));
        }
    }
    // At the size caps (two-byte varints), so one mutation steps past them.
    s.add("mosh_frames", "host-max-resize", with_mode(2, &host_message(b"x", u64::from(wire::MAX_COLS), u64::from(wire::MAX_ROWS), 1)));
    s.add("mosh_frames", "connect", with_mode(4, b"\r\nMOSH CONNECT 60001 AAECAwQFBgcICQoLDA0ODw\r\n\nmosh-server (mosh 1.4.0)\n"));

    // Enrolment QR: the shared doc example and its legal variants.
    let good = json!({"kind": "herdr-mobile-enrol", "v": 1, "host": "Mac.tail1234.ts.net", "port": 22, "user": "tyler", "home": "/Users/tyler/", "pin": "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"});
    s.add("enrol_qr", "doc-example", good.to_string());
    let mut v = good.clone();
    v.as_object_mut().unwrap().remove("port");
    s.add("enrol_qr", "no-port", v.to_string());
    let mut v = good.clone();
    v["host"] = json!("fd7a:115c:a1e0::1");
    v["home"] = json!("/");
    s.add("enrol_qr", "ipv6-root-home", v.to_string());
    let mut v = good;
    v["v"] = json!(2);
    s.add("enrol_qr", "too-new", v.to_string());

    // Git roots output.
    s.add("git_roots", "typical", "0\t/src/d0\tmain\n1\t\t\n2\t/src\tfeature/login\n3\t/src/d3\t\n");
    s.add("git_roots", "hostile", "00\t/src\tmain\n1\t/src/../etc\tx\n2\t/\tmain\n3\t/src/d3\t\x1b]52;c;x\x07\n99\t/src\tmain\n1\t/a\tb\n1\t/b\tc\n");
    s.0
}
