//! Specs evaluated against recorded hc fixtures, and hostile docs refused.


use donut_hc::{HcTerminal, Message, Table};
use donut_layout::*;
use serde_json::{json, Value};

const HC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../donut-hc/tests/fixtures");

/// The table after the recorded `events.subscribe` (id 5) and the events that follow it.
fn recorded_table() -> Table {
    let mut t = Table::default();
    for line in std::fs::read_to_string(format!("{HC}/connect-requests.jsonl")).unwrap().lines() {
        match donut_hc::parse_line(line) {
            Ok(Message::Response { id: 5, result }) => {
                t.snapshot(result["seq"].as_u64().unwrap(), result["terminals"].as_array().unwrap());
            }
            Ok(m) if t.seq > 0 => {
                t.apply(&m);
            }
            _ => {}
        }
    }
    assert!(t.terminals.len() > 20, "fixture snapshot loaded");
    t
}

/// The dashboard fixture testsshd replays (two machines, a blocked remote agent, a shell).
fn list_table() -> Table {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(format!("{HC}/list.json")).unwrap()).unwrap();
    let mut t = Table::default();
    t.snapshot(1, v["result"]["terminals"].as_array().unwrap());
    t
}

fn builtin(id: &str) -> &'static LayoutSpec {
    builtins().iter().find(|s| s.id == id).unwrap()
}

fn titles(v: &View) -> Vec<&str> {
    v.groups.iter().map(|g| g.title.as_str()).collect()
}

fn addrs(g: &Group) -> Vec<&str> {
    g.items.iter().map(|i| i.address.as_str()).collect()
}

#[test]
fn agents_by_status_matches_the_dashboard() {
    let table = recorded_table();
    let v = evaluate_table(builtin("agents"), &table, &Context::default());
    assert_eq!(titles(&v), ["Working", "Idle", "Done"], "workflow order, only groups with agents");
    let shown: usize = v.groups.iter().map(|g| g.items.len()).sum();
    assert_eq!(shown, table.agents().len(), "same agents as HcHub.agents()");
    assert_eq!(v.total, shown);
    assert!(!v.truncated);
    let working = &v.groups[0];
    assert!(working.items.iter().all(|i| i.state == "working" && i.is_agent));
    // The recorded events after the snapshot leave t10s most recently changed.
    let ms: Vec<_> = working.items.iter().map(|i| i.status_ms).collect();
    assert!(ms.windows(2).all(|w| w[0] >= w[1]), "most recent first: {ms:?}");
    assert!(v.groups.iter().flat_map(|g| &g.items).all(|i| i.terminal_state == "live"), "finished t25 is filtered out");
}

#[test]
fn kanban_keeps_empty_lanes() {
    let v = evaluate_table(builtin("kanban"), &recorded_table(), &Context::default());
    assert_eq!(titles(&v), ["Blocked", "Working", "Idle / Done", "Error"]);
    assert!(v.groups[0].items.is_empty());
    assert_eq!(v.style, Style::Board);
}

#[test]
fn blocked_first_and_machines() {
    let table = list_table();
    let v = evaluate_table(builtin("agents"), &table, &Context::default());
    assert_eq!(titles(&v), ["Blocked", "Working"]);
    assert_eq!(addrs(&v.groups[0]), ["lab-box/t9"]);
    let rory = &v.groups[0].items[0];
    assert_eq!((rory.blocked, rory.blocked_kind.as_deref(), rory.machine.as_deref()), (true, Some("permission"), Some("lab-box")));

    let fleet = evaluate_table(builtin("fleet"), &table, &Context::default());
    assert_eq!(titles(&fleet), ["This host", "lab-box"], "this host first");
    assert_eq!(addrs(&fleet.groups[0]), ["t1", "t3"], "sorted by name: acme-eng-lead, then t3's cwd name `fake`");
    assert_eq!(fleet.card, Card::Metrics);
    assert!(fleet.groups.iter().flat_map(|g| &g.items).any(|i| !i.is_agent), "fleet shows shells too");
}

#[test]
fn focus_shows_only_blocked() {
    let v = evaluate_table(builtin("focus"), &list_table(), &Context::default());
    assert_eq!(v.groups.len(), 1);
    assert_eq!(addrs(&v.groups[0]), ["lab-box/t9"]);
    assert_eq!((v.card, v.style), (Card::Chat, Style::Focus));
}

