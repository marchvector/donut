//! hc `connect` JSON-RPC (line mode), sans IO: request encoding, message decoding, and the
//! terminal table that `events.subscribe` keeps current. Port of herdr-mobile's HcKit
//! (`Packages/HerdrKit/Sources/HcKit`), checked against the same recorded fixtures.
//!
//! Plain (non-framed) mode carries only notifications once a connection subscribes, so callers
//! use two `hc connect` channels: one subscribed for events, one for requests.

pub mod prompt;
pub mod run;

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

pub mod focus;

pub const GENERATION: u64 = 1;

/// Shell prefix so `hc` resolves over a non-interactive SSH exec (no profile → no ~/.local/bin).
pub const PATH_PREFIX: &str = r#"PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"; "#;

/// Command for an hc JSON-RPC channel.
pub fn connect_command() -> String {
    format!("sh -c '{PATH_PREFIX}exec hc connect'")
}

/// Command for a PTY that shows one hc terminal full screen (Ctrl+\ detaches), or the picker.
pub fn attach_command(address: Option<&str>) -> String {
    match address {
        Some(a) if is_address(a) => format!("sh -c '{PATH_PREFIX}exec hc attach {a}'"),
        _ => format!("sh -c '{PATH_PREFIX}exec hc'"),
    }
}

/// hc addresses are `t12` or `machine/t12`; anything else is refused before it reaches a shell.
pub fn is_address(a: &str) -> bool {
    !a.is_empty()
        && a.len() <= 128
        && a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
        && !a.starts_with(['-', '/', '.'])
}

// ------------------------------------------------------------------ codec

pub fn request(id: u64, method: &str, params: Value) -> String {
    let mut s = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
    s.push('\n');
    s
}

pub fn hello(id: u64) -> String {
    request(id, "hello", json!({"generation": GENERATION}))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Response { id: u64, result: Value },
    Error { id: Option<u64>, code: i64, kind: Option<String>, message: String },
    Event { seq: u64, terminal: String, kind: String, data: Value },
    Heartbeat { seq: u64 },
    /// The subscriber fell behind; `terminals` is a fresh snapshot.
    Missed { seq: u64, terminals: Vec<Value> },
    /// `hc events --json` style bare snapshot line.
    Snapshot { seq: u64, terminals: Vec<Value> },
}

#[derive(Debug, thiserror::Error, PartialEq)]
#[error("bad hc message: {0}")]
pub struct BadMessage(pub String);

pub fn parse_line(line: &str) -> Result<Message, BadMessage> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| BadMessage(e.to_string()))?;
    let o = v.as_object().ok_or_else(|| BadMessage("not an object".into()))?;
    let u = |o: &Map<String, Value>, k: &str| o.get(k).and_then(Value::as_u64);
    if let Some(err) = o.get("error").and_then(Value::as_object) {
        return Ok(Message::Error {
            id: u(o, "id"),
            code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
            kind: err.get("data").and_then(|d| d.get("kind")).and_then(Value::as_str).map(str::to_owned),
            message: err.get("message").and_then(Value::as_str).unwrap_or("").to_owned(),
        });
    }
    if let (Some(id), Some(result)) = (u(o, "id"), o.get("result")) {
        return Ok(Message::Response { id, result: result.clone() });
    }
    let params = o.get("params").and_then(Value::as_object);
    match (o.get("method").and_then(Value::as_str), params) {
        (Some("event"), Some(p)) => Ok(Message::Event {
            seq: u(p, "seq").unwrap_or(0),
            terminal: p.get("terminal").and_then(Value::as_str).unwrap_or("").to_owned(),
            kind: p.get("type").and_then(Value::as_str).unwrap_or("").to_owned(),
            data: p.get("data").cloned().unwrap_or(Value::Null),
        }),
        (Some("heartbeat"), Some(p)) => Ok(Message::Heartbeat { seq: u(p, "seq").unwrap_or(0) }),
        (Some("missed"), Some(p)) => Ok(Message::Missed {
            seq: u(p, "seq").unwrap_or(0),
            terminals: p.get("terminals").and_then(Value::as_array).cloned().unwrap_or_default(),
        }),
        (None, None) if o.contains_key("terminals") => Ok(Message::Snapshot {
            seq: u(o, "seq").unwrap_or(0),
            terminals: o.get("terminals").and_then(Value::as_array).cloned().unwrap_or_default(),
        }),
        _ => Err(BadMessage(format!("unrecognised: {}", line.chars().take(120).collect::<String>()))),
    }
}

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub state: String,
    pub app: Option<String>,
    /// permission, question or auth (when blocked).
    pub kind: Option<String>,
    pub msg: Option<String>,
}

