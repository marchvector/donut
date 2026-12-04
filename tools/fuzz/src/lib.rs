//! Fuzz drivers: one function per parser of untrusted input (#28). Each takes arbitrary bytes,
//! runs the parser, and then checks the promises its callers rely on (bounds, round trips,
//! "never answers a prompt it didn't see"), so a fuzzer finds wrong answers as well as panics.
//!
//! The same drivers run in three places:
//! - `fuzz/fuzz_targets/*.rs`: cargo-fuzz (libFuzzer, nightly), seeded from `fuzz/corpus/<target>/`;
//! - `tests/corpus.rs`: every committed corpus file replayed on stable `cargo test`;
//! - `tests/props.rs`: proptest mutations of the corpus seeds, also on stable `cargo test`.
//!
//! A driver panics (an assertion) when a promise breaks. Inputs are bounded by [`MAX_INPUT`] so a
//! run measures the parser, not the allocator.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use donut_hc::prompt::{plan_answer, strip_escapes, Prompt, PromptKind, Refusal};
use donut_hc::{focus, run, HcTerminal, Message, Table};
use donut_layout::{Context, GroupBy, LayoutSpec};
use donut_mosh::crypto::Session;
use donut_mosh::wire::{self, Assembler, HostEvent, Instruction};
use donut_org::{SpendDoc, TeamsDoc, Window};
use serde_json::{json, Value};

/// Bigger inputs are cut here: every parser has its own (smaller) cap or is linear.
pub const MAX_INPUT: usize = 256 * 1024;

/// A driver: arbitrary bytes in, panics when a promise breaks.
pub type Driver = fn(&[u8]);

/// The fuzz targets, by name: `fuzz/fuzz_targets/<name>.rs` and `fuzz/corpus/<name>/`.
pub const TARGETS: &[(&str, Driver)] = &[
    ("layout_spec", layout_spec),
    ("prompt", prompt),
    ("transcript", transcript),
    ("teams_spend", teams_spend),
    ("mosh_frames", mosh_frames),
    ("hc_lines", hc_lines),
    ("enrol_qr", enrol_qr),
    ("git_roots", git_roots),
];

/// The driver for `name`.
pub fn driver(name: &str) -> Option<Driver> {
    TARGETS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f)
}

fn cut(data: &[u8]) -> &[u8] {
    &data[..data.len().min(MAX_INPUT)]
}

fn text(data: &[u8]) -> String {
    String::from_utf8_lossy(cut(data)).into_owned()
}

/// No terminal escape or C0/C1 control survives into text the app draws.
fn assert_inert(what: &str, s: &str) {
    assert!(!s.chars().any(|c| c.is_control() && c != '\n'), "{what} keeps a control character: {s:?}");
}

// ---------------------------------------------------------------- layouts (donut.layouts doc)

/// A fixed terminal table: the hc `terminal.list` fixture plus 150 synthetic terminals with
/// distinct labels, cwds and machines, so every grouping can hit its caps.
fn layout_table() -> &'static (Vec<HcTerminal>, Context) {
    static T: OnceLock<(Vec<HcTerminal>, Context)> = OnceLock::new();
    T.get_or_init(|| {
        let list: Value = serde_json::from_str(include_str!("../../../core/donut-hc/tests/fixtures/list.json")).expect("list fixture");
        let mut terms: Vec<HcTerminal> =
            list["result"]["terminals"].as_array().expect("terminals").iter().filter_map(HcTerminal::from_value).collect();
        let states = ["working", "blocked", "idle", "done", "error"];
        for i in 0..150u64 {
            let v = json!({
                "address": if i % 3 == 0 { format!("box{}/t{i}", i % 7) } else { format!("t{}", 100 + i) },
                "name": format!("agent-{i}"),
                "cwd": format!("/src/repo{}/sub{}", i % 120, i % 4),
                "state": if i % 11 == 0 { "finished" } else { "live" },
                "labels": {"team": format!("team-{}", i % 130), "lane": states[i as usize % 5]},
                "status": {"state": states[i as usize % 5], "app": "claude", "kind": if i % 2 == 0 { "permission" } else { "question" }},
                "status_ms": 1_763_800_000_000u64 + i * 997,
                "turn": i,
                "foreground": {"argv": ["claude"]},
            });
            terms.push(HcTerminal::from_value(&v).expect("synthetic terminal"));
        }
        let mut ctx = Context::default();
        for t in &terms {
            if let Some(c) = &t.cwd {
                ctx.repos.insert(c.clone(), c.rsplit_once('/').map(|(r, _)| r.to_owned()).unwrap_or_else(|| c.clone()));
                ctx.branches.insert(c.clone(), "main".into());
            }
            ctx.teams.insert(t.address.clone(), t.labels.get("team").cloned().unwrap_or_default());
        }
        (terms, ctx)
    })
}

