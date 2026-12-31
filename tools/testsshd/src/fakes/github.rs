//! The fake `gh` (#76): answers the app's exact GitHub command (`donut_modules::github::GH_COMMAND`)
//! after reading its stdin (a GraphQL request), from the scenario's `work.github` fixtures, in the
//! real script's frame. gh's state follows `capabilities.gh` (missing, signed out, a locked
//! keychain), or `work.github.state` when the probe's facts should disagree with what gh does now
//! (a keychain locked after the probe).
//!
//! ```json
//! "work": {"github": {
//!   "prs": [{"number": 12, "title": "…", "state": "OPEN", "repository": {"nameWithOwner": "acme-labs/rocket"}, "mine": true,
//!            "detail": {"body": "…", "latestReviews": {"nodes": []}}}],
//!   "issues": [{"number": 4, "title": "…", "state": "OPEN", "repository": {"nameWithOwner": "acme-labs/fuel"}}]
//! }}
//! ```
//!
//! Nodes are GitHub's GraphQL shape and go back as they are (minus `mine` and `detail`), so a
//! fixture can carry hostile text. A search keeps nodes of its kind that are open, match `mine`
//! (`involves:@me`) or its `repo:` words, and hold every other word in their title.

use serde::Deserialize;
use serde_json::{json, Value};

use super::probe::Tool;
use super::work::frame;
use crate::scenario::Scenario;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    #[serde(default)]
    pub prs: Vec<Value>,
    #[serde(default)]
    pub issues: Vec<Value>,
    /// What gh does now, when it differs from the probe's `capabilities.gh`.
    #[serde(default)]
    pub state: Option<Tool>,
    /// Answer every request with this stdout (hostile or broken output).
    #[serde(default)]
    pub raw: Option<String>,
}

const SIGNED_OUT: &str = "To get started with GitHub CLI, please run:  gh auth login";

/// The frame for one request (`stdin`), and the exit status of the channel.
pub fn answer(sc: &Scenario, stdin: &[u8]) -> (Vec<u8>, u32) {
    let fx = sc.work.as_ref().and_then(|w| w.github.clone()).unwrap_or_default();
    let caps = sc.capabilities.clone().unwrap_or_default();
    let darwin = caps.os.as_deref() == Some("Darwin");
    match fx.state.or(caps.gh).unwrap_or(Tool::Missing) {
        Tool::Missing => return (frame(127, None, "gh: command not found", b""), 0),
        Tool::LoggedOut => return (frame(4, darwin.then_some(false), SIGNED_OUT, b""), 0),
        // Over SSH a locked login keychain makes gh look signed out; the script's keychain check
        // tells them apart. Linux: the secret service can't be reached.
        Tool::Locked if darwin => return (frame(4, Some(true), SIGNED_OUT, b""), 0),
        Tool::Locked => return (frame(1, None, "failed to read token: org.freedesktop.secrets was not provided", b""), 0),
        Tool::Ok => {}
    }
    if let Some(raw) = &fx.raw {
        return (frame(0, None, "", raw.as_bytes()), 0);
    }
    let Ok(req) = serde_json::from_slice::<Value>(stdin) else {
        return (frame(1, darwin.then_some(false), "invalid request body: not JSON", b""), 0);
    };
    let vars = &req["variables"];
    let body = if let Some(q) = vars["q"].as_str() {
        search(&fx, q)
    } else if let (Some(o), Some(n), Some(num)) = (vars["o"].as_str(), vars["n"].as_str(), vars["num"].as_u64()) {
        let repo = format!("{o}/{n}");
        let pr = fx.prs.iter().find(|p| p["repository"]["nameWithOwner"] == repo.as_str() && p["number"].as_u64() == Some(num)).map(detail);
        json!({"data": {"repository": {"pullRequest": pr}}})
    } else {
        return (frame(1, None, "gh: a request donut's fake doesn't know", b""), 0);
    };
    (frame(0, None, "", body.to_string().as_bytes()), 0)
}

fn bare(node: &Value) -> Value {
    let mut n = node.clone();
    if let Some(o) = n.as_object_mut() {
        o.remove("mine");
        o.remove("detail");
    }
    n
}

fn detail(node: &Value) -> Value {
    let mut n = bare(node);
    if let (Some(o), Some(Value::Object(d))) = (n.as_object_mut(), node.get("detail")) {
        for (k, v) in d {
            o.insert(k.clone(), v.clone());
        }
    }
    n
}