#[test]
fn repo_groups_use_the_context() {
    let table = recorded_table();
    let spec = builtin("repo");
    let cwds = cwds(spec, table.terminals.values());
    assert!(cwds.contains(&"/Users/fixture/projects/demo-16".to_string()));
    assert!(!cwds.contains(&"/Users/fixture/projects/demo-3".to_string()), "t13 is not an agent");
    let mut ctx = Context::default();
    for c in &cwds {
        if c.ends_with("demo-15") || c.ends_with("demo-16") {
            ctx.repos.insert(c.clone(), "/Users/fixture/projects/monorepo".into());
            ctx.branches.insert(c.clone(), if c.ends_with("demo-15") { "main" } else { "feat/login" }.into());
        }
    }
    let v = evaluate_table(spec, &table, &ctx);
    assert_eq!(titles(&v), ["monorepo", "Other"], "non-git cwds last, under Other");
    assert_eq!(v.groups[0].key, "repo:/Users/fixture/projects/monorepo");
    assert_eq!(v.groups[0].items.len(), 7, "t63-65 and t10p-s");
    assert!(v.groups[0].items.iter().all(|i| matches!(i.branch.as_deref(), Some("main" | "feat/login"))), "branch per agent");
    assert!(v.groups[1].items.iter().all(|i| i.branch.is_none()));
    // Branches show on cards whatever the grouping.
    let by_status = evaluate_table(builtin("agents"), &table, &ctx);
    assert_eq!(by_status.groups.iter().flat_map(|g| &g.items).filter(|i| i.branch.is_some()).count(), 7);
}

#[test]
fn repo_groups_are_local_and_bounded() {
    // A remote terminal's cwd is a path on another machine: never resolved, never matched.
    let table = list_table();
    let spec = builtin("repo");
    assert_eq!(cwds(spec, table.terminals.values()), ["/home/fake/acme"], "t1 only: lab-box/t9 is remote, t3 a shell");
    let mut ctx = Context::default();
    for c in ["/home/fake/acme", "/srv/fake"] {
        ctx.repos.insert(c.into(), c.into());
        ctx.branches.insert(c.into(), "main\u{202e}".into());
    }
    let v = evaluate_table(spec, &table, &ctx);
    assert_eq!(titles(&v), ["acme", "Other"]);
    assert_eq!(addrs(&v.groups[0]), ["t1"]);
    assert_eq!(v.groups[0].items[0].branch.as_deref(), Some("main"), "hostile characters cleaned");
    assert_eq!((addrs(&v.groups[1]), v.groups[1].items[0].branch.as_deref()), (vec!["lab-box/t9"], None));

    // Past MAX_GROUPS repos, the overflow and the non-git cwds share one Other group.
    let terms: Vec<HcTerminal> = (0..MAX_GROUPS + 20)
        .map(|i| {
            let cwd = format!("/r/{i}");
            HcTerminal::from_value(&json!({"address": format!("t{i}"), "cwd": cwd, "state": "live",
                "foreground": {"argv": ["claude"]}, "status": {"state": "working", "app": "claude"}}))
            .unwrap()
        })
        .collect();
    let mut ctx = Context::default();
    for t in terms.iter().skip(5) {
        let c = t.cwd.clone().unwrap();
        ctx.repos.insert(c.clone(), c);
    }
    let v = evaluate(spec, &terms, &ctx);
    assert!(v.groups.len() <= MAX_GROUPS && v.groups.len() > 90);
    assert_eq!(v.groups.iter().filter(|g| g.title == "Other").count(), 1);
    assert_eq!(v.groups.last().unwrap().title, "Other");
    assert_eq!(v.groups.iter().map(|g| g.items.len()).sum::<usize>(), terms.len());
}