fn check_view(spec: &LayoutSpec) {
    let (terms, ctx) = layout_table();
    let view = donut_layout::evaluate(spec, terms.iter(), ctx);
    let items: usize = view.groups.iter().map(|g| g.items.len()).sum();
    assert!(view.groups.len() <= donut_layout::MAX_GROUPS, "{} groups", view.groups.len());
    assert!(items <= donut_layout::MAX_ITEMS && items <= view.total, "{items} items of {}", view.total);
    assert_eq!(view.truncated, view.total > donut_layout::MAX_ITEMS);
    let keys: HashSet<&str> = view.groups.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(keys.len(), view.groups.len(), "duplicate group keys");
    let matching: HashSet<&str> = terms.iter().filter(|t| donut_layout::matches(&spec.filter, t)).map(|t| t.address.as_str()).collect();
    for g in &view.groups {
        for it in &g.items {
            assert!(matching.contains(it.address.as_str()), "{} shown but doesn't match the filter", it.address);
        }
    }
    let _ = donut_layout::cwds(spec, terms.iter());
}

/// `donut.layouts` (hc doc, written by anyone on the host): parse_doc, then evaluate every spec.
pub fn layout_spec(data: &[u8]) {
    let s = text(data);
    let Ok(specs) = donut_layout::parse_doc(&s) else { return };
    assert!(specs.len() <= donut_layout::MAX_LAYOUTS);
    let mut ids = HashSet::new();
    for spec in &specs {
        assert!(donut_layout::is_id(&spec.id), "bad id {:?}", spec.id);
        assert!(ids.insert(spec.id.clone()), "duplicate id {:?}", spec.id);
        assert!((1..=donut_layout::MAX_TAIL_LINES).contains(&spec.tail_lines));
        assert_inert("layout name", &spec.name);
        // The wire form of a grouping reads back as itself.
        let wire = spec.group_by.as_wire();
        assert_eq!(donut_layout::parse_group_by(&wire).as_ref(), Ok(&spec.group_by), "group_by {wire:?}");
        if let GroupBy::Label(k) = &spec.group_by {
            assert!(!k.is_empty());
        }
        check_view(spec);
    }
    // The same doc delivered as a JSON value (doc.get) parses the same way.
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        if let Ok(again) = donut_layout::parse_value(&v) {
            assert_eq!(again, specs);
        }
        let _ = donut_layout::user_layouts(&v);
    }
}

// ---------------------------------------------------------------- prompts (screen text)

