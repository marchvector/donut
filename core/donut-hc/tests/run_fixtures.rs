//! templates.list / terminal.run replies, shaped like hc's schema (`hc schema`: TemplatesResult,
//! RunResult). testsshd's fake hc serves the same templates fixture.

use donut_hc::run;

fn result(name: &str) -> serde_json::Value {
    let line = std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    match donut_hc::parse_line(&line).unwrap() {
        donut_hc::Message::Response { result, .. } => result,
        m => panic!("not a response: {m:?}"),
    }
}

#[test]
fn templates_fixture() {
    let t = run::templates(&result("templates.json"));
    assert_eq!(t.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["broken", "fixer", "reviewer"]);
    let rev = t.iter().find(|t| t.name == "reviewer").unwrap();
    assert_eq!(rev.command, "claude --model opus");
    assert!(rev.error.is_none());
    assert!(t.iter().find(|t| t.name == "broken").unwrap().error.is_some());
}

#[test]
fn run_fixture() {
    let s = run::started(&result("run.json")).unwrap();
    assert_eq!((s.address.as_str(), s.name.as_deref(), s.cwd.as_deref()), ("t42", Some("rev-1"), Some("/home/fake/acme")));
    assert_eq!(s.first_message_sent, Some(true));
    // The started terminal is an agent the table would show once hc announces it.
    let t = donut_hc::HcTerminal::from_value(&result("run.json")).unwrap();
    assert!(t.is_agent() && t.labels.get("donut.started").map(String::as_str) == Some("phone"));
}