#[test]
fn user_doc_filters_and_label_groups() {
    let doc = json!({"version": 1, "layouts": [
        {"id": "demo16", "name": "demo-16 crew", "filter": {"cwd_prefix": "/Users/fixture/projects/demo-16/", "has_labels": ["team.member"]},
         "group_by": "label:team.mail", "sort": "name"},
        {"id": "pinned", "name": "Pinned", "filter": {"labels": {"herdr.pinned": "true"}, "states": ["live", "finished"]}},
        {"id": "shells", "name": "Shells", "filter": {"agents": false, "machine": "local"}, "sort": "address"}
    ]});
    let user = user_layouts(&doc).unwrap();
    let table = recorded_table();
    let v = evaluate_table(find("demo16", &user).unwrap(), &table, &Context::default());
    assert_eq!(v.total, 4);
    assert!(v.groups.iter().all(|g| g.key.starts_with("label:")));

    // A prefix matches whole components: demo-1 is not a prefix of demo-16.
    let mut f = Filter { cwd_prefix: Some("/Users/fixture/projects/demo-1".into()), ..Default::default() };
    let t = table.terminals.get("t10p").unwrap();
    assert!(!matches(&f, t));
    f.cwd_prefix = Some("/Users/fixture/projects".into());
    assert!(matches(&f, t));

    let pinned = evaluate_table(find("pinned", &user).unwrap(), &table, &Context::default());
    let raw: Vec<&HcTerminal> = table.terminals.values().filter(|t| t.labels.get("herdr.pinned").map(String::as_str) == Some("true")).collect();
    assert_eq!(pinned.total, raw.len());

    let shells = evaluate_table(find("shells", &user).unwrap(), &list_table(), &Context::default());
    assert_eq!(addrs(&shells.groups[0]), ["t3"], "the finished t5 and remote agents are out");
}

#[test]
fn hostile_text_is_cleaned_and_bounded() {
    let mut table = Table::default();
    let evil = format!("ok\u{202E}gnp.exe\u{0007}{}", "x".repeat(10_000));
    table.snapshot(1, &[json!({"address": "t1", "name": evil, "state": "live", "foreground": {"argv": ["claude"]},
        "status": {"state": "blocked", "app": "claude", "msg": "\u{001b}[31mred", "kind": "question"},
        "labels": {"grp": "a\u{200B}b"}})]);
    let spec = parse_spec(&json!({"id": "x", "name": "X", "group_by": "label:grp"}), "t").unwrap();
    let v = evaluate_table(&spec, &table, &Context::default());
    let i = &v.groups[0].items[0];
    assert!(i.name.starts_with("okgnp.exe") && i.name.chars().count() == 200);
    assert_eq!(i.message.as_deref(), Some("[31mred"));
    assert_eq!(v.groups[0].title, "ab");
}

#[test]
fn caps_items_and_groups() {
    let mut table = Table::default();
    let terms: Vec<Value> = (0..700)
        .map(|i| json!({"address": format!("t{i}"), "state": "live", "labels": {"g": format!("g{i}")}, "status": {"state": "working", "app": "claude"}}))
        .collect();
    table.snapshot(1, &terms);
    let spec = parse_spec(&json!({"id": "x", "name": "X", "group_by": "label:g"}), "t").unwrap();
    let v = evaluate_table(&spec, &table, &Context::default());
    assert_eq!((v.total, v.truncated), (700, true));
    assert_eq!(v.groups.iter().map(|g| g.items.len()).sum::<usize>(), MAX_ITEMS);
    assert!(v.groups.len() <= MAX_GROUPS && v.groups.len() > 90);
    assert_eq!(v.groups.last().unwrap().title, "Other");
}

// ------------------------------------------------------------------ hostile docs

fn refused(doc: Value) -> SpecError {
    user_layouts(&doc).expect_err(&format!("should refuse {doc}"))
}

#[test]
fn builtins_are_valid_and_unique() {
    let ids: Vec<&str> = builtins().iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["agents", "kanban", "wall", "repo", "fleet", "focus"]);
    assert_eq!(builtin("wall").tail_lines, donut_layout::wall::WALL_LINES);
    assert!(user_layouts(&Value::Null).unwrap().is_empty());
}