/// A blocked agent's screen (`terminal.read`): the one-tap parser and the Focus menu parser.
pub fn prompt(data: &[u8]) {
    let screen = text(data);
    assert!(!strip_escapes(&screen).contains('\u{1b}'), "an escape survived strip_escapes");
    for kind in [None, Some("auth"), Some("plan"), Some("")] {
        assert_eq!(Prompt::parse_for(&screen, kind), None, "answered a prompt for blocked kind {kind:?}");
    }
    let parsed = Prompt::parse(&screen);
    for (kind, want) in [("permission", PromptKind::Permission), ("question", PromptKind::Question)] {
        let Some(p) = Prompt::parse_for(&screen, Some(kind)) else { continue };
        assert_eq!(p.kind, want);
        assert_eq!(Some(&p), parsed.as_ref());
        assert!(!p.options.is_empty() && p.options.len() <= 9, "{} options", p.options.len());
        assert_inert("question", &p.question);
        let mut seen = HashSet::new();
        for o in &p.options {
            assert!((1..=9).contains(&o.n) && seen.insert(o.n), "option numbers {:?}", p.options.iter().map(|o| o.n).collect::<Vec<_>>());
            assert!(!o.label.is_empty());
            assert_inert("option label", &o.label);
            // A prompt only ever presses its own digit or esc: never text from the screen.
            if let Some(keys) = &o.keys {
                assert!(keys == &vec![o.n.to_string()] || keys == &vec!["esc".to_owned()], "option {} keys {keys:?}", o.n);
            }
            if want == PromptKind::Permission && o.keys.as_deref() == Some(&[o.n.to_string()]) && !(o.n == 1 && o.label == "Yes") {
                assert!(o.lasting, "permission option {:?} grants without a second confirm", o.label);
            }
            // What the app sends after the user taps: same screen, same fingerprint.
            let fp = p.fingerprint(7);
            let sent = plan_answer(&screen, Some(kind), 7, &fp, o.n, true);
            assert_eq!(sent, o.keys.clone().ok_or(Refusal::NeedsTerminal));
            if o.lasting && o.keys.is_some() {
                assert_eq!(plan_answer(&screen, Some(kind), 7, &fp, o.n, false), Err(Refusal::NeedsConfirm));
            }
            assert_eq!(plan_answer(&screen, Some(kind), 8, &fp, o.n, true), Err(Refusal::Changed), "fingerprint ignores the turn");
        }
        assert_eq!(plan_answer(&screen, Some(kind), 7, &p.fingerprint(7), 0, true), Err(Refusal::NoSuchOption));
    }
    let choices = focus::parse_choices(&screen);
    assert!(choices.len() <= focus::MAX_CHOICES && choices.len() != 1, "{} choices", choices.len());
    assert!(choices.iter().filter(|c| c.selected).count() <= 1);
    for (i, c) in choices.iter().enumerate() {
        assert_eq!(c.key, (i + 1).to_string());
        assert!(!c.label.is_empty());
        assert_inert("choice label", &c.label);
    }
    if let Ok(r) = focus::clean_reply(&screen) {
        assert!(!r.is_empty() && r.len() <= focus::MAX_REPLY_BYTES);
        assert_inert("reply", &r.replace('\n', ""));
    }
}

// ---------------------------------------------------------------- transcripts (Claude JSONL)

/// A Claude Code transcript tail read over SFTP. Byte 0: bit 0 = the read started mid-file;
/// byte 1 = the bubble limit (1..=256, as `HcHub` clamps it).
pub fn transcript(data: &[u8]) {
    let (truncated, limit, body) = match data {
        [a, b, rest @ ..] => (a & 1 == 1, usize::from(*b).max(1), rest),
        _ => (false, 50, data),
    };
    let bubbles = donut_ffi::transcript::parse(cut(body), truncated, limit);
    assert!(bubbles.len() <= limit, "{} bubbles over the limit {limit}", bubbles.len());
    for b in &bubbles {
        assert!(!b.text.trim().is_empty(), "empty bubble");
        let max = if b.kind == donut_ffi::BubbleKind::Tool { 121 } else { 4001 };
        assert!(b.text.chars().count() <= max, "{:?} bubble of {} chars", b.kind, b.text.chars().count());
    }
}

// ---------------------------------------------------------------- herdr-teams teams.json + spend.json

