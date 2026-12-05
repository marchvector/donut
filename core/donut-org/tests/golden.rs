//! Same golden answers herdr-mobile's OrgKit is held to (generated from herdr-teams' own JS).

use donut_hc::HcTerminal;
use donut_org::{bucket_of, TeamsDoc};
use serde_json::{json, Value};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn setup() -> (TeamsDoc, Value, Vec<HcTerminal>) {
    let doc = TeamsDoc::parse(&fixture("teams.json")).expect("fixture parses");
    let golden: Value = serde_json::from_str(&fixture("golden.json")).unwrap();
    let terms: Value = serde_json::from_str(&fixture("terminals.json")).unwrap();
    let terms = terms.as_array().unwrap().iter().filter_map(HcTerminal::from_value).collect();
    (doc, golden, terms)
}

fn strs(v: Vec<&str>) -> Value {
    json!(v)
}

#[test]
fn core_queries_match_golden() {
    let (d, g, _) = setup();
    let c = &g["core"];
    assert_eq!(strs(d.roots()), c["roots"]);
    assert_eq!(strs(d.unassigned()), c["unassigned"]);
    let companies: Vec<Value> = d.companies().iter().map(|x| json!({"id": x.id, "name": x.name, "root": x.root, "partners": x.partners})).collect();
    let want: Vec<Value> = c["companies"].as_array().unwrap().iter().map(|x| json!({"id": x["id"], "name": x["name"], "root": x["root"], "partners": x["partners"]})).collect();
    assert_eq!(companies, want);
    for (team, kids) in c["children"].as_object().unwrap() {
        assert_eq!(strs(d.children(team)), *kids, "children {team}");
        assert_eq!(strs(d.subtree_of(team)), c["subtreeOf"][team], "subtree {team}");
        assert_eq!(json!(d.top_of(team)), c["topOf"][team], "top {team}");
        assert_eq!(strs(d.members_of(team, Some("agent"))), c["membersAgents"][team], "agents {team}");
        assert_eq!(strs(d.members_of(team, None)), c["membersAll"][team], "all {team}");
        assert_eq!(json!(d.company_of_team(team)), c["companyOfTeam"][team], "company {team}");
        let lead = d.effective_lead(team).map(|l| json!({"member": l.member, "space": l.space, "implicit": l.implicit, "acting": l.acting}));
        let want = c["effectiveLead"][team].as_object().map(|o| json!({"member": o["member"], "space": o["space"], "implicit": o["implicit"], "acting": o["acting"]}));
        assert_eq!(lead, want, "lead {team}");
    }
    for (m, want) in c["teamOf"].as_object().unwrap() {
        assert_eq!(json!(d.team_of(m)), *want, "teamOf {m}");
        assert_eq!(json!(d.company_of_member(m)), c["companyOfMember"][m], "companyOfMember {m}");
        assert_eq!(json!(d.team_of(m).and_then(|t| d.department_of_team(t))), c["departmentOfMember"][m], "dept {m}");
        assert_eq!(json!(d.is_remote(m)), c["isRemote"][m], "remote {m}");
    }
    for (co, want) in c["departmentsOf"].as_object().unwrap() {
        assert_eq!(strs(d.departments_of(co)), *want, "departments {co}");
        assert_eq!(json!(d.ceo_of(co)), c["ceoOf"][co], "ceo {co}");
    }
    for (co, want) in c["partnersOf"].as_object().unwrap() {
        assert_eq!(json!(d.partners_of(co)), *want, "partners {co}");
    }
}

#[test]
fn status_and_buckets_match_golden() {
    let (d, g, terms) = setup();
    let status = d.status_map(&terms);
    assert_eq!(json!(status), g["statusMap"]);
    for (m, want) in g["rollup"]["bucketOf"].as_object().unwrap() {
        let b = bucket_of(d.member(m), status.get(m).map(String::as_str));
        assert_eq!(b.name(), want.as_str().unwrap(), "bucket {m}");
    }
}

#[test]
fn rollup_counts_match_golden_for_acme_web() {
    let (d, g, terms) = setup();
    let status = d.status_map(&terms);
    let r = d.rollup(&["acme-web"], &status);
    let want = &g["rollup"]["scopes"]["team_acme_web"];
    assert_eq!(r.seats as u64, want["seats"].as_u64().unwrap());
    assert_eq!(r.stations as u64, want["stations"].as_u64().unwrap());
    for b in donut_org::Bucket::ALL {
        assert_eq!(r.count(b) as u64, want["counts"][b.name()].as_u64().unwrap(), "{}", b.name());
    }
}

#[test]
fn mistyped_document_is_refused() {
    assert!(TeamsDoc::parse(r#"{"members":{"m1":{"terminal":["zz"]}},"teams":{}}"#).is_none());
    assert!(TeamsDoc::parse("[]").is_none());
}

/// Opt-in: DONUT_LIVE_TEAMS=<path to teams.json> parses the real org (read-only).
#[test]
fn live_teams_json_parses() {
    let Ok(path) = std::env::var("DONUT_LIVE_TEAMS") else { return };
    let d = TeamsDoc::parse(&std::fs::read_to_string(path).unwrap()).expect("real teams.json parses");
    println!("live: {} companies, {} teams, {} members, {} unassigned roots",
        d.companies().len(), d.teams.len(), d.members.len(), d.unassigned().len());
    for c in d.companies() {
        println!("  {} ({} departments, ceo {:?})", c.name, d.departments_of(&c.id).len(), d.ceo_of(&c.id).and_then(|m| d.member(m)).map(|m| m.display_name().to_string()));
    }
}

#[test]
fn deep_tree_does_not_overflow() {
    let mut teams = serde_json::Map::new();
    for i in 0..20_000 {
        let parent = if i == 0 { Value::Null } else { json!(format!("t{}", i - 1)) };
        teams.insert(format!("t{i}"), json!({"parent": parent}));
    }
    let doc = TeamsDoc::parse(&json!({"members": {}, "teams": teams}).to_string()).unwrap();
    assert_eq!(doc.subtree_of("t0").len(), 20_000);
}