#[test]
fn strict_fields_and_values() {
    let base = || json!({"id": "a", "name": "A"});
    let with = |k: &str, v: Value| {
        let mut s = base();
        s[k] = v;
        json!({"version": 1, "layouts": [s]})
    };
    assert_eq!(refused(json!({"version": 2, "layouts": []})).path, "version");
    assert!(refused(json!({"version": 1, "layouts": [], "extra": 1})).why.contains("unknown field"));
    assert!(refused(with("colour", json!("red"))).why.contains("unknown field"));
    assert!(refused(with("filter", json!({"agent": true}))).why.contains("unknown field"), "typo in a filter key");
    assert_eq!(refused(with("group_by", json!("label:"))).path, "layouts[0].group_by");
    assert_eq!(refused(with("group_by", json!("cwd"))).path, "layouts[0].group_by");
    // The herdr-teams org went with the company view (#70): grouping by team is no longer a thing.
    let team = refused(with("group_by", json!("team")));
    assert_eq!(team.path, "layouts[0].group_by");
    assert!(team.why.contains("unknown group_by") && !team.why.contains("team,"), "{}", team.why);
    assert_eq!(refused(with("card", json!("video"))).path, "layouts[0].card");
    assert_eq!(refused(with("tail_lines", json!(0))).path, "layouts[0].tail_lines");
    assert_eq!(refused(with("tail_lines", json!(51))).path, "layouts[0].tail_lines");
    assert!(refused(with("tail_lines", json!(-1))).path.starts_with("layouts[0]"));
    assert_eq!(refused(with("id", json!("Has Caps"))).path, "layouts[0].id");
    assert_eq!(refused(with("id", json!("-x"))).path, "layouts[0].id");
    assert_eq!(refused(with("name", json!("  "))).path, "layouts[0].name");
    assert_eq!(refused(with("name", json!("bad\u{202E}name"))).path, "layouts[0].name");
    assert_eq!(refused(with("name", json!("x".repeat(65)))).path, "layouts[0].name");
    assert_eq!(refused(with("filter", json!({"status": ["Blocked"]}))).path, "layouts[0].filter.status");
    assert_eq!(refused(with("filter", json!({"cwd_prefix": "relative/dir"}))).path, "layouts[0].filter.cwd_prefix");
    assert_eq!(refused(with("filter", json!({"machine": "$(id)"}))).path, "layouts[0].filter.machine");
    assert_eq!(refused(with("filter", json!({"labels": {"k": "\u{0}"}}))).path, "layouts[0].filter.labels.k");
    assert_eq!(refused(with("filter", json!({"status": vec!["idle"; 17]}))).path, "layouts[0].filter.status");
    assert!(refused(with("name", json!(5))).why.contains("invalid type"));
    // Shadowing a built-in and duplicates are refused.
    assert!(refused(json!({"version": 1, "layouts": [{"id": "agents", "name": "Mine"}]})).why.contains("built-in"));
    assert!(refused(json!({"version": 1, "layouts": [{"id": "a", "name": "A"}, {"id": "a", "name": "B"}]})).why.contains("duplicate"));
    // Not an object at all.
    assert!(user_layouts(&json!([1, 2])).is_err());
    assert!(user_layouts(&json!(true)).is_err());
}

#[test]
fn size_depth_and_count_caps() {
    // Too many layouts.
    let many: Vec<Value> = (0..=MAX_LAYOUTS).map(|i| json!({"id": format!("l{i}"), "name": "L"})).collect();
    assert_eq!(refused(json!({"version": 1, "layouts": many})).path, "layouts");
    // Too big, as text and as an already-decoded value.
    let big = json!({"version": 1, "layouts": [{"id": "a", "name": "A", "description": "d".repeat(MAX_DOC_BYTES)}]});
    assert!(refused(big.clone()).why.contains("limit"));
    assert!(parse_doc(&big.to_string()).unwrap_err().why.contains("limit"));
    // Deep nesting: refused by our cap, and the parser never recurses unboundedly.
    let mut deep = json!(1);
    for _ in 0..40 {
        deep = json!([deep]);
    }
    assert!(refused(json!({"version": 1, "layouts": [{"id": "a", "name": "A", "filter": {"labels": {"k": deep}}}]})).why.contains("deeper"));
    let bomb = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(parse_doc(&bomb).is_err(), "over the size cap");
    let bomb = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000));
    assert!(parse_doc(&bomb).is_err(), "serde_json's recursion limit, no stack overflow");
    // A string value is JSON text (some hosts store docs as strings).
    let as_text = json!(json!({"version": 1, "layouts": [{"id": "s", "name": "S"}]}).to_string());
    assert_eq!(user_layouts(&as_text).unwrap()[0].id, "s");
    assert!(user_layouts(&json!("not json")).is_err());
    // Garbage bytes.
    assert!(parse_doc("\u{0}\u{1}{").is_err());
    assert_eq!(depth(&json!({"a": [{"b": {}}]})), 4);
}
