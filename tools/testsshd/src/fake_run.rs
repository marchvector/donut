//! The fake hc's `templates.list` / `terminal.run`: templates come from the donut-hc fixture,
//! runs start nothing (the dev server never runs programs for a client) but answer like hc and
//! announce the new terminal as a `created` event on the connection's events channel, so the
//! app's dashboard and tabs can be exercised end to end.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const TEMPLATES: &str = include_str!("../../../core/donut-hc/tests/fixtures/templates.json");

/// Per-connection fake hc state shared by its `hc connect` channels (`C`: the SSH channel id).
pub struct FakeHc<C> {
    /// The channel that subscribed to events, and the last seq sent on it.
    pub events: Option<C>,
    pub seq: u64,
    /// Terminals "started" on this connection (also in later snapshots).
    pub started: Vec<Value>,
}

impl<C> Default for FakeHc<C> {
    fn default() -> Self {
        FakeHc { events: None, seq: 0, started: Vec::new() }
    }
}

pub type Shared<C> = Arc<Mutex<FakeHc<C>>>;

impl<C> FakeHc<C> {
    /// The next event seq.
    pub fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }
}

pub fn templates_result() -> Value {
    let v: Value = serde_json::from_str(TEMPLATES).unwrap();
    v["result"].clone()
}

/// A run's result and, when a channel subscribed, the event line to send on it.
pub type Ran<C> = (Value, Option<(C, String)>);

/// What `terminal.run` answers: the result, plus the `created` event line for the events
/// channel; or an hc error kind.
pub fn run<C: Copy>(hc: &Shared<C>, params: &Value, taken: &[String], default_cwd: &str) -> Result<Ran<C>, &'static str> {
    let argv: Vec<String> = params["argv"].as_array().ok_or("invalid_params")?.iter().filter_map(|a| a.as_str().map(str::to_owned)).collect();
    let first = argv.first().ok_or("invalid_params")?;
    let templates = templates_result();
    let template = templates["templates"].as_array().unwrap().iter().find(|t| t["name"] == first.as_str()).cloned();
    if let Some(t) = &template {
        if t.get("error").is_some_and(|e| !e.is_null()) {
            return Err("invalid_template");
        }
    } else if first != "claude" {
        return Err("not_found");
    }
    let cwd = match params["cwd"].as_str() {
        Some(c) if std::path::Path::new(c).is_dir() => c.to_owned(),
        Some(_) => return Err("invalid_params"),
        None => default_cwd.to_owned(),
    };
    let name = params["name"].as_str().map(str::to_owned);
    let mut g = hc.lock().unwrap();
    if let Some(n) = &name {
        let started_names = g.started.iter().filter_map(|t| t["name"].as_str());
        if taken.iter().map(String::as_str).chain(started_names).any(|t| t == n) {
            return Err("name_taken");
        }
    }
    let address = format!("t{}", 100 + g.started.len());
    let prompt = argv.len() > 1;
    let terminal = json!({
        "address": address, "name": name, "labels": params["labels"].clone(), "argv": argv, "cwd": cwd,
        "state": "live", "created_ms": 1763842000000u64, "screen": "exact", "cols": 200, "rows": 120, "pid": 4242,
        "foreground": {"pid": 4243, "name": "2.1.330", "argv": ["claude"], "cwd": cwd},
        "status": {"state": "working", "app": "claude"}, "status_ms": 1763842001000u64, "turn": 0,
        "template": template.as_ref().map(|t| t["name"].clone()),
    });
    let mut result = terminal.clone();
    if template.is_some() {
        result["first_message"] = json!({"sent": true, "started": prompt});
    }
    g.started.push(terminal.clone());
    let event = g.events.map(|ch| {
        let seq = g.next_seq();
        let ev = json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": seq, "terminal": address, "type": "created", "data": terminal}});
        (ch, format!("{ev}\n"))
    });
    Ok((result, event))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_announce_created_terminals() {
        let hc: Shared<u32> = Default::default();
        hc.lock().unwrap().events = Some(7);
        hc.lock().unwrap().seq = 100;
        let tmp = std::env::temp_dir();
        let (r, ev) = run(&hc, &json!({"argv": ["reviewer", "go"], "cwd": tmp.to_str(), "name": "rev"}), &[], "/").unwrap();
        assert_eq!((r["address"].as_str(), r["first_message"]["sent"].as_bool()), (Some("t100"), Some(true)));
        let (ch, line) = ev.unwrap();
        assert_eq!(ch, 7);
        assert!(line.contains(r#""seq":101"#) && line.contains(r#""type":"created""#));
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "name": "rev"}), &[], "/").unwrap_err(), "name_taken");
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "name": "acme-eng-lead"}), &["acme-eng-lead".into()], "/").unwrap_err(), "name_taken");
        assert_eq!(run(&hc, &json!({"argv": ["broken"]}), &[], "/").unwrap_err(), "invalid_template");
        assert_eq!(run(&hc, &json!({"argv": ["rm", "-rf"]}), &[], "/").unwrap_err(), "not_found");
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "cwd": "/no/such/dir"}), &[], "/").unwrap_err(), "invalid_params");
        let (r2, _) = run(&hc, &json!({"argv": ["claude"]}), &[], "/").unwrap();
        assert_eq!((r2["address"].as_str(), r2.get("first_message")), (Some("t101"), None));
    }
}
