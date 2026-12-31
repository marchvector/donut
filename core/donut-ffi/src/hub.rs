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
/// How long `start` waits for the events subscription's first snapshot (or its first failure).
const FIRST_SNAPSHOT_WAIT: Duration = Duration::from_secs(10);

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
    /// hc knows its Claude session, so `transcript()` can show chat bubbles.
    pub has_transcript: bool,
}

#[derive(uniffi::Object)]
pub struct HcHub {
    pub(crate) session: Arc<Session>,
    /// hc's core id (from hello): push payloads carry it so the app finds the right host.
    core_id: String,
    pub(crate) table: Arc<Mutex<Table>>,
    pub(crate) requests: Arc<tokio::sync::Mutex<Option<LineChannel>>>,
    pub(crate) next_id: AtomicU64,
    stop: tokio::sync::watch::Sender<bool>,
    /// User layouts from the `donut.layouts` doc and resolved repo roots (layouts.rs).
    pub(crate) layouts: Arc<crate::layouts::LayoutCache>,
    /// Wall cards' screen-read throttle and cache (wall.rs).
    pub(crate) wall: Mutex<donut_layout::wall::Throttle>,
}

/// A line-oriented hc channel over an SSH exec stream.
pub(crate) struct LineChannel {
    pty: donut_ssh::Pty,
    buf: Vec<u8>,
    /// Bytes of `buf` already searched for a newline (each byte is scanned once).
    scanned: usize,
}

impl LineChannel {
    pub(crate) async fn open(session: &Session) -> Result<LineChannel, DonutError> {
        let pty = session.open_stream(&donut_hc::connect_command()).await?;
        Ok(LineChannel { pty, buf: Vec::new(), scanned: 0 })
    }

    pub(crate) fn send(&self, line: String) -> Result<(), DonutError> {
        Ok(self.pty.write(line.into_bytes())?)
    }

    /// The shared requests channel, unless hc has already ended it (it restarted, #22): then
    /// None, so the caller opens a fresh one instead of failing its request on a dead channel.
    /// Looks only at what has already arrived, so a request is never sent twice.
    pub(crate) fn drop_if_ended(slot: &mut Option<LineChannel>) {
        let Some(ch) = slot.as_mut() else { return };
        while let Some(ev) = ch.pty.try_recv() {
            match ev {
                PtyEvent::Data(d) => ch.buf.extend_from_slice(&d),
                PtyEvent::Exit(_) | PtyEvent::Closed => {
                    *slot = None;
                    return;
                }
            }
        }
    }

    pub(crate) async fn next_line(&mut self) -> Option<String> {
        // A snapshot of a few hundred terminals is well under a megabyte; refuse runaway lines.
        const MAX_LINE: usize = 4 << 20;
        loop {
            if let Some(off) = self.buf[self.scanned..].iter().position(|&b| b == b'\n') {
                let i = self.scanned + off;
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                self.scanned = 0;
                return Some(String::from_utf8_lossy(&line).into_owned());
            }
            self.scanned = self.buf.len();
            if self.buf.len() > MAX_LINE {
                self.buf.clear();
                self.scanned = 0;
                return None; // treated as a dead channel: the caller reconnects
            }
            match self.pty.recv().await {
                PtyEvent::Data(d) => self.buf.extend_from_slice(&d),
                PtyEvent::Exit(_) | PtyEvent::Closed => return None,
            }
        }
    }

    /// Send one request and wait for its reply (requests channel only: no notifications here).
    pub(crate) async fn call(&mut self, id: u64, method: &str, params: serde_json::Value) -> Result<serde_json::Value, DonutError> {
        self.call_within(id, method, params, Duration::from_secs(15)).await
    }

    /// `call` with its own deadline (hc's `terminal.send` may wait out a person's draft;
    /// terminal.run waits for the agent to be ready).
    pub(crate) async fn call_within(&mut self, id: u64, method: &str, params: serde_json::Value, wait: Duration) -> Result<serde_json::Value, DonutError> {
        self.send(donut_hc::request(id, method, params))?;
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let line = tokio::time::timeout_at(deadline, self.next_line())
                .await
                .map_err(|_| DonutError::Network { detail: format!("hc {method} timed out") })?
                .ok_or(DonutError::Closed)?;
            match donut_hc::parse_line(&line) {
                Ok(Message::Response { id: got, result }) if got == id => return Ok(result),
                Ok(Message::Error { id: Some(got), message, kind, .. }) if got == id => {
                    return Err(DonutError::Network { detail: kind.unwrap_or(message) })
                }
                _ => continue,
            }
        }
    }
}