impl Status {
    fn from(v: &Value) -> Option<Status> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        Some(Status { state: s("state")?, app: s("app"), kind: s("kind"), msg: s("msg") })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HcTerminal {
    pub address: String,
    pub name: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    /// live, finished, lost …
    pub state: String,
    pub status: Option<Status>,
    pub status_ms: Option<u64>,
    pub turn: u64,
    pub labels: BTreeMap<String, String>,
    /// argv[0] of the foreground process (`claude` for agents).
    pub foreground: Option<String>,
    /// The terminal that started it (`t3`; hc sets it once, at start): a helper's agent (#72).
    pub parent: Option<String>,
    /// When it started, ms since the epoch (a reused address has a different one).
    pub created_ms: Option<u64>,
}

impl HcTerminal {
    pub fn from_value(v: &Value) -> Option<HcTerminal> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        Some(HcTerminal {
            address: s("address")?,
            name: s("name"),
            title: s("title"),
            cwd: s("cwd"),
            state: s("state").unwrap_or_else(|| "live".into()),
            status: o.get("status").and_then(Status::from),
            status_ms: o.get("status_ms").and_then(Value::as_u64),
            turn: o.get("turn").and_then(Value::as_u64).unwrap_or(0),
            labels: labels(o.get("labels")),
            foreground: o
                .get("foreground")
                .and_then(|f| f.get("argv"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned()),
            parent: s("parent").filter(|p| is_address(p)),
            created_ms: o.get("created_ms").and_then(Value::as_u64),
        })
    }

    /// An agent: hc has a status app for it, or claude is in the foreground.
    pub fn is_agent(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.app.is_some()) || self.foreground.as_deref() == Some("claude")
    }

    pub fn is_blocked(&self) -> bool {
        self.state == "live" && self.status.as_ref().is_some_and(|s| s.state == "blocked")
    }

    /// Best human label: name, else title, else the cwd's last component, else the address.
    /// The host sets all of these, so the label is shown text only ([`shown`], at most
    /// [`MAX_NAME`] characters): no escapes, bidi overrides or zero-width tricks.
    pub fn display_name(&self) -> String {
        [self.name.as_deref(), self.title.as_deref(), self.cwd.as_deref().and_then(|c| c.rsplit('/').next())]
            .into_iter()
            .flatten()
            .map(|s| shown(s, MAX_NAME))
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| self.address.clone())
    }
}

/// Longest terminal label the apps show.
pub const MAX_NAME: usize = 200;

/// A character that may be shown: no C0/C1 controls, bidi overrides or zero-width tricks.
pub fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Host text made safe to show: printable characters only, at most `max` of them.
pub fn shown(s: &str, max: usize) -> String {
    s.chars().filter(|&c| printable(c)).take(max).collect()
}

fn labels(v: Option<&Value>) -> BTreeMap<String, String> {
    v.and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
        .unwrap_or_default()
}

/// Outcome of applying a message to the table.
#[derive(Debug, PartialEq)]
pub enum Applied {
    Changed,
    Unchanged,
    /// Gap in `seq` or an event we can't model: re-subscribe for a fresh snapshot.
    NeedsSnapshot,
}

/// The live set of terminals, kept current by `events.subscribe`.
#[derive(Debug, Default)]
pub struct Table {
    pub terminals: BTreeMap<String, HcTerminal>,
    pub seq: u64,
}

impl Table {
    pub fn snapshot(&mut self, seq: u64, terminals: &[Value]) {
        self.terminals = terminals
            .iter()
            .filter_map(HcTerminal::from_value)
            .map(|t| (t.address.clone(), t))
            .collect();
        self.seq = seq;
    }