fn search(fx: &Fixture, q: &str) -> Value {
    let words: Vec<&str> = q.split_whitespace().collect();
    let nodes = if words.contains(&"is:issue") { &fx.issues } else { &fx.prs };
    let repos: Vec<&str> = words.iter().filter_map(|w| w.strip_prefix("repo:")).collect();
    let text: Vec<String> = words.iter().filter(|w| !w.contains(':')).map(|w| w.to_lowercase()).collect();
    let mine = words.contains(&"involves:@me");
    let open = words.contains(&"is:open");
    let hits: Vec<Value> = nodes
        .iter()
        .filter(|n| !mine || n["mine"].as_bool() == Some(true))
        .filter(|n| !open || n["state"] == "OPEN")
        .filter(|n| repos.is_empty() || repos.iter().any(|r| n["repository"]["nameWithOwner"] == *r))
        .filter(|n| {
            let title = n["title"].as_str().unwrap_or("").to_lowercase();
            text.iter().all(|w| title.contains(w.as_str()))
        })
        .map(bare)
        .collect();
    json!({"data": {"search": {"issueCount": hits.len(), "nodes": hits}}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_modules::github as gh;
    use donut_modules::work::{parse_frame, Problem};

    fn scenario(caps: &str, work: &str) -> Scenario {
        let text = format!(r#"{{"description": "t", "capabilities": {caps}, "work": {work}, "expect": {{"hc": false}}}}"#);
        let dir = std::env::temp_dir().join(format!("donut-fake-gh-{}", std::process::id()));
        crate::scenario::load_str("t", &text, &dir, None, &dir).unwrap()
    }

    const FIX: &str = r#"{"github": {"prs": [
        {"number": 1, "title": "Fix launch", "state": "OPEN", "isDraft": false, "repository": {"nameWithOwner": "acme-labs/rocket"}, "mine": true, "detail": {"body": "Body"}},
        {"number": 2, "title": "Refuel", "state": "OPEN", "isDraft": false, "repository": {"nameWithOwner": "acme-labs/fuel"}},
        {"number": 3, "title": "Old", "state": "MERGED", "repository": {"nameWithOwner": "acme-labs/rocket"}, "mine": true}],
        "issues": [{"number": 9, "title": "Crash", "state": "OPEN", "repository": {"nameWithOwner": "acme-labs/fuel"}}]}}"#;

    fn ask(sc: &Scenario, body: String) -> donut_modules::work::Frame {
        parse_frame(&answer(sc, body.as_bytes()).0, false).unwrap()
    }

    #[test]
    fn searches_and_details_answer_from_the_fixtures() {
        let sc = scenario(r#"{"gh": "ok"}"#, FIX);
        let mine = gh::search_string(gh::View::Mine, gh::Kind::Pr, "", &[]).unwrap().0;
        let f = gh::parse_prs(&ask(&sc, gh::search_request(gh::Kind::Pr, &mine))).unwrap();
        assert_eq!(f.items.iter().map(|p| p.number).collect::<Vec<_>>(), [1], "mine and open");
        let w = vec!["acme-labs/fuel".to_string()];
        let watched = gh::search_string(gh::View::Watched, gh::Kind::Issue, "", &w).unwrap().0;
        assert_eq!(gh::parse_issues(&ask(&sc, gh::search_request(gh::Kind::Issue, &watched))).unwrap().items[0].number, 9);
        let text = gh::search_string(gh::View::Mine, gh::Kind::Pr, "refuel", &w).unwrap().0;
        assert_eq!(gh::parse_prs(&ask(&sc, gh::search_request(gh::Kind::Pr, &text))).unwrap().items[0].number, 2);
        let d = gh::parse_pr(&ask(&sc, gh::pr_request("acme-labs/rocket", 1).unwrap())).unwrap();
        assert_eq!(d.body, "Body");
        assert!(gh::parse_pr(&ask(&sc, gh::pr_request("acme-labs/rocket", 7).unwrap())).is_err());
    }

    #[test]
    fn gh_states_come_back_as_the_script_prints_them() {
        let req = || gh::search_request(gh::Kind::Pr, "is:pr");
        let p = |caps: &str, work: &str| gh::parse_prs(&ask(&scenario(caps, work), req())).unwrap_err();
        assert_eq!(p(r#"{"gh": "missing"}"#, "{}"), Problem::Missing);
        assert_eq!(p(r#"{"os": "Darwin", "gh": "logged-out"}"#, "{}"), Problem::LoggedOut);
        assert_eq!(p(r#"{"os": "Darwin", "gh": "locked"}"#, "{}"), Problem::KeychainLocked);
        assert_eq!(p(r#"{"gh": "locked"}"#, "{}"), Problem::KeychainLocked, "Linux: no secret service");
        assert_eq!(p(r#"{"os": "Darwin", "gh": "ok"}"#, r#"{"github": {"state": "locked"}}"#), Problem::KeychainLocked, "locked since the probe");
    }
}