/// `teams.json` and `spend.json` from the host, split at the first NUL byte. Every org query the
/// Company and Spend screens make runs over the parsed doc, so a cycle or a deep chain shows up
/// as a hang or a stack overflow.
pub fn teams_spend(data: &[u8]) {
    let data = cut(data);
    let (teams_b, spend_b) = match data.iter().position(|&b| b == 0) {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => (data, data),
    };
    let teams = TeamsDoc::parse(&String::from_utf8_lossy(teams_b));
    let spend = SpendDoc::parse(&String::from_utf8_lossy(spend_b));
    // The clock comes from the input too: the day arithmetic must not overflow anywhere.
    let mut clock = [0u8; 12];
    for (i, b) in data.iter().rev().take(12).enumerate() {
        clock[i] = *b;
    }
    let now = i64::from_le_bytes(clock[..8].try_into().unwrap());
    let offset = i32::from_le_bytes(clock[8..].try_into().unwrap());
    let w = Window::at(now, offset);
    assert_eq!(w.today.len(), w.week[0].len());
    assert_eq!(w.today, w.week[0]);
    let _ = donut_org::short_tokens(now as f64);
    let Some(doc) = teams else { return };
    let team_ids: Vec<&str> = doc.teams.iter().map(|t| t.id.as_str()).collect();
    // Each query is a linear walk with linear lookups; the first and last 32 teams keep a
    // deep chain from turning one input into minutes.
    let probe: Vec<&str> = if team_ids.len() <= 64 { team_ids.clone() } else { [&team_ids[..32], &team_ids[team_ids.len() - 32..]].concat() };
    for t in &probe {
        let anc = doc.ancestors(t);
        assert!(!anc.contains(t), "{t} is its own ancestor");
        assert_eq!(anc.iter().collect::<HashSet<_>>().len(), anc.len(), "ancestors repeat");
        let sub = doc.subtree_of(t);
        assert_eq!(sub.first(), Some(t));
        assert_eq!(sub.iter().collect::<HashSet<_>>().len(), sub.len(), "subtree repeats");
        assert!(doc.top_of(t).is_some());
        let _ = (doc.effective_lead(t), doc.children(t), doc.company_of_team(t), doc.department_of_team(t), doc.members_of(t, None));
    }
    for m in &doc.members {
        let _ = (doc.member_of(&m.id), doc.team_of(&m.id), doc.company_of_member(&m.id), donut_org::machine_of(m), m.display_name());
    }
    let roots = doc.roots();
    assert!(roots.iter().all(|r| team_ids.contains(r)));
    for c in doc.companies() {
        let _ = (doc.ceo_of(&c.id), doc.departments_of(&c.id), doc.partners_of(&c.id));
    }
    let _ = doc.unassigned();
    if let Some(spend) = &spend {
        let t = doc.tokens(&team_ids, spend, &w);
        assert!(t.today <= t.week, "org today {} over the week {}", t.today, t.week);
        for m in &doc.members {
            let mt = spend.member_tokens(&m.id, &w);
            assert!(mt.today <= mt.week, "today {} over the week {}", mt.today, mt.week);
        }
    }
}

// ---------------------------------------------------------------- mosh (UDP from the network)

/// A fixed session key for the datagram path (any 22-char key works).
pub const MOSH_KEY: &str = "AAECAwQFBgcICQoLDA0ODw";

/// Mosh traffic. Byte 0 picks the layer: 0 a sealed datagram (crypto → packet → fragment →
/// instruction → host message), 1 a compressed instruction, 2 a host message, 3 a fragment
/// stream (`u16` big-endian length + payload, repeated), 4 `mosh-server new` output.
pub fn mosh_frames(data: &[u8]) {
    let data = cut(data);
    let Some((&mode, rest)) = data.split_first() else { return };
    match mode % 5 {
        0 => {
            let s = Session::from_printable_key(MOSH_KEY).unwrap();
            let Ok((_, plain)) = s.open(rest) else { return };
            let Ok((_, _, frag)) = wire::decode_packet(&plain) else { return };
            if let Ok(Some(inst)) = Assembler::default().add(frag) {
                instruction(&inst);
            }
        }
        1 => instruction(rest),
        2 => host_message(rest),
        3 => {
            let mut asm = Assembler::default();
            let mut buf = rest;
            while buf.len() >= 2 {
                let n = usize::from(u16::from_be_bytes([buf[0], buf[1]])).min(buf.len() - 2);
                let (frag, tail) = buf[2..].split_at(n);
                buf = tail;
                if let Ok(Some(whole)) = asm.add(frag) {
                    assert!(whole.len() <= wire::MAX_INSTRUCTION_BYTES, "reassembled {} bytes", whole.len());
                    instruction(&whole);
                }
            }
        }
        _ => {
            if let Some(c) = donut_mosh::parse_connect(&String::from_utf8_lossy(rest)) {
                assert_eq!(c.key.len(), 22);
                let _ = Session::from_printable_key(&c.key);
            }
        }
    }
}

fn instruction(compressed: &[u8]) {
    let Ok(i) = Instruction::decode(compressed) else { return };
    assert_eq!(Instruction::decode(&i.encode()).as_ref(), Ok(&i), "instruction doesn't round-trip");
    host_message(&i.diff);
}

fn host_message(b: &[u8]) {
    let Ok(events) = wire::decode_host_message(b) else { return };
    for e in events {
        if let HostEvent::Resize { cols, rows } = e {
            assert!((1..=wire::MAX_COLS).contains(&cols) && (1..=wire::MAX_ROWS).contains(&rows), "resize {cols}x{rows}");
        }
    }
}

