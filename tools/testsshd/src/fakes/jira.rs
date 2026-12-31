//! The fake `twg` (#77): answers the app's exact Jira command (`donut_modules::jira::TWG_COMMAND`)
//! after reading its stdin (twg's argv, one argument per line), from the scenario's `work.jira`
//! fixtures, in the real script's frame. twg's state follows `capabilities.twg` (missing, signed
//! out), or `work.jira.state`; `upgrade` makes it report a version below its minimum.
//!
//! ```json
//! "work": {"jira": {
//!   "issues": [{"key": "ROCK-12", "url": "https://acme.example.net/browse/ROCK-12", "mine": true, "sprint": true,
//!               "fields": {"summary": "…", "status": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}}}}],
//!   "page_size": 2, "noise": "Last login: …"
//! }}
//! ```
//!
//! Issues are twg's work item shape and go back as they are (minus `mine` and `sprint`), so a
//! fixture can carry hostile text. A query keeps the issues its JQL's scope allows (`currentUser()`:
//! `mine`; `openSprints()`: `sprint`, and `project in (…)`; never a done one) whose summary holds
//! its `text ~ "…"`, a page at a time (cursor `p<offset>`). Like twg, anything that isn't one of the
//! app's reads is refused.

use serde::Deserialize;
use serde_json::{json, Value};

use super::probe::Tool;
use super::work::frame;
use crate::scenario::Scenario;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    #[serde(default)]
    pub issues: Vec<Value>,
    /// What twg does now, when it differs from the probe's `capabilities.twg`.
    #[serde(default)]
    pub state: Option<Tool>,
    /// twg reports a version below its minimum.
    #[serde(default)]
    pub upgrade: bool,
    /// At most this many per page, whatever `-n` asks (to exercise paging).
    #[serde(default)]
    pub page_size: Option<usize>,
    /// Lines a login shell prints before twg's JSON.
    #[serde(default)]
    pub noise: Option<String>,
    /// Answer every request with this stdout.
    #[serde(default)]
    pub raw: Option<String>,
}

/// The frame for one run (`stdin`: the argv lines).
pub fn answer(sc: &Scenario, stdin: &[u8]) -> (Vec<u8>, u32) {
    let fx = sc.work.as_ref().and_then(|w| w.jira.clone()).unwrap_or_default();
    let caps = sc.capabilities.clone().unwrap_or_default();
    let out = |v: Value| {
        let mut s = fx.noise.clone().map(|n| format!("{n}\n")).unwrap_or_default();
        s.push_str(&v.to_string());
        frame(if v["ok"] == false { 1 } else { 0 }, None, "", s.as_bytes())
    };
    match fx.state.or(caps.twg).unwrap_or(Tool::Missing) {
        Tool::Missing => return (frame(127, None, "sh: line 1: exec: twg: not found: command not found", b""), 0),
        Tool::LoggedOut | Tool::Locked => {
            return (out(json!({"ok": false, "error": {"code": "AUTH_REQUIRED", "summary": "Run twg login"}})), 0);
        }
        Tool::Ok => {}
    }
    if fx.upgrade {
        let adv = json!({"updatePolicy": {"mode": "block", "minimumVersion": "9.0.0", "currentVersion": "1.0.0"}});
        return (out(json!({"ok": true, "data": [], "runtime_advisories": adv})), 0);
    }
    if let Some(raw) = &fx.raw {
        return (frame(0, None, "", raw.as_bytes()), 0);
    }
    let argv: Vec<String> = String::from_utf8_lossy(stdin).lines().map(String::from).collect();
    if !donut_modules::jira::is_read_argv(&argv) {
        return (out(json!({"ok": false, "error": {"code": "REFUSED", "summary": "the fake twg answers donut's reads only"}})), 0);
    }
    let at = argv.iter().position(|a| a == "jira").unwrap_or(0);
    let flag = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned();
    if argv.get(at + 2).map(String::as_str) == Some("get") {
        let key = &argv[at + 3];
        return match fx.issues.iter().find(|i| i["key"] == key.as_str()) {
            Some(i) => (out(json!({"ok": true, "data": bare(i)})), 0),
            None => (out(json!({"ok": false, "error": {"code": "NOT_FOUND", "summary": format!("Issue {key} does not exist")}})), 0),
        };
    }
    let jql = flag("--jql").unwrap_or_default();
    let n: usize = flag("-n").and_then(|v| v.parse().ok()).unwrap_or(50);
    let n = fx.page_size.map_or(n, |p| p.min(n)).max(1);
    let from: usize = flag("--after").and_then(|c| c.strip_prefix('p').and_then(|o| o.parse().ok())).unwrap_or(0);
    let hits: Vec<&Value> = fx.issues.iter().filter(|i| matches(i, &jql)).collect();
    let page: Vec<Value> = hits.iter().skip(from).take(n).map(|i| json!({"data": bare(i)})).collect();
    let next = from + page.len();
    let more = next < hits.len();
    (out(json!({"ok": true, "data": {"items": page}, "pageInfo": {"hasNextPage": more, "endCursor": if more { Value::from(format!("p{next}")) } else { Value::Null }}})), 0)
}

