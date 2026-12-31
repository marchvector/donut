//! The fake cswap (#74): testsshd answers the Account module's exact accounts script
//! (`donut_modules::account::ACCOUNTS_COMMAND`) and its `cswap switch <n>` command from the
//! scenario's `cswap` field, in the real script's `@@` section format: `cswap list --json`, a
//! process tree, hc's terminals with their pids, and the Claude Code session records.
//!
//! ```json
//! "cswap": {
//!   "active": 2,
//!   "accounts": [{"number": 1, "email": "one@example.com", "usage": {"fiveHour": {"pct": 12}}}],
//!   "sessions": [{"terminal": "t1", "name": "fix-login"}, {"terminal": "t2", "pinned": 1}]
//! }
//! ```
//!
//! `accounts` are passed through as cswap prints them (so a scenario can be hostile); `active`
//! marks the default login. Each session runs Claude Code in an hc terminal of the scenario:
//! the fake gives every terminal a shell pid and each session a child of it. `pinned` puts its
//! record under a `cswap run` profile. `switch_error` makes `cswap switch` fail with that text;
//! a switch that works changes the default for the rest of the server's life. `raw` answers the
//! accounts script with exactly that text (`${HEADER}` is its header line).

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::scenario::Scenario;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Cswap {
    #[serde(default)]
    pub active: Option<u32>,
    #[serde(default)]
    pub accounts: Vec<Value>,
    #[serde(default)]
    pub sessions: Vec<FakeSession>,
    #[serde(default)]
    pub switch_error: Option<String>,
    #[serde(default)]
    pub raw: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FakeSession {
    /// The hc terminal address it runs in.
    pub terminal: String,
    /// Started with `cswap run <n>`.
    #[serde(default)]
    pub pinned: Option<u32>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cwd: String,
}

impl Cswap {
    pub fn validate(&self, sc_terminals: &[String], at: &str) -> Result<(), String> {
        for (i, s) in self.sessions.iter().enumerate() {
            if !sc_terminals.contains(&s.terminal) {
                return Err(format!("{at}.sessions[{i}].terminal: no hc terminal {:?} in the scenario", s.terminal));
            }
        }
        if self.raw.is_some() && (!self.accounts.is_empty() || !self.sessions.is_empty()) {
            return Err(format!("{at}.raw: raw output stands alone"));
        }
        Ok(())
    }
}

/// The default login after switches, per scenario (a server runs one scenario).
static SWITCHED: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

fn active(sc: &Scenario, c: &Cswap) -> Option<u32> {
    SWITCHED.lock().unwrap().as_ref().and_then(|m| m.get(&sc.name).copied()).or(c.active)
}

fn number(a: &Value) -> Option<u64> {
    a.get("number").and_then(Value::as_u64)
}

fn terminals(sc: &Scenario) -> Vec<String> {
    sc.hc
        .as_ref()
        .map(|h| h.terminals.iter().filter_map(|t| t.get("address").and_then(Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// What the fake host prints for the accounts script.
pub fn output(sc: &Scenario) -> (Vec<u8>, u32) {
    let header = donut_modules::account::ACCOUNTS_HEADER;
    let Some(c) = sc.cswap.clone().or_else(|| sc.capabilities.as_ref().and_then(|k| k.cswap).filter(|&x| x).map(|_| Cswap::default())) else {
        return (format!("{header}\n@@NOCSWAP\n@@PS\n1 0\n@@TERMS\n@@END\n").into_bytes(), 0);
    };
    if let Some(raw) = &c.raw {
        return (raw.replace("${HEADER}", header).into_bytes(), 0);
    }
    let act = active(sc, &c);
    let accounts: Vec<Value> = c
        .accounts
        .iter()
        .map(|a| {
            let n = number(a);
            let mut a = a.clone();
            if let (Some(o), Some(n)) = (a.as_object_mut(), n) {
                o.insert("active".into(), json!(Some(n) == act.map(u64::from)));
            }
            a
        })
        .collect();
    let list = json!({"schemaVersion": 1, "activeAccountNumber": act, "accounts": accounts});
    let mut out = format!("{header}\n@@LIST\n{}\n@@PS\n", serde_json::to_string_pretty(&list).unwrap());
    let terms = terminals(sc);
    let shell = |i: usize| 1000 + 10 * i as u64;
    for i in 0..terms.len() {
        out.push_str(&format!("{} 1\n", shell(i)));
    }
    let mut recs = String::new();
    for s in &c.sessions {
        let Some(i) = terms.iter().position(|t| *t == s.terminal) else { continue };
        let pid = shell(i) + 1;
        out.push_str(&format!("{pid} {}\n", shell(i)));
        recs.push_str(&match s.pinned {
            Some(n) => format!("@@REC pinned {n}\n"),
            None => "@@REC default\n".into(),
        });
        recs.push_str(&json!({"pid": pid, "name": s.name, "cwd": s.cwd, "sessionId": "fake"}).to_string());
        recs.push('\n');
    }
    out.push_str("@@TERMS\n");
    if sc.hc.is_some() {
        let ts: Vec<Value> = terms.iter().enumerate().map(|(i, a)| json!({"address": a, "pid": shell(i), "state": "live"})).collect();
        out.push_str(&json!({"jsonrpc": "2.0", "id": 1, "result": {"terminals": ts}}).to_string());
        out.push('\n');
    }
    out.push_str(&recs);
    out.push_str("@@END\n");
    (out.into_bytes(), 0)
}

/// The answer to `cswap switch <n>` (the command already matched `switch_command(n)`).
pub fn switch(sc: &Scenario, n: u32) -> (Vec<u8>, u32) {
    let Some(c) = sc.cswap.clone() else {
        return (b"sh: cswap: command not found\n\n@@EXIT 127\n".to_vec(), 0);
    };
    if let Some(e) = &c.switch_error {
        return (format!("{}\n\n@@EXIT 1\n", json!({"error": e})).into_bytes(), 0);
    }
    if !c.accounts.iter().any(|a| number(a) == Some(n as u64)) {
        return (format!("{}\n\n@@EXIT 1\n", json!({"error": format!("no account {n}")})).into_bytes(), 0);
    }
    SWITCHED.lock().unwrap().get_or_insert_with(HashMap::new).insert(sc.name.clone(), n);
    (format!("{}\n\n@@EXIT 0\n", json!({"ok": true, "active": n})).into_bytes(), 0)
}

/// Answer the Account module's commands: Some when `cmd` is one of them.
pub fn answer(sc: &Scenario, cmd: &str) -> Option<(Vec<u8>, u32)> {
    if cmd == donut_modules::account::ACCOUNTS_COMMAND {
        return Some(output(sc));
    }
    donut_modules::account::parse_switch_command(cmd).map(|n| switch(sc, n))
}

/// The scenario's `expect.accounts`, checked through the app's parser:
/// `{"cswap": false}`, `{"cswap": true, "listed": false}`, or `{"active": n, "accounts": [n, …], "sessions": {"t1": n}, "pinned": ["t2"]}`.
pub fn check_expect(sc: &Scenario) -> Result<(), String> {
    let Some(want) = sc.expect.get("accounts") else { return Ok(()) };
    let want = want.as_object().ok_or("expect.accounts: an object")?;
    let x = donut_modules::account::parse_accounts(&output(sc).0).map_err(|_| "the fake cswap's output isn't the accounts script's".to_string())?;
    let name = &sc.name;
    for (k, v) in want {
        let ok = match k.as_str() {
            "cswap" => Some(x.cswap) == v.as_bool(),
            "listed" => Some(x.listed) == v.as_bool(),
            "active" => x.active.map(u64::from) == v.as_u64(),
            "accounts" => x.accounts.iter().map(|a| u64::from(a.number)).collect::<Vec<_>>() == v.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()).unwrap_or_default(),
            "sessions" => {
                let got: serde_json::Map<String, Value> = x.sessions.iter().map(|s| (s.address.clone(), json!(s.account))).collect();
                Some(&got) == v.as_object()
            }
            "pinned" => {
                let got: Vec<&str> = x.sessions.iter().filter(|s| s.pinned).map(|s| s.address.as_str()).collect();
                v.as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>()) == Some(got)
            }
            other => return Err(format!("expect.accounts.{other}: unknown (cswap, listed, active, accounts, sessions, pinned)")),
        };
        if !ok {
            return Err(format!("{name}: accounts {k} is not {v} ({x:?})"));
        }
    }
    Ok(())
}

/// The scenario's terminals, for validation.
pub fn scenario_terminals(sc_hc_terminals: &[Value]) -> Vec<String> {
    sc_hc_terminals.iter().filter_map(|t| t.get("address").and_then(Value::as_str).map(str::to_owned)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_modules::account as a;
    use std::path::Path;

    fn scenario(name: &str, json: &str) -> Scenario {
        crate::scenario::load_str(name, json, Path::new("."), None, Path::new("/tmp/donut-fake-cswap")).unwrap()
    }

    const SC: &str = r#"{"description": "x",
        "hc": {"terminals": [{"address": "t1", "agent": true}, {"address": "t2", "agent": true}, {"address": "t3"}]},
        "cswap": {"active": 2,
          "accounts": [{"number": 1, "email": "one@example.com", "usageStatus": "ok", "usage": {"fiveHour": {"pct": 12}}},
                       {"number": 2, "alias": "main", "usageStatus": "ok", "usage": {"sevenDay": {"pct": 80}}}],
          "sessions": [{"terminal": "t1", "name": "fix"}, {"terminal": "t2", "pinned": 1, "name": "docs"}]}}"#;

    #[test]
    fn the_app_parser_reads_the_fake() {
        let sc = scenario("cswap-read", SC);
        let x = a::parse_accounts(&output(&sc).0).unwrap();
        assert!(x.complete && x.cswap && x.listed);
        assert_eq!(x.active, Some(2));
        assert!(x.account(2).unwrap().active && !x.account(1).unwrap().active);
        assert_eq!(x.session("t1").map(|s| (s.account, s.pinned)), Some((Some(2), false)));
        assert_eq!(x.session("t2").map(|s| (s.account, s.pinned)), Some((Some(1), true)));
        assert_eq!(x.session("t3"), None);
    }

    #[test]
    fn switching_changes_the_default() {
        let sc = scenario("cswap-switch", SC);
        let (out, _) = answer(&sc, &a::switch_command(9)).unwrap();
        assert_eq!(a::parse_switch(&out), Err("no account 9".into()));
        let (out, _) = answer(&sc, &a::switch_command(1)).unwrap();
        assert_eq!(a::parse_switch(&out), Ok(()));
        let x = a::parse_accounts(&answer(&sc, a::ACCOUNTS_COMMAND).unwrap().0).unwrap();
        assert_eq!(x.active, Some(1));
        assert_eq!(x.session("t1").unwrap().account, Some(1), "an unpinned session follows the default");
        assert!(answer(&sc, "cswap switch 1").is_none());
        let failing = scenario("cswap-fail", &SC.replace("\"active\": 2,", "\"active\": 2, \"switch_error\": \"keychain is locked\","));
        assert_eq!(a::parse_switch(&switch(&failing, 1).0), Err("keychain is locked".into()));
    }

    #[test]
    fn without_cswap() {
        let x = a::parse_accounts(&output(&scenario("cswap-none", r#"{"description": "x", "hc": {}}"#)).0).unwrap();
        assert!(!x.cswap && x.complete);
        let only_cap = scenario("cswap-cap", r#"{"description": "x", "capabilities": {"cswap": true}}"#);
        let x = a::parse_accounts(&output(&only_cap).0).unwrap();
        assert!(x.cswap && x.listed && x.accounts.is_empty());
        assert_eq!(a::parse_switch(&switch(&scenario("cswap-none2", r#"{"description": "x"}"#), 1).0), Err("sh: cswap: command not found".into()));
    }

    #[test]
    fn bad_fields_are_refused() {
        for (json, why) in [
            (r#"{"description": "x", "hc": {}, "cswap": {"sessions": [{"terminal": "t9"}]}}"#, "no hc terminal"),
            (r#"{"description": "x", "cswap": {"raw": "x", "accounts": [{}]}}"#, "stands alone"),
            (r#"{"description": "x", "cswap": {"bogus": 1}}"#, "unknown field"),
        ] {
            let e = crate::scenario::load_str("t", json, Path::new("."), None, Path::new("/tmp/x")).unwrap_err();
            assert!(e.0.contains(why), "{json}: {e}");
        }
    }
}
