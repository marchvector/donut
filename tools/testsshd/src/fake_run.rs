//! The fake hc's per-connection state (the terminal table a scenario starts from, kept current by
//! its timeline) and `templates.list` / `terminal.run`: templates come from the scenario, runs
//! start nothing (the dev server never runs programs for a client) but answer like hc and
//! announce the new terminal as a `created` event on the connection's events channel, so the
//! app's dashboard and tabs can be exercised end to end.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

/// Per-connection fake hc state shared by its `hc connect` channels (`C`: the SSH channel id).
pub struct FakeHc<C> {
    /// The channel that subscribed to events, and the last seq sent on it.
    pub events: Option<C>,
    pub seq: u64,
    /// Terminals "started" on this connection (also in `table`).
    pub started: Vec<Value>,
    /// The current terminal table (what a snapshot returns), in order.
    pub table: Vec<Value>,
    /// terminal.read text by address.
    pub screens: std::collections::HashMap<String, String>,
    /// The scenario timeline has been started on this connection.
    pub timeline_started: bool,
    /// Every `hc connect` channel open on this connection (a restart ends them all).
    pub channels: Vec<C>,
    /// The fake herdr-app side (fakes/herdr.rs).
    pub herdr: crate::fakes::herdr::State<C>,
}

impl<C> Default for FakeHc<C> {
    fn default() -> Self {
        FakeHc { events: None, seq: 0, started: Vec::new(), table: Vec::new(), screens: Default::default(), timeline_started: false, channels: Vec::new(), herdr: Default::default() }
    }
}

pub type Shared<C> = Arc<Mutex<FakeHc<C>>>;

impl<C> FakeHc<C> {
    /// The next event seq.
    pub fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// Apply an hc event to the table, as hc itself would have changed it.
    pub fn apply(&mut self, terminal: &str, kind: &str, data: &Value) {
        if kind == "created" {
            self.table.push(data.clone());
            return;
        }
        if kind == "removed" {
            self.table.retain(|t| t["address"] != terminal);
            return;
        }
        let Some(t) = self.table.iter_mut().find(|t| t["address"] == terminal) else { return };
        match kind {
            "status" | "turn" | "title" | "labels" => {
                if let Some(v) = data.get(kind) {
                    t[kind] = v.clone();
                }
            }
            "finished" => {
                t["state"] = json!("finished");
                t["status"] = Value::Null;
            }
            "lost" => t["state"] = json!("lost"),
            "restarted" => t["state"] = json!("live"),
            _ => {}
        }
    }

    /// hc restarts: its channels end (returned, for the caller to close), the new core numbers
    /// events from `seq`, and terminals in `renumber` get new addresses. Programs keep running,
    /// so the table is otherwise kept.
    pub fn restart(&mut self, seq: u64, renumber: &std::collections::BTreeMap<String, String>) -> Vec<C> {
        self.seq = seq.saturating_sub(1);
        self.events = None;
        for t in &mut self.table {
            if let Some(new) = t["address"].as_str().and_then(|a| renumber.get(a)) {
                t["address"] = json!(new);
            }
        }
        // All at once: a renumbering may swap two addresses.
        let moved: Vec<(String, String)> = renumber.iter().filter_map(|(old, new)| Some((new.clone(), self.screens.remove(old)?))).collect();
        self.screens.extend(moved);
        std::mem::take(&mut self.channels)
    }

    /// The terminal's current status state (`blocked`, `working`, …).
    pub fn status_of(&self, terminal: &str) -> Option<&str> {
        self.table.iter().find(|t| t["address"] == terminal)?["status"]["state"].as_str()
    }
}

/// The donut-hc fixture's templates (the `default` scenario's).
#[cfg(test)]
fn fixture_templates() -> Value {
    let v: Value = serde_json::from_str(include_str!("../../../core/donut-hc/tests/fixtures/templates.json")).unwrap();
    v["result"].clone()
}

/// A run's result and, when a channel subscribed, the event line to send on it.
pub type Ran<C> = (Value, Option<(C, String)>);

/// What `terminal.run` answers: the result, plus the `created` event line for the events
/// channel; or an hc error kind.
pub fn run<C: Copy>(hc: &Shared<C>, params: &Value, taken: &[String], default_cwd: &str, templates: &Value) -> Result<Ran<C>, &'static str> {
    let argv: Vec<String> = params["argv"].as_array().ok_or("invalid_params")?.iter().filter_map(|a| a.as_str().map(str::to_owned)).collect();
    let first = argv.first().ok_or("invalid_params")?;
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
        let started_names = g.started.iter().chain(&g.table).filter_map(|t| t["name"].as_str());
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
    g.table.push(terminal.clone());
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
        let t = fixture_templates();
        hc.lock().unwrap().events = Some(7);
        hc.lock().unwrap().seq = 100;
        let tmp = std::env::temp_dir();
        let (r, ev) = run(&hc, &json!({"argv": ["reviewer", "go"], "cwd": tmp.to_str(), "name": "rev"}), &[], "/", &t).unwrap();
        assert_eq!((r["address"].as_str(), r["first_message"]["sent"].as_bool()), (Some("t100"), Some(true)));
        let (ch, line) = ev.unwrap();
        assert_eq!(ch, 7);
        assert!(line.contains(r#""seq":101"#) && line.contains(r#""type":"created""#));
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "name": "rev"}), &[], "/", &t).unwrap_err(), "name_taken");
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "name": "acme-eng-lead"}), &["acme-eng-lead".into()], "/", &t).unwrap_err(), "name_taken");
        assert_eq!(run(&hc, &json!({"argv": ["broken"]}), &[], "/", &t).unwrap_err(), "invalid_template");
        assert_eq!(run(&hc, &json!({"argv": ["rm", "-rf"]}), &[], "/", &t).unwrap_err(), "not_found");
        assert_eq!(run(&hc, &json!({"argv": ["claude"], "cwd": "/no/such/dir"}), &[], "/", &t).unwrap_err(), "invalid_params");
        let (r2, _) = run(&hc, &json!({"argv": ["claude"]}), &[], "/", &t).unwrap();
        assert_eq!((r2["address"].as_str(), r2.get("first_message")), (Some("t101"), None));
    }
}