fn bare(i: &Value) -> Value {
    let mut v = i.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("mine");
        o.remove("sprint");
    }
    v
}

fn matches(i: &Value, jql: &str) -> bool {
    let f = &i["fields"];
    if f["status"]["statusCategory"]["key"] == "done" {
        return false;
    }
    if jql.contains("assignee = currentUser()") && i["mine"] != true {
        return false;
    }
    if jql.contains("sprint in openSprints()") && i["sprint"] != true {
        return false;
    }
    if let Some(list) = jql.split_once("project in (").and_then(|(_, r)| r.split_once(')')).map(|(l, _)| l) {
        let project = i["key"].as_str().and_then(|k| k.split_once('-')).map(|(p, _)| p).unwrap_or("");
        if !list.split(',').any(|p| p.trim() == project) {
            return false;
        }
    }
    if let Some(text) = jql.split_once("text ~ \"").and_then(|(_, r)| r.split_once('"')).map(|(t, _)| t.to_lowercase()) {
        if !f["summary"].as_str().unwrap_or("").to_lowercase().contains(&text) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_modules::jira as j;
    use donut_modules::work::{parse_frame, Problem};

    fn scenario(caps: &str, work: &str) -> Scenario {
        let text = format!(r#"{{"description": "t", "capabilities": {caps}, "work": {work}, "expect": {{"hc": false}}}}"#);
        let dir = std::env::temp_dir().join(format!("donut-fake-twg-{}", std::process::id()));
        crate::scenario::load_str("t", &text, &dir, None, &dir).unwrap()
    }

    const FIX: &str = r#"{"jira": {"page_size": 1, "noise": "Last login: Mon", "issues": [
        {"key": "ROCK-1", "mine": true, "sprint": true, "fields": {"summary": "Fix launch", "status": {"name": "To Do", "statusCategory": {"key": "new"}}}},
        {"key": "FUEL-2", "sprint": true, "fields": {"summary": "Refuel", "status": {"name": "In Progress", "statusCategory": {"key": "indeterminate"}}}},
        {"key": "ROCK-3", "mine": true, "fields": {"summary": "Old", "status": {"name": "Done", "statusCategory": {"key": "done"}}}}]}}"#;

    fn run(sc: &Scenario, argv: &[String]) -> Result<j::Page, Problem> {
        j::parse_page(&parse_frame(&answer(sc, &j::stdin_for(argv).unwrap()).0, false).unwrap())
    }

    #[test]
    fn queries_page_and_filter_like_twg() {
        let sc = scenario(r#"{"twg": "ok"}"#, FIX);
        let p = run(&sc, &j::query_argv(&j::jql(j::View::Sprint, &[], ""), 50, None, None)).unwrap();
        assert_eq!((p.issues[0].key.as_str(), p.next.as_deref()), ("ROCK-1", Some("p1")), "a page of one, through the login noise");
        let p = run(&sc, &j::query_argv(&j::jql(j::View::Sprint, &[], ""), 50, Some("p1"), None)).unwrap();
        assert_eq!((p.issues[0].key.as_str(), p.next), ("FUEL-2", None));
        let mine = run(&sc, &j::query_argv(&j::jql(j::View::Mine, &[], ""), 50, None, None)).unwrap();
        assert_eq!(mine.issues.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["ROCK-1"], "done ones are left out");
        let fuel = run(&sc, &j::query_argv(&j::jql(j::View::Sprint, &["FUEL".into()], ""), 50, None, None)).unwrap();
        assert_eq!(fuel.issues[0].key, "FUEL-2");
        let text = run(&sc, &j::query_argv(&j::jql(j::View::All, &[], "refuel"), 50, None, None)).unwrap();
        assert_eq!(text.issues[0].key, "FUEL-2");
        assert_eq!(run(&sc, &j::get_argv("ROCK-3", None).unwrap()).unwrap().issues[0].summary, "Old");
        assert!(matches!(run(&sc, &j::get_argv("ROCK-9", None).unwrap()), Err(Problem::Failed(_))));
        let write = ["-o", "json", "--output-summary", "none", "jira", "workitem", "delete", "ROCK-1"].map(String::from);
        let f = parse_frame(&answer(&sc, format!("{}\n", write.join("\n")).as_bytes()).0, false).unwrap();
        assert!(matches!(j::parse_page(&f), Err(Problem::Failed(_))), "the fake refuses what isn't a read");
    }

    #[test]
    fn twg_states_come_back_as_the_script_prints_them() {
        let argv = j::query_argv("x", 5, None, None);
        assert_eq!(run(&scenario(r#"{"twg": "missing"}"#, "{}"), &argv), Err(Problem::Missing));
        assert_eq!(run(&scenario(r#"{"twg": "logged-out"}"#, "{}"), &argv), Err(Problem::LoggedOut));
        assert_eq!(run(&scenario(r#"{"twg": "ok"}"#, r#"{"jira": {"state": "logged-out"}}"#), &argv), Err(Problem::LoggedOut));
        assert_eq!(run(&scenario(r#"{"twg": "ok"}"#, r#"{"jira": {"upgrade": true}}"#), &argv), Err(Problem::Upgrade));
    }
}
