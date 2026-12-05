//! spend.json token sums against the golden answers herdr-teams' own JS gives (TZ=UTC).

use donut_org::{short_tokens, SpendDoc, TeamsDoc, Window};
use serde_json::{json, Value};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn tokens_json(d: &TeamsDoc, teams: &[&str], spend: &SpendDoc, w: &Window) -> Value {
    let t = d.tokens(teams, spend, w);
    json!({"today": t.today, "week": t.week, "counted": t.counted, "remote": t.remote})
}

#[test]
fn scope_tokens_match_golden() {
    let d = TeamsDoc::parse(&fixture("teams.json")).unwrap();
    let g: Value = serde_json::from_str(&fixture("golden.json")).unwrap();
    let spend = SpendDoc::parse(&fixture("spend.json")).expect("fixture parses");
    assert_eq!(spend.at.as_deref(), Some("2026-11-22T19:55:00.000Z"));
    assert_eq!(g["now"], "2026-11-22T20:00:00.000Z");
    let w = Window::at(1_795_377_600_000, 0);
    let all: Vec<&str> = d.roots().into_iter().flat_map(|r| d.subtree_of(r)).collect();
    let unassigned: Vec<&str> = d.unassigned().into_iter().flat_map(|r| d.subtree_of(r)).collect();
    let globex = d.companies().into_iter().find(|c| c.id == "globex").unwrap().root;
    let scopes: [(&str, Vec<&str>); 7] = [
        ("team_acme_web", vec!["acme-web"]),
        ("subtree_acme_eng", d.subtree_of("acme-eng")),
        ("string_acme_hq", d.subtree_of("acme-hq")),
        ("company_globex", d.subtree_of(&globex)),
        ("unassigned", unassigned),
        ("all", all),
        ("bad", vec![]),
    ];
    for (name, teams) in &scopes {
        assert_eq!(tokens_json(&d, teams, &spend, &w), g["rollup"]["scopes"][name]["tokens"], "{name}");
    }
    let hq = &g["rollup"]["rollupChildren_acme_hq"];
    assert_eq!(tokens_json(&d, &["acme-hq"], &spend, &w), hq["own"]["tokens"]);
    for kid in d.children("acme-hq") {
        assert_eq!(tokens_json(&d, &d.subtree_of(kid), &spend, &w), hq["children"][kid]["tokens"], "{kid}");
    }
}

#[test]
fn short_tokens_match_golden() {
    let g: Value = serde_json::from_str(&fixture("golden.json")).unwrap();
    for (n, want) in g["company"]["shortTokens"].as_object().unwrap() {
        assert_eq!(short_tokens(n.parse().unwrap()), want.as_str().unwrap(), "{n}");
    }
}

#[test]
fn unknown_member_and_empty_doc() {
    let spend = SpendDoc::parse(&fixture("spend.json")).unwrap();
    let w = Window::at(1_795_377_600_000, 0);
    assert!(!spend.member_tokens("m-nobody", &w).known);
    let ceo = spend.member_tokens("m-ceo", &w);
    assert_eq!((ceo.today, ceo.week, ceo.known), (21_500, 22_100, true));
    // A day later the 22nd is no longer today but still in the week.
    let next = spend.member_tokens("m-ceo", &Window::at(1_795_377_600_000 + donut_org::DAY_MS, 0));
    assert_eq!((next.today, next.week), (0, 22_100));
}
