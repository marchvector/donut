//! The fake herdr-app side of hc (#72 #73): what the Spaces, Agents, Tabs and Panes modules read
//! and write, from a scenario's `herdr` field (the host's own `herdr-app` doc stays in
//! `hc.docs`, so the capability probe sees it).
//!
//! ```json
//! "herdr": {
//!   "machines": {"lab": {"spaces": [ … ]}},
//!   "git": {"/home/fake/src/api": {"repo": "acme-api", "branch": "spike", "ahead": 2}, "lab:/srv/gpu": {"repo": "gpu"}},
//!   "nest": {"": {"spaces": {"sp-docs": "sp-web"}}},
//!   "adopt": true,
//!   "away": ["lab"]
//! }
//! ```
//!
//! Answers: a docs-only `events.subscribe` (an empty snapshot, then `doc` events), `doc.get` of
//! `herdr-app` (the host's, or another machine's with `on`), `machine.list`, `machine.exec` of the
//! app's git and nest-file argv, `terminal.label` (pins: the table changes and a `labels` event
//! goes out), and `terminal.run` with `herdr.space` / `herdr.tab` labels (the terminal is created
//! and, with `adopt`, put into the doc as a new tab, as herdr-app would, with a `doc` event). Over
//! SSH: the app's exact git and nest-file commands. Never runs git or reads a real home.
//! Without a `herdr` field nothing here answers, so other scenarios behave as before.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::fake_run::Shared;
use crate::scenario::Scenario;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HerdrFake {
    /// Other hc machines and their `herdr-app` docs (each is listed by `machine.list`).
    #[serde(default)]
    pub machines: BTreeMap<String, Value>,
    /// Git info by folder (`machine:/dir` on another machine).
    #[serde(default)]
    pub git: BTreeMap<String, GitFact>,
    /// `~/.herdr-nest.json` by machine ("" for the host); a string is the file's raw bytes.
    #[serde(default)]
    pub nest: BTreeMap<String, Value>,
    /// Put a tab started from the phone into the doc, as herdr-app does (default true).
    #[serde(default = "yes")]
    pub adopt: bool,
    /// Machines listed as connected that answer nothing (`doc.get` and `machine.exec` fail with
    /// `machine_unreachable`): a machine that dropped off between list and read.
    #[serde(default)]
    pub away: Vec<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GitFact {
    pub repo: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
}

impl HerdrFake {
    pub fn validate(&self, at: &str) -> Result<(), String> {
        for m in self.machines.keys() {
            if !donut_herdr::doc::is_machine(m) {
                return Err(format!("{at}.machines: bad machine name {m:?}"));
            }
        }
        for k in self.git.keys() {
            let dir = k.split_once(':').map_or(k.as_str(), |(_, d)| d);
            if !dir.starts_with('/') {
                return Err(format!("{at}.git: {k:?} must be an absolute dir (or machine:/dir)"));
            }
        }
        for m in &self.away {
            if !self.machines.contains_key(m) {
                return Err(format!("{at}.away: {m:?} isn't one of the machines"));
            }
        }
        for k in self.nest.keys() {
            if !k.is_empty() && !self.machines.contains_key(k) {
                return Err(format!("{at}.nest: {k:?} is neither \"\" nor one of the machines"));
            }
        }
        Ok(())
    }
}

/// Per-connection state (in `fake_run::FakeHc`).
#[derive(Debug)]
pub struct State<C> {
    /// Channels with a docs-only subscription.
    pub doc_subs: Vec<C>,
    /// Docs changed on this connection (adopted tabs): "" for the host, else the machine.
    pub docs: BTreeMap<String, Value>,
    pub version: u64,
    pub doc_seq: u64,
}

impl<C> Default for State<C> {
    fn default() -> Self {
        State { doc_subs: Vec::new(), docs: BTreeMap::new(), version: 1, doc_seq: 0 }
    }
}

fn reply(id: &Value, result: Value) -> String {
    format!("{}\n", json!({"id": id, "jsonrpc": "2.0", "result": result}))
}

fn error(id: &Value, kind: &str) -> String {
    format!("{}\n", json!({"id": id, "jsonrpc": "2.0", "error": {"code": -32000, "message": kind, "data": {"kind": kind}}}))
}

/// Standard base64, as `machine.exec` reports output.
pub fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The git script's lines for `dirs` on `machine` ("" for the host).
fn git_lines(h: &HerdrFake, machine: &str, dirs: &[String]) -> Vec<u8> {
    let mut out = String::new();
    for (i, d) in dirs.iter().enumerate() {
        let key = if machine.is_empty() { d.clone() } else { format!("{machine}:{d}") };
        match h.git.get(&key) {
            Some(g) => {
                let top = format!("/fake/{}", g.repo);
                out.push_str(&format!("g\t{}\t{top}/.git\t{top}\t{}\t{} {}\n", i + 1, g.branch.as_deref().unwrap_or(""), g.ahead, g.behind));
            }
            None => out.push_str(&format!("n\t{}\n", i + 1)),
        }
    }
    out.into_bytes()
}

fn nest_bytes(h: &HerdrFake, machine: &str) -> Vec<u8> {
    match h.nest.get(machine) {
        // A string is the file's raw bytes (garbage, for the failure scenarios).
        Some(Value::String(raw)) => raw.clone().into_bytes(),
        Some(v) => v.to_string().into_bytes(),
        None => Vec::new(),
    }
}

/// The app's exact git or nest-file command over SSH: its stdout and exit status.
pub fn exec(cmd: &str, sc: &Scenario) -> Option<(Vec<u8>, u32)> {
    let h = sc.herdr.as_ref()?;
    if cmd == donut_herdr::nest::NEST_COMMAND {
        return Some((nest_bytes(h, ""), 0));
    }
    let dirs = donut_herdr::git::git_command_dirs(cmd)?;
    Some((git_lines(h, "", &dirs), 0))
}

/// The host's current `herdr-app` doc on this connection (adopted tabs included), or a machine's.
fn current_doc<C>(sc: &Scenario, h: &HerdrFake, st: &State<C>, machine: &str) -> Option<Value> {
    if let Some(v) = st.docs.get(machine) {
        return Some(v.clone());
    }
    if machine.is_empty() {
        sc.hc.as_ref()?.docs.get(donut_herdr::DOC_NAME).cloned()
    } else {
        h.machines.get(machine).cloned()
    }
}

/// Answer an hc request this fake owns; None to leave it to the main fake hc.
pub fn handle<C: Copy + PartialEq>(req: &Value, ch: C, sc: &Scenario, hc: &Shared<C>) -> Option<Vec<(C, String)>> {
    let h = sc.herdr.as_ref()?;
    let id = &req["id"];
    let p = &req["params"];
    let method = req["method"].as_str()?;
    let mut g = hc.lock().unwrap();
    match method {
        "events.subscribe" if p["docs"].as_array().is_some_and(|d| !d.is_empty()) => {
            g.herdr.doc_subs.push(ch);
            let seq = g.herdr.doc_seq;
            Some(vec![(ch, reply(id, json!({"seq": seq, "channel": null, "terminals": []})))])
        }
        "doc.get" if p["name"] == donut_herdr::DOC_NAME => {
            let machine = p["on"].as_str().unwrap_or("");
            if !machine.is_empty() && !h.machines.contains_key(machine) {
                return Some(vec![(ch, error(id, "machine_unknown"))]);
            }
            if h.away.iter().any(|m| m == machine) {
                return Some(vec![(ch, error(id, "machine_unreachable"))]);
            }
            let v = current_doc(sc, h, &g.herdr, machine);
            let version = if v.is_some() { g.herdr.version } else { 0 };
            Some(vec![(ch, reply(id, json!({"value": v, "version": version})))])
        }
        "machine.list" => {
            let machines: Vec<Value> = h.machines.keys().map(|m| json!({"name": m, "state": "connected", "id": format!("core-{m}"), "host": m, "target": m, "version": "0.1.23"})).collect();
            Some(vec![(ch, reply(id, json!({"machines": machines})))])
        }
        "machine.exec" => {
            let machine = p["on"].as_str().unwrap_or("");
            if !machine.is_empty() && !h.machines.contains_key(machine) {
                return Some(vec![(ch, error(id, "machine_unknown"))]);
            }
            if h.away.iter().any(|m| m == machine) {
                return Some(vec![(ch, error(id, "machine_unreachable"))]);
            }
            let argv: Vec<String> = p["argv"].as_array()?.iter().filter_map(|a| a.as_str().map(str::to_owned)).collect();
            let out = if argv == ["sh", "-c", donut_herdr::nest::NEST_SCRIPT] {
                nest_bytes(h, machine)
            } else if argv.len() >= 4 && argv[..4] == ["sh", "-c", donut_herdr::git::GIT_SCRIPT, "sh"] {
                git_lines(h, machine, &argv[4..])
            } else {
                // Nothing else runs on a fake machine.
                return Some(vec![(ch, error(id, "spawn_failed"))]);
            };
            Some(vec![(ch, reply(id, json!({"code": 0, "stdout": base64(&out), "stderr": "", "truncated": false, "timed_out": false, "ms": 1})))])
        }
        "terminal.label" => {
            let who = p["terminal"].as_str()?;
            let labels = p["labels"].as_object()?;
            let Some(t) = g.table.iter_mut().find(|t| t["address"] == who) else { return Some(vec![(ch, error(id, "not_found"))]) };
            if !t["labels"].is_object() {
                t["labels"] = json!({});
            }
            for (k, v) in labels {
                match v.as_str() {
                    Some("") => {
                        t["labels"].as_object_mut().unwrap().remove(k);
                    }
                    Some(s) => t["labels"][k] = json!(s),
                    None => return Some(vec![(ch, error(id, "invalid_params"))]),
                }
            }
            let terminal = t.clone();
            let mut out = vec![(ch, reply(id, terminal.clone()))];
            if let Some(events) = g.events {
                let seq = g.next_seq();
                let ev = json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": seq, "terminal": who, "type": "labels", "data": {"labels": terminal["labels"]}}});
                out.push((events, format!("{ev}\n")));
            }
            Some(out)
        }
        "terminal.run" if p["labels"].get(donut_herdr::view::SPACE_LABEL).is_some() => {
            let space = p["labels"][donut_herdr::view::SPACE_LABEL].as_str()?.to_owned();
            let tab = p["labels"][donut_herdr::view::TAB_LABEL].as_str().unwrap_or("").to_owned();
            let machine = p["on"].as_str().unwrap_or("").to_owned();
            if !machine.is_empty() && !h.machines.contains_key(&machine) {
                return Some(vec![(ch, error(id, "machine_unknown"))]);
            }
            let argv: Vec<String> = p["argv"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
            if argv.first().is_some_and(|a| a != "claude") {
                return Some(vec![(ch, error(id, "not_found"))]);
            }
            let bare = format!("t{}", 200 + g.started.len());
            let address = if machine.is_empty() { bare.clone() } else { format!("{machine}/{bare}") };
            let agent = !argv.is_empty();
            let cwd = p["cwd"].as_str().unwrap_or("/home/fake");
            let mut terminal = json!({
                "address": address, "name": null, "labels": p["labels"].clone(), "argv": argv, "cwd": cwd,
                "state": "live", "created_ms": 1763842000000u64 + g.started.len() as u64, "screen": "exact", "cols": 120, "rows": 40, "pid": 4300,
                "foreground": {"pid": 4301, "argv": [if agent { "claude" } else { "zsh" }], "cwd": cwd}, "status": null, "turn": 0,
            });
            if agent {
                terminal["status"] = json!({"state": "working", "app": "claude"});
                terminal["status_ms"] = json!(1763842001000u64);
            }
            g.started.push(terminal.clone());
            g.table.push(terminal.clone());
            let mut out = vec![(ch, reply(id, terminal.clone()))];
            if let Some(events) = g.events {
                let seq = g.next_seq();
                let ev = json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": seq, "terminal": address, "type": "created", "data": terminal}});
                out.push((events, format!("{ev}\n")));
            }
            if h.adopt && donut_herdr::doc::is_id(&tab) {
                if let Some(mut doc) = current_doc(sc, h, &g.herdr, &machine) {
                    let leaf = json!({"type": "block", "id": format!("p{bare}"), "content": {"terminal": bare}});
                    let adopted = doc["spaces"].as_array_mut().and_then(|spaces| spaces.iter_mut().find(|s| s["id"] == space.as_str())).and_then(|s| {
                        s["tabs"].as_array_mut().map(|tabs| tabs.push(json!({"id": tab, "root": {"type": "row", "id": tab, "children": [leaf]}})))
                    });
                    if adopted.is_some() {
                        g.herdr.docs.insert(machine.clone(), doc);
                        g.herdr.version += 1;
                        g.herdr.doc_seq += 1;
                        let ev = json!({"jsonrpc": "2.0", "method": "event", "params": {"seq": g.herdr.doc_seq, "type": "doc",
                            "data": {"name": donut_herdr::DOC_NAME, "version": g.herdr.version}}});
                        out.extend(g.herdr.doc_subs.iter().map(|c| (*c, format!("{ev}\n"))));
                    }
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// The scenario's `expect.herdr`: the view the app's own core builds from the scenario's doc,
/// terminals, git and nesting (default settings).
pub fn check_expect(sc: &Scenario) -> Result<(), String> {
    let Some(e) = sc.expect.get("herdr") else { return Ok(()) };
    let hc = sc.hc.as_ref().ok_or("expect.herdr needs hc")?;
    let h = sc.herdr.clone().unwrap_or_default();
    let mut docs = Vec::new();
    if let Some(v) = hc.docs.get(donut_herdr::DOC_NAME) {
        docs.push(donut_herdr::doc::parse(v, None)?);
    }
    for (m, v) in &h.machines {
        docs.push(donut_herdr::doc::parse(v, Some(m))?);
    }
    let terminals = hc.terminals.iter().filter_map(donut_hc::HcTerminal::from_value).map(|t| (t.address.clone(), t)).collect();
    let git = h
        .git
        .iter()
        .map(|(k, g)| {
            let (m, d) = k.split_once(':').unwrap_or(("", k));
            ((m.to_owned(), d.to_owned()), donut_herdr::GitInfo { repo: g.repo.clone(), branch: g.branch.clone(), ahead: g.ahead, behind: g.behind, linked: false })
        })
        .collect();
    let nest = h.nest.iter().filter_map(|(m, v)| Some((m.clone(), donut_herdr::nest::parse_nest(v.to_string().as_bytes())?))).collect();
    let w = donut_herdr::World { docs: &docs, terminals: &terminals, git: &git, nest: &nest, core_id: "" };
    let (v, _) = donut_herdr::build(&w, donut_herdr::Settings::default(), &mut donut_herdr::Prefs::default(), true);
    let names: Vec<Value> = v.spaces.iter().map(|s| json!(s.name)).collect();
    let groups: Vec<Value> = v.agents.groups.iter().map(|g| json!(g.title)).collect();
    for (k, want) in e.as_object().ok_or("expect.herdr: an object")? {
        let got = match k.as_str() {
            "spaces" => json!(names),
            "agents" => json!(v.agents.agents),
            "need_you" => json!(v.agents.need_you),
            "groups" => json!(groups),
            other => return Err(format!("expect.herdr.{other}: checked by nothing")),
        };
        if &got != want {
            return Err(format!("expect.herdr.{k}: got {got}, want {want}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenario() -> Scenario {
        crate::scenario::load("herdr-plus", &std::env::temp_dir().join("donut-herdr-fake-test")).unwrap()
    }

    fn call(sc: &Scenario, hc: &Shared<u32>, ch: u32, req: Value) -> Vec<(u32, Value)> {
        handle(&req, ch, sc, hc).unwrap().into_iter().map(|(c, l)| (c, serde_json::from_str(&l).unwrap())).collect()
    }

    #[test]
    fn base64_round_trips_through_the_app_decoder() {
        for s in ["", "a", "ab", "abc", "abcd", "g\t1\t/x\n"] {
            assert_eq!(donut_herdr::exec::decode(&base64(s.as_bytes())).unwrap(), s.as_bytes());
        }
    }

    #[test]
    fn answers_the_apps_git_and_nest_commands() {
        let sc = scenario();
        let (out, code) = exec(donut_herdr::nest::NEST_COMMAND, &sc).unwrap();
        assert_eq!(code, 0);
        assert!(donut_herdr::nest::parse_nest(&out).unwrap().spaces.contains_key("sp-docs"));
        let dirs = vec!["/home/fake/src/api/server".to_owned(), "/nowhere".to_owned()];
        let (out, _) = exec(&donut_herdr::git::git_command(&dirs), &sc).unwrap();
        let v = donut_herdr::git::parse_git(&out, 2);
        assert_eq!(v[0].1.as_ref().unwrap().repo, "acme-api");
        assert_eq!(v[1], (1, None));
        assert!(exec("sh -c 'git status'", &sc).is_none(), "only the app's exact commands");
    }

    #[test]
    fn a_phone_tab_is_created_adopted_and_announced() {
        let sc = scenario();
        let hc: Shared<u32> = Default::default();
        hc.lock().unwrap().table = sc.hc.as_ref().unwrap().terminals.clone();
        hc.lock().unwrap().events = Some(1);
        let sub = call(&sc, &hc, 2, json!({"id": 2, "method": "events.subscribe", "params": {"docs": ["herdr-app"]}}));
        assert_eq!(sub[0].1["result"]["terminals"], json!([]));
        let (params, tab) = donut_herdr::start::new_tab_params("sp-api", Some("/home/fake/src/api"), donut_herdr::start::NewTab::Shell, "").unwrap();
        let out = call(&sc, &hc, 3, json!({"id": 7, "method": "terminal.run", "params": params}));
        assert_eq!(out.iter().map(|(c, _)| *c).collect::<Vec<_>>(), [3, 1, 2], "reply, created event, doc event");
        assert_eq!(out[1].1["params"]["type"], "created");
        assert_eq!(out[2].1["params"]["type"], "doc");
        let doc = call(&sc, &hc, 3, json!({"id": 8, "method": "doc.get", "params": {"name": "herdr-app"}}));
        let d = donut_herdr::doc::from_get_result(&doc[0].1["result"], None).unwrap().unwrap();
        assert!(d.spaces.iter().find(|s| s.id == "sp-api").unwrap().tabs.iter().any(|t| t.id == tab), "adopted into the doc");
    }

    #[test]
    fn pins_are_labels_with_an_event() {
        let sc = scenario();
        let hc: Shared<u32> = Default::default();
        hc.lock().unwrap().table = sc.hc.as_ref().unwrap().terminals.clone();
        hc.lock().unwrap().events = Some(1);
        let out = call(&sc, &hc, 3, json!({"id": 4, "method": "terminal.label", "params": {"terminal": "t1", "labels": {"herdr.pinned": "1"}}}));
        assert_eq!(out[0].1["result"]["labels"]["herdr.pinned"], "1");
        assert_eq!(out[1].1["params"]["type"], "labels");
        let out = call(&sc, &hc, 3, json!({"id": 5, "method": "terminal.label", "params": {"terminal": "t1", "labels": {"herdr.pinned": ""}}}));
        assert!(out[0].1["result"]["labels"].get("herdr.pinned").is_none(), "an empty value removes it");
        let out = call(&sc, &hc, 3, json!({"id": 6, "method": "terminal.label", "params": {"terminal": "t999", "labels": {"a": "b"}}}));
        assert_eq!(out[0].1["error"]["data"]["kind"], "not_found");
    }

    #[test]
    fn other_machines() {
        let sc = scenario();
        let hc: Shared<u32> = Default::default();
        let list = call(&sc, &hc, 3, json!({"id": 1, "method": "machine.list", "params": {}}));
        assert_eq!(list[0].1["result"]["machines"][0]["name"], "lab");
        let doc = call(&sc, &hc, 3, json!({"id": 2, "method": "doc.get", "params": {"name": "herdr-app", "on": "lab"}}));
        assert!(doc[0].1["result"]["value"]["spaces"].is_array());
        let bad = call(&sc, &hc, 3, json!({"id": 3, "method": "doc.get", "params": {"name": "herdr-app", "on": "nope"}}));
        assert_eq!(bad[0].1["error"]["data"]["kind"], "machine_unknown");
        let argv = donut_herdr::git::git_argv(&["/srv/gpu".to_owned()]);
        let r = call(&sc, &hc, 3, json!({"id": 4, "method": "machine.exec", "params": {"argv": argv, "on": "lab"}}));
        let out = donut_herdr::exec::exec_stdout(&r[0].1["result"], 4096).unwrap();
        assert_eq!(donut_herdr::git::parse_git(&out, 1)[0].1.as_ref().unwrap().repo, "gpu-lab");
        let r = call(&sc, &hc, 3, json!({"id": 5, "method": "machine.exec", "params": {"argv": ["rm", "-rf", "/"], "on": "lab"}}));
        assert_eq!(r[0].1["error"]["data"]["kind"], "spawn_failed");
    }

    #[test]
    fn scenarios_without_herdr_are_untouched() {
        let sc = crate::scenario::load("default", &std::env::temp_dir().join("donut-herdr-fake-default")).unwrap();
        let hc: Shared<u32> = Default::default();
        assert!(handle(&json!({"id": 1, "method": "machine.list", "params": {}}), 3, &sc, &hc).is_none());
        assert!(exec(donut_herdr::nest::NEST_COMMAND, &sc).is_none());
    }
}