impl HcHub {
    pub(crate) async fn start(session: Arc<Session>, observer: Arc<dyn HubObserver>) -> Result<Arc<HcHub>, DonutError> {
        let mut req = LineChannel::open(&session).await?;
        // An older hc answers with its own generation; a newer one refuses ours (#22). Either way
        // say which side to update, not hc's error kind.
        let skew = || DonutError::Network { detail: format!(
                "this host's hc speaks a different protocol generation than donut ({}); update donut or hc",
                donut_hc::GENERATION
            ),
        };
        let hello = req.call(1, "hello", json!({"generation": donut_hc::GENERATION})).await.map_err(|e| match e {
            DonutError::Closed => DonutError::Network { detail: "hc is not installed or not on PATH on this host".into() },
            DonutError::Network { detail: message } if message == "unsupported_generation" => skew(),
            other => other,
        })?;
        if hello.get("generation").and_then(|g| g.as_u64()) != Some(donut_hc::GENERATION) {
            return Err(skew());
        }
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let core_id = hello.get("core").and_then(|c| c.get("id")).and_then(|i| i.as_str()).unwrap_or("").to_owned();
        let hub = Arc::new(HcHub {
            session,
            core_id,
            table: Arc::new(Mutex::new(Table::default())),
            requests: Arc::new(tokio::sync::Mutex::new(Some(req))),
            next_id: AtomicU64::new(10),
            stop,
            layouts: Default::default(),
            wall: Default::default(),
        });
        // Return once the table holds hc's snapshot (or the first subscription failed), so the
        // caller's first `agents()` is the real list. Returning straight after hello raced the
        // subscription: the app's first read found an empty table and the list then hung on one
        // `on_agents_changed` call crossing two threads (Android posts it to the main thread,
        // where it reads the hub field `start`'s caller assigns). When that update didn't land,
        // a host with no timeline showed live with no agents for good: the multi-host#beta flake
        // ("Agents" with no rows after 15 s, under load).
        let (ready_tx, mut ready_rx) = tokio::sync::watch::channel(false);
        RUNTIME.spawn(Self::events_loop(hub.session.clone(), hub.table.clone(), observer, stop_rx, ready_tx));
        let _ = tokio::time::timeout(FIRST_SNAPSHOT_WAIT, ready_rx.wait_for(|r| *r)).await;
        Ok(hub)
    }

    async fn events_loop(
        session: Arc<Session>,
        table: Arc<Mutex<Table>>,
        observer: Arc<dyn HubObserver>,
        mut stop: tokio::sync::watch::Receiver<bool>,
        ready: tokio::sync::watch::Sender<bool>,
    ) {
        const FIRST_RETRY: Duration = Duration::from_secs(1);
        let mut backoff = FIRST_RETRY;
        loop {
            let mut healthy = false;
            let result = Self::subscribe_once(&session, &table, &observer, &mut stop, &mut healthy, &ready).await;
            // A first attempt that failed doesn't hold `start` up either.
            let _ = ready.send(true);
            let problem = match result {
                Ok(()) => return, // stopped
                Err(e) => e.to_string(),
            };
            if session.is_closed() {
                observer.on_hub_status(Some("SSH connection closed".into()));
                return;
            }
            observer.on_hub_status(Some(problem));
            // Back off only while hc keeps failing: once a subscription has worked, the next
            // trouble (a restart, a gap) is new and retries after a second, not after the
            // backoff that earlier, already-recovered gaps built up (#22).
            if healthy {
                backoff = FIRST_RETRY;
            }
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = stop.changed() => return,
            }
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    }

