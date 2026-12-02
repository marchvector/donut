//! HcHub: the herdr dashboard feed over the host's SSH connection. One `hc connect` channel is
//! subscribed for events (plain mode then carries only notifications); a second carries
//! requests. Gaps, `missed` and silence resubscribe for a fresh snapshot.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use donut_hc::{Applied, Message, Table};
use donut_ssh::{PtyEvent, Session};
use serde_json::json;

use crate::{on_runtime, DonutError, RUNTIME};

/// hc heartbeats every 15 s; three missed means the channel is dead.
const DEAD_AFTER: Duration = Duration::from_secs(45);

#[uniffi::export(with_foreign)]
pub trait HubObserver: Send + Sync {
    fn on_agents_changed(&self);
    /// Connection trouble; the hub keeps retrying. None once healthy again.
    fn on_hub_status(&self, problem: Option<String>);
}

#[derive(uniffi::Record, Clone)]
pub struct AgentRow {
    pub address: String,
    pub name: String,
    /// idle, working, done, blocked or error.
    pub state: String,
    /// permission, question or auth (when blocked).
    pub blocked_kind: Option<String>,
    pub message: Option<String>,
    pub cwd: Option<String>,
    pub turn: u64,
    pub status_ms: Option<u64>,
    pub blocked: bool,
}

#[derive(uniffi::Object)]
pub struct HcHub {
    session: Arc<Session>,
    table: Arc<Mutex<Table>>,
    requests: Arc<tokio::sync::Mutex<Option<LineChannel>>>,
    next_id: AtomicU64,
    stop: tokio::sync::watch::Sender<bool>,
}

/// A line-oriented hc channel over an SSH exec stream.
struct LineChannel {
    pty: donut_ssh::Pty,
    buf: Vec<u8>,
}

impl LineChannel {
    async fn open(session: &Session) -> Result<LineChannel, DonutError> {
        let pty = session.open_stream(&donut_hc::connect_command()).await?;
        Ok(LineChannel { pty, buf: Vec::new() })
    }

    fn send(&self, line: String) -> Result<(), DonutError> {
        Ok(self.pty.write(line.into_bytes())?)
    }

    async fn next_line(&mut self) -> Option<String> {
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                return Some(String::from_utf8_lossy(&line).into_owned());
            }
            match self.pty.recv().await {
                PtyEvent::Data(d) => self.buf.extend_from_slice(&d),
                PtyEvent::Exit(_) | PtyEvent::Closed => return None,
            }
        }
    }

    /// Send one request and wait for its reply (requests channel only: no notifications here).
    async fn call(&mut self, id: u64, method: &str, params: serde_json::Value) -> Result<serde_json::Value, DonutError> {
        self.send(donut_hc::request(id, method, params))?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let line = tokio::time::timeout_at(deadline, self.next_line())
                .await
                .map_err(|_| DonutError::Network { message: format!("hc {method} timed out") })?
                .ok_or(DonutError::Closed)?;
            match donut_hc::parse_line(&line) {
                Ok(Message::Response { id: got, result }) if got == id => return Ok(result),
                Ok(Message::Error { id: Some(got), message, kind, .. }) if got == id => {
                    return Err(DonutError::Network { message: kind.unwrap_or(message) })
                }
                _ => continue,
            }
        }
    }
}

impl HcHub {
    pub(crate) async fn start(session: Arc<Session>, observer: Arc<dyn HubObserver>) -> Result<Arc<HcHub>, DonutError> {
        let mut req = LineChannel::open(&session).await?;
        let hello = req.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await.map_err(|e| match e {
            DonutError::Closed => DonutError::Network { message: "hc is not installed or not on PATH on this host".into() },
            other => other,
        })?;
        if hello.get("generation").and_then(|g| g.as_u64()) != Some(donut_hc::GENERATION) {
            return Err(DonutError::Network { message: "unsupported hc protocol generation".into() });
        }
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let hub = Arc::new(HcHub {
            session,
            table: Arc::new(Mutex::new(Table::default())),
            requests: Arc::new(tokio::sync::Mutex::new(Some(req))),
            next_id: AtomicU64::new(10),
            stop,
        });
        RUNTIME.spawn(Self::events_loop(hub.session.clone(), hub.table.clone(), observer, stop_rx));
        Ok(hub)
    }