    pub fn apply(&mut self, msg: &Message) -> Applied {
        match msg {
            Message::Snapshot { seq, terminals } | Message::Missed { seq, terminals } => {
                self.snapshot(*seq, terminals);
                Applied::Changed
            }
            Message::Heartbeat { seq } if *seq > self.seq => {
                // Events were sent that we never saw.
                Applied::NeedsSnapshot
            }
            Message::Event { seq, terminal, kind, data } => {
                if *seq <= self.seq {
                    return Applied::Unchanged;
                }
                if *seq != self.seq + 1 {
                    return Applied::NeedsSnapshot;
                }
                self.seq = *seq;
                self.event(terminal, kind, data)
            }
            _ => Applied::Unchanged,
        }
    }

    fn event(&mut self, address: &str, kind: &str, data: &Value) -> Applied {
        if kind == "created" {
            return match HcTerminal::from_value(data) {
                Some(t) => {
                    self.terminals.insert(t.address.clone(), t);
                    Applied::Changed
                }
                None => Applied::NeedsSnapshot,
            };
        }
        if kind == "removed" {
            self.terminals.remove(address);
            return Applied::Changed;
        }
        // A newer hc's event type (or `doc`) changes nothing the table models. Its seq was still
        // taken, so later events stay in order; resubscribing would only lose them (#22).
        const TERMINAL_EVENTS: &[&str] = &["status", "turn", "title", "labels", "finished", "lost", "restarted", "size", "keep"];
        if !TERMINAL_EVENTS.contains(&kind) {
            return Applied::Unchanged;
        }
        let Some(t) = self.terminals.get_mut(address) else { return Applied::NeedsSnapshot };
        let d = data.as_object();
        let str_of = |k: &str| d.and_then(|o| o.get(k)).and_then(Value::as_str).map(str::to_owned);
        match kind {
            "status" => t.status = d.and_then(|o| o.get("status")).and_then(Status::from),
            "turn" => {
                if let Some(n) = d.and_then(|o| o.get("turn")).and_then(Value::as_u64) {
                    t.turn = n;
                }
            }
            "title" => t.title = str_of("title").filter(|s| !s.is_empty()),
            "labels" => t.labels = labels(d.and_then(|o| o.get("labels"))),
            "finished" => {
                t.state = "finished".into();
                t.status = None;
            }
            "lost" => t.state = "lost".into(),
            "restarted" => t.state = "live".into(),
            "size" | "keep" => {}
            _ => return Applied::Unchanged,
        }
        Applied::Changed
    }

    /// Agents, blocked first, then most recently changed.
    pub fn agents(&self) -> Vec<&HcTerminal> {
        let mut v: Vec<&HcTerminal> = self.terminals.values().filter(|t| t.is_agent() && t.state == "live").collect();
        v.sort_by(|a, b| b.is_blocked().cmp(&a.is_blocked()).then(b.status_ms.cmp(&a.status_ms)));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_shell_safe() {
        assert!(is_address("t12"));
        assert!(is_address("lab-box/t9"));
        assert!(!is_address("t1; rm -rf ~"));
        assert!(!is_address("-x"));
        assert!(!is_address("$(id)"));
        assert_eq!(attach_command(Some("t1;x")), attach_command(None));
        assert!(attach_command(Some("t3")).ends_with("exec hc attach t3'"));
    }

    #[test]
    fn reads_parent_and_created() {
        let t = HcTerminal::from_value(&json!({"address": "t8", "parent": "t3", "created_ms": 1763842000000u64})).unwrap();
        assert_eq!((t.parent.as_deref(), t.created_ms), (Some("t3"), Some(1763842000000)));
        let t = HcTerminal::from_value(&json!({"address": "t8", "parent": "$(id)"})).unwrap();
        assert_eq!(t.parent, None, "not an address: no parent");
    }

    #[test]
    fn decodes_error_with_kind() {
        let m = parse_line(r#"{"error":{"code":-32000,"data":{"kind":"not_found"},"message":"not_found"},"id":4,"jsonrpc":"2.0"}"#).unwrap();
        assert_eq!(m, Message::Error { id: Some(4), code: -32000, kind: Some("not_found".into()), message: "not_found".into() });
    }
}
