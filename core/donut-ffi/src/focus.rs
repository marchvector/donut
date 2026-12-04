//! Focus over FFI: one pinned agent, full screen. `HcHub.pinned` finds the pinned agent again
//! (after a relaunch or an hc restart), `send_reply` types a quick reply into its terminal
//! (`terminal.send`), `choices` reads the menu a blocked agent shows and `answer` picks one with a
//! single key press. The logic is `donut_hc::focus` (sans IO); this file only does the requests.

use std::sync::atomic::Ordering;
use std::time::Duration;

use donut_hc::focus::{self, ReplyError};
use donut_hc::HcTerminal;
use serde_json::json;

use crate::hub::{AgentRow, HcHub, LineChannel};
use crate::{on_runtime, DonutError};

/// hc's `terminal.send` waits up to 60 s for a person's unsent draft before typing.
const SEND_WAIT: Duration = Duration::from_secs(75);
const KEYS_WAIT: Duration = Duration::from_secs(20);

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FocusChoice {
    /// The digit that picks it ("1"-"9"); pass it back to `answer` with the label.
    pub key: String,
    pub label: String,
    /// The menu's cursor is on it (what Enter would pick).
    pub selected: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SendReceipt {
    /// The agent's turn when the text went in.
    pub turn: u64,
    /// Its status word then (none: it never said).
    pub status: Option<String>,
    /// It went `working` within a few seconds (none: it doesn't report status).
    pub started: Option<bool>,
}

fn bad(e: ReplyError) -> DonutError {
    DonutError::Network { detail: e.to_string() }
}

/// A `send_reply` failure's detail is hc's refusal of a blocked agent: the one failure a forced
/// send (`force: true`) can get past. Too long, empty, a transport error or any other refusal is
/// not, so the app offers "Send anyway" only for this.
#[uniffi::export]
pub fn reply_refused_as_blocked(detail: String) -> bool {
    detail == focus::send_error("blocked")
}

/// hc error kinds (`blocked`, `finished` …) become words; transport errors pass through.
fn words(e: DonutError) -> DonutError {
    match e {
        DonutError::Network { detail: message } if !message.is_empty() && message.chars().all(|c| c.is_ascii_lowercase() || c == '_') => {
            DonutError::Network { detail: focus::send_error(&message) }
        }
        other => other,
    }
}

fn receipt(v: &serde_json::Value) -> SendReceipt {
    SendReceipt {
        turn: v.get("turn").and_then(|t| t.as_u64()).unwrap_or(0),
        status: v.get("status").and_then(|s| s.as_str()).map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(24).collect()),
        started: v.get("started").and_then(|s| s.as_bool()),
    }
}

fn row(t: &HcTerminal) -> AgentRow {
    let st = t.status.clone().unwrap_or_default();
    AgentRow {
        address: t.address.clone(),
        name: t.display_name(),
        // A terminal that isn't live shows its hc state (finished, lost).
        state: if t.state != "live" { t.state.clone() } else if st.state.is_empty() { "idle".into() } else { st.state },
        blocked_kind: st.kind,
        message: st.msg.map(|m| donut_hc::shown(&m, donut_hc::MAX_NAME)).filter(|m| !m.is_empty()),
        cwd: t.cwd.clone(),
        turn: t.turn,
        status_ms: t.status_ms,
        blocked: t.is_blocked(),
        has_transcript: crate::transcript::transcript_path_of(t).is_some(),
    }
}

impl HcHub {
    /// One short request on the shared requests channel (reopened if it died), with its own
    /// deadline. A request that may wait long goes on its own channel (`send_on_own_channel`).
    async fn focus_request(&self, method: &'static str, params: serde_json::Value, wait: Duration) -> Result<serde_json::Value, DonutError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (session, requests) = (self.session.clone(), self.requests.clone());
        on_runtime(async move {
            let mut guard = requests.lock().await;
            LineChannel::drop_if_ended(&mut guard);
            if guard.is_none() {
                let mut ch = LineChannel::open(&session).await?;
                ch.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await?;
                *guard = Some(ch);
            }
            let res = guard.as_mut().unwrap().call_within(id, method, params, wait).await;
            if matches!(res, Err(DonutError::Closed)) {
                *guard = None;
            }
            res
        })
        .await
    }

    /// `terminal.send` on a channel of its own, opened for this send and closed after it: hc may
    /// hold the reply for up to a minute (a person's unsent draft), and on the shared requests
    /// channel that would queue every other request behind it (the transcript poll, choices,
    /// and the Esc / Ctrl+C keys meant to interrupt it).
    async fn send_on_own_channel(&self, params: serde_json::Value) -> Result<serde_json::Value, DonutError> {
        let session = self.session.clone();
        on_runtime(async move {
            let mut ch = LineChannel::open(&session).await?;
            ch.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await?;
            ch.call_within(2, "terminal.send", params, SEND_WAIT).await
        })
        .await
    }

    fn is_blocked_now(&self, address: &str) -> bool {
        self.table.lock().unwrap().terminals.get(address).is_some_and(HcTerminal::is_blocked)
    }