    async fn events_loop(
        session: Arc<Session>,
        table: Arc<Mutex<Table>>,
        observer: Arc<dyn HubObserver>,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) {
        let mut backoff = Duration::from_secs(1);
        loop {
            let problem = match Self::subscribe_once(&session, &table, &observer, &mut stop).await {
                Ok(()) => return, // stopped
                Err(e) => e.to_string(),
            };
            if session.is_closed() {
                observer.on_hub_status(Some("SSH connection closed".into()));
                return;
            }
            observer.on_hub_status(Some(problem));
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = stop.changed() => return,
            }
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    /// One subscription; returns Err to resubscribe, Ok(()) when stopped.
    async fn subscribe_once(
        session: &Session,
        table: &Mutex<Table>,
        observer: &Arc<dyn HubObserver>,
        stop: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), DonutError> {
        let mut ch = LineChannel::open(session).await?;
        ch.send(donut_hc::hello(1))?;
        ch.send(donut_hc::request(2, "events.subscribe", json!({})))?;
        let mut healthy = false;
        loop {
            let line = tokio::select! {
                l = tokio::time::timeout(DEAD_AFTER, ch.next_line()) => match l {
                    Ok(Some(l)) => l,
                    Ok(None) => return Err(DonutError::Network { message: "hc events channel closed".into() }),
                    Err(_) => return Err(DonutError::Network { message: "no heartbeat from hc".into() }),
                },
                _ = stop.changed() => return Ok(()),
            };
            let Ok(msg) = donut_hc::parse_line(&line) else { continue };
            let applied = match &msg {
                Message::Response { id: 2, result } => {
                    let terminals = result.get("terminals").and_then(|t| t.as_array()).cloned().unwrap_or_default();
                    table.lock().unwrap().snapshot(result.get("seq").and_then(|s| s.as_u64()).unwrap_or(0), &terminals);
                    Applied::Changed
                }
                Message::Error { id: Some(2), message, .. } => {
                    return Err(DonutError::Network { message: format!("subscribe failed: {message}") })
                }
                m => table.lock().unwrap().apply(m),
            };
            match applied {
                Applied::Changed => {
                    if !healthy {
                        healthy = true;
                        observer.on_hub_status(None);
                    }
                    observer.on_agents_changed();
                }
                Applied::Unchanged => {}
                Applied::NeedsSnapshot => {
                    return Err(DonutError::Network { message: "hc event gap; resubscribing".into() })
                }
            }
        }
    }
}

#[uniffi::export]
impl HcHub {
    /// Agents, blocked first, then most recent.
    pub fn agents(&self) -> Vec<AgentRow> {
        self.table
            .lock()
            .unwrap()
            .agents()
            .into_iter()
            .map(|t| {
                let st = t.status.clone().unwrap_or_default();
                AgentRow {
                    address: t.address.clone(),
                    name: t.display_name(),
                    state: if st.state.is_empty() { "idle".into() } else { st.state },
                    blocked_kind: st.kind,
                    message: st.msg,
                    cwd: t.cwd.clone(),
                    turn: t.turn,
                    status_ms: t.status_ms,
                    blocked: t.is_blocked(),
                }
            })
            .collect()
    }

    pub fn needs_you(&self) -> u32 {
        self.table.lock().unwrap().agents().iter().filter(|t| t.is_blocked()).count() as u32
    }

    /// Last `lines` of an agent's screen as text (read-only Peek).
    pub async fn read_screen(&self, address: String, lines: u32) -> Result<String, DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { message: "bad terminal address".into() });
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (session, requests) = (self.session.clone(), self.requests.clone());
        on_runtime(async move {
            let mut guard = requests.lock().await;
            if guard.is_none() {
                let mut ch = LineChannel::open(&session).await?;
                ch.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await?;
                *guard = Some(ch);
            }
            let res = guard
                .as_mut()
                .unwrap()
                .call(id, "terminal.read", json!({"terminal": address, "lines": lines.min(200)}))
                .await;
            if matches!(res, Err(DonutError::Closed)) {
                *guard = None; // reopen on next call
            }
            Ok(res?.get("text").and_then(|t| t.as_str()).unwrap_or("").to_owned())
        })
        .await
    }

    /// The PTY command that shows this agent full screen (open it with SSH or mosh).
    pub fn attach_command(&self, address: Option<String>) -> String {
        donut_hc::attach_command(address.as_deref())
    }

    pub fn close(&self) {
        let _ = self.stop.send(true);
    }
}