    /// One subscription; returns Err to resubscribe, Ok(()) when stopped. `healthy` is set once
    /// it has applied a snapshot or an event.
    async fn subscribe_once(
        session: &Session,
        table: &Mutex<Table>,
        observer: &Arc<dyn HubObserver>,
        stop: &mut tokio::sync::watch::Receiver<bool>,
        healthy: &mut bool,
        ready: &tokio::sync::watch::Sender<bool>,
    ) -> Result<(), DonutError> {
        let mut ch = LineChannel::open(session).await?;
        ch.send(donut_hc::hello(1))?;
        ch.send(donut_hc::request(2, "events.subscribe", json!({})))?;
        loop {
            let line = tokio::select! {
                l = tokio::time::timeout(DEAD_AFTER, ch.next_line()) => match l {
                    Ok(Some(l)) => l,
                    Ok(None) => return Err(DonutError::Network { detail: "hc events channel closed".into() }),
                    Err(_) => return Err(DonutError::Network { detail: "no heartbeat from hc".into() }),
                },
                _ = stop.changed() => return Ok(()),
            };
            let Ok(msg) = donut_hc::parse_line(&line) else { continue };
            let applied = match &msg {
                Message::Response { id: 2, result } => {
                    let terminals = result.get("terminals").and_then(|t| t.as_array()).cloned().unwrap_or_default();
                    table.lock().unwrap().snapshot(result.get("seq").and_then(|s| s.as_u64()).unwrap_or(0), &terminals);
                    let _ = ready.send(true);
                    Applied::Changed
                }
                Message::Error { id: Some(2), message, .. } => {
                    return Err(DonutError::Network { detail: format!("subscribe failed: {message}") })
                }
                m => table.lock().unwrap().apply(m),
            };
            match applied {
                Applied::Changed => {
                    if !*healthy {
                        *healthy = true;
                        observer.on_hub_status(None);
                    }
                    observer.on_agents_changed();
                }
                Applied::Unchanged => {}
                Applied::NeedsSnapshot => {
                    return Err(DonutError::Network { detail: "hc event gap; resubscribing".into() })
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
                    message: st.msg.map(|m| donut_hc::shown(&m, donut_hc::MAX_NAME)).filter(|m| !m.is_empty()),
                    cwd: t.cwd.clone(),
                    turn: t.turn,
                    status_ms: t.status_ms,
                    blocked: t.is_blocked(),
                    has_transcript: crate::transcript::transcript_path_of(t).is_some(),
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
            return Err(DonutError::Network { detail: "bad terminal address".into() });
        }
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

    /// The recent conversation of an agent's Claude session as chat bubbles (newest last). Reads
    /// only the transcript's tail over SFTP.
    pub async fn transcript(&self, address: String, limit: u32) -> Result<Vec<crate::Bubble>, DonutError> {
        let t = self.table.lock().unwrap().terminals.get(&address).cloned();
        let t = t.ok_or_else(|| DonutError::Network { detail: "no such terminal".into() })?;
        let session = t.labels.get("claude.session").cloned();
        let cwd = t.labels.get("claude.cwd").cloned().or(t.cwd.clone());
        let path = match (session, cwd) {
            (Some(s), Some(c)) => crate::transcript::transcript_path(&c, &s),
            _ => None,
        }
        .ok_or_else(|| DonutError::Network { detail: "hc doesn't know this terminal's Claude session".into() })?;
        let session = self.session.clone();
        on_runtime(async move {
            let sftp = donut_sftp::Sftp::over_ssh(&session).await?;
            let (bytes, truncated) = sftp.read_tail(&path, 512 * 1024).await?;
            Ok(crate::transcript::parse(&bytes, truncated, limit.clamp(1, 500) as usize))
        })
        .await
    }

    pub fn core_id(&self) -> String {
        self.core_id.clone()
    }

    /// Add (or refresh) this phone in the host's `~/.config/donut/devices.json`, which
    /// donut-notifier reads to know where to push. Merges by token; written atomically.
    /// `route` is an id the app chose for this host (never shown to other hosts); pushes carry it
    /// back, so a tap always opens the host that sent it — a host can't claim another's alerts.
    pub async fn register_device(&self, platform: String, token: String, label: String, env: String, route: String) -> Result<(), DonutError> {
        let session = self.session.clone();
        on_runtime(async move {
            let sftp = donut_sftp::Sftp::over_ssh(&session).await?;
            let _ = sftp.mkdir(".config/donut").await;
            let path = ".config/donut/devices.json";
            // Only "no such file" means an empty list; any other failure must not wipe other
            // phones' registrations.
            let mut list: Vec<serde_json::Value> = match sftp.read(path, 1024 * 1024).await {
                Ok(b) => serde_json::from_slice(&b)
                    .map_err(|_| DonutError::Network { detail: "devices.json on the host isn't valid; not touching it".into() })?,
                Err(_) if sftp.stat(path).await.is_err() => vec![],
                Err(e) => return Err(e.into()),
            };
            list.retain(|d| d["token"] != token.as_str() && !(d["label"] == label.as_str() && d["platform"] == platform.as_str()));
            list.push(json!({"platform": platform, "token": token, "label": label, "env": env, "route": route}));
            let body = serde_json::to_vec_pretty(&list).unwrap_or_default();
            Ok(sftp.write_atomic(path, &body).await?)
        })
        .await
    }

    /// The PTY command that shows this agent full screen (open it with SSH or mosh).
    pub fn attach_command(&self, address: Option<String>) -> String {
        donut_hc::attach_command(address.as_deref())
    }

    /// Stop the events feed (named `stop`: `close` collides with Kotlin's AutoCloseable).
    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }
}