    /// The menu on screen when `address` is blocked; empty when it isn't (so a numbered list in
    /// ordinary output is never offered as answers).
    async fn current_choices(&self, address: &str) -> Result<Vec<focus::Choice>, DonutError> {
        if !donut_hc::is_address(address) {
            return Err(bad(ReplyError::BadAddress));
        }
        if !self.is_blocked_now(address) {
            return Ok(vec![]);
        }
        let screen = self
            .focus_request("terminal.read", json!({"terminal": address, "lines": focus::CHOICE_LINES}), KEYS_WAIT)
            .await?;
        Ok(focus::parse_choices(screen.get("text").and_then(|t| t.as_str()).unwrap_or("")))
    }
}

#[uniffi::export]
impl HcHub {
    /// The pinned agent now (`donut_hc::focus::resolve_pin`): `address` while it's live and still
    /// named `name`, else the one live agent named `name` (hc restarted and renumbered), else the
    /// address as it is (renamed, or ended); none when it's gone or can't be told apart. The app
    /// stores the row's address and name whenever they differ from the pin's.
    pub fn pinned(&self, address: String, name: String) -> Option<AgentRow> {
        let table = self.table.lock().unwrap();
        focus::resolve_pin(table.terminals.values(), &address, &name).map(row)
    }

    /// Type a quick reply into the agent's terminal and press Enter (hc `terminal.send`). hc
    /// refuses a blocked agent unless `force` (the text may answer its dialog).
    pub async fn send_reply(&self, address: String, text: String, force: bool) -> Result<SendReceipt, DonutError> {
        let params = focus::send_params(&address, &text, force).map_err(bad)?;
        let r = self.send_on_own_channel(params).await.map_err(words)?;
        Ok(receipt(&r))
    }

    /// Press one quick key (`esc`, `enter`, `ctrl+c`, a menu digit …); others are refused.
    pub async fn press_key(&self, address: String, key: String) -> Result<(), DonutError> {
        let params = focus::keys_params(&address, &key).map_err(bad)?;
        self.focus_request("terminal.keys", params, KEYS_WAIT).await.map_err(words)?;
        Ok(())
    }

    /// The options a blocked agent offers (Claude Code's permission prompt or question), read
    /// from its screen. Empty when it isn't blocked or shows no numbered menu.
    pub async fn choices(&self, address: String) -> Result<Vec<FocusChoice>, DonutError> {
        Ok(self
            .current_choices(&address)
            .await?
            .into_iter()
            .map(|c| FocusChoice { key: c.key, label: c.label, selected: c.selected })
            .collect())
    }

    /// Pick option `key` — only if the agent is still blocked on a menu whose option `key` reads
    /// `label`, so a tap never answers a question that replaced the one on screen.
    pub async fn answer(&self, address: String, key: String, label: String) -> Result<(), DonutError> {
        let now = self.current_choices(&address).await?;
        if !now.iter().any(|c| c.key == key && c.label == label) {
            return Err(DonutError::Network { detail: "The question changed; look again.".into() });
        }
        let params = focus::keys_params(&address, &key).map_err(bad)?;
        self.focus_request("terminal.keys", params, KEYS_WAIT).await.map_err(words)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_blocked_refusal_can_be_forced() {
        let detail = |e: DonutError| match e {
            DonutError::Network { detail } => detail,
            _ => unreachable!(),
        };
        assert!(reply_refused_as_blocked(detail(words(DonutError::Network { detail: "blocked".into() }))));
        assert!(!reply_refused_as_blocked(detail(bad(ReplyError::TooLong))));
        assert!(!reply_refused_as_blocked(detail(bad(ReplyError::Empty))));
        assert!(!reply_refused_as_blocked(detail(words(DonutError::Network { detail: "finished".into() }))));
        assert!(!reply_refused_as_blocked("hc terminal.send timed out".into()));
        assert!(!reply_refused_as_blocked(String::new()));
    }

    #[test]
    fn kinds_become_words_and_transport_errors_pass() {
        let w = |m: &str| match words(DonutError::Network { detail: m.into() }) {
            DonutError::Network { detail: message } => message,
            _ => unreachable!(),
        };
        assert_eq!(w("finished"), "That terminal has ended.");
        assert_eq!(w("hc terminal.send timed out"), "hc terminal.send timed out");
        assert!(matches!(words(DonutError::Closed), DonutError::Closed));
    }

    #[test]
    fn receipts_are_bounded() {
        let r = receipt(&json!({"turn": 7, "status": "idle", "started": true}));
        assert_eq!(r, SendReceipt { turn: 7, status: Some("idle".into()), started: Some(true) });
        let hostile = receipt(&json!({"status": format!("x\u{1b}[2J{}", "y".repeat(100))}));
        assert_eq!(hostile.turn, 0);
        assert_eq!(hostile.status.unwrap().len(), 24);
    }

    #[test]
    fn rows_show_ended_terminals() {
        let t = HcTerminal::from_value(&json!({"address": "t2", "name": "web", "state": "finished", "turn": 3, "cwd": "/home/u/web",
            "labels": {"claude.session": "00000000-0000-4000-8000-000000000001"}, "status": {"app": "claude", "state": "blocked"}}))
        .unwrap();
        let r = row(&t);
        assert_eq!((r.state.as_str(), r.blocked, r.has_transcript, r.turn), ("finished", false, true, 3));
        // A session label that names no transcript file (not a session id) offers no Chat.
        let bad = HcTerminal::from_value(&json!({"address": "t3", "cwd": "/home/u/web", "labels": {"claude.session": "s; rm"}})).unwrap();
        assert!(!row(&bad).has_transcript);
    }
}