// ---------------------------------------------------------------- hc connect lines

/// `hc connect` output: line JSON-RPC, applied to the live table as the hub does.
pub fn hc_lines(data: &[u8]) {
    let s = text(data);
    let mut table = Table::default();
    for line in s.lines() {
        let Ok(m) = donut_hc::parse_line(line) else { continue };
        let before = table.seq;
        let applied = table.apply(&m);
        match &m {
            // Only the next event in sequence moves seq (even one it can't model: `doc`, or a
            // terminal it doesn't hold, which also asks for a snapshot); a gap or a repeat never does.
            Message::Event { seq, .. } => {
                let next = before.checked_add(1) == Some(*seq);
                assert_eq!(table.seq, if next { *seq } else { before }, "event {seq} after {before}");
                assert!(next || applied != donut_hc::Applied::Changed, "out-of-order event {seq} after {before} changed the table");
            }
            Message::Snapshot { seq, .. } | Message::Missed { seq, .. } => assert_eq!(table.seq, *seq),
            Message::Response { result, .. } => {
                let ts = run::templates(result);
                assert!(ts.len() <= run::MAX_TEMPLATES);
                for t in &ts {
                    assert!(run::is_template_name(&t.name), "template {:?}", t.name);
                    assert_inert("template description", &t.description);
                }
                if let Some(st) = run::started(result) {
                    assert!(donut_hc::is_address(&st.address));
                    if let Some(c) = &st.cwd {
                        assert_eq!(run::normal_cwd(c).as_deref(), Some(c.as_str()), "cwd isn't normal");
                    }
                }
            }
            _ => {}
        }
        for (addr, t) in &table.terminals {
            assert_eq!(addr, &t.address);
            assert!(!t.display_name().is_empty() || t.address.is_empty());
        }
        let agents = table.agents();
        assert!(agents.windows(2).all(|w| w[0].is_blocked() >= w[1].is_blocked()), "blocked agents not first");
    }
}

// ---------------------------------------------------------------- enrolment QR

/// The enrolment QR text (a camera reads it from anything). A code that parses re-encodes to one
/// that parses to the same enrolment, and every field obeys its rule.
pub fn enrol_qr(data: &[u8]) {
    let Ok(e) = donut_ffi::parse_enrolment(text(data)) else { return };
    assert!(!e.host.is_empty() && e.host.len() <= 253 && e.host == e.host.to_lowercase());
    assert!(e.host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')) && !e.host.starts_with(['-', '.']));
    assert!(e.port >= 1);
    assert!(!e.user.is_empty() && !e.user.starts_with('-') && e.user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')));
    assert!(e.home.starts_with('/') && (e.home == "/" || !e.home.ends_with('/')) && !e.home.contains('~'));
    assert!(!e.home.split('/').any(|c| c == "." || c == ".."), "home {:?}", e.home);
    assert!(e.pin.starts_with("SHA256:") && e.pin.len() == 50, "pin {:?}", e.pin);
    let again = json!({"kind": "herdr-mobile-enrol", "v": 1, "host": e.host, "port": e.port, "user": e.user, "home": e.home, "pin": e.pin});
    assert_eq!(donut_ffi::parse_enrolment(again.to_string()).ok(), Some(e), "enrolment doesn't round-trip");
}

// ---------------------------------------------------------------- git roots (exec output)

/// `GIT_ROOTS_COMMAND` output from the host, for a fixed list of asked-for dirs.
pub fn git_roots(data: &[u8]) {
    let dirs: Vec<String> = (0..12).map(|i| format!("/src/d{i}")).collect();
    let facts = donut_layout::parse_git_roots(&dirs, cut(data));
    let mut seen = BTreeMap::new();
    for (i, fact) in &facts {
        assert!(*i < dirs.len(), "index {i} out of range");
        assert!(seen.insert(*i, ()).is_none(), "index {i} twice");
        if let Some(f) = fact {
            assert!(f.root.starts_with('/') && f.root != "/", "root {:?}", f.root);
            assert_eq!(donut_layout::normal_dir(&f.root).as_deref(), Some(f.root.as_str()));
            if let Some(b) = &f.branch {
                assert_inert("branch", b);
            }
        }
    }
}
