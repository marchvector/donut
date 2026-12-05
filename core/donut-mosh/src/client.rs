//! The SSP client loop: one UDP socket (replaced on roam), user state numbering, retransmit,
//! delayed acks, heartbeats and shutdown.

use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use crate::crypto::Session;
use crate::wire::{
    decode_host_message, decode_packet, encode_packet, encode_user_message, fragment, Assembler,
    HostEvent, Instruction, UserEvent, NO_TIMESTAMP,
};

const ACK_DELAY: Duration = Duration::from_millis(50);
const HEARTBEAT: Duration = Duration::from_secs(3);
const MIN_RTO: Duration = Duration::from_millis(80);
const MAX_RTO: Duration = Duration::from_secs(1);
/// Silence after which we rebind the socket (new source port, survives NAT/network changes).
const AUTO_ROAM_AFTER: Duration = Duration::from_secs(12);
/// An idle server only acks every ~3 s; warn after two missed heartbeats (mosh itself waits 6.5 s).
const STALE_AFTER: Duration = Duration::from_millis(6500);
/// The "state number" that means the sender is shutting down.
const SHUTDOWN_NUM: u64 = u64::MAX;

#[derive(Debug, Clone, PartialEq)]
pub enum MoshEvent {
    Host(HostEvent),
    /// No authentic packet for this long (None = heard from the server again).
    Stale(Option<Duration>),
    /// The server ended the session (remote shell exited) or we closed it.
    Closed,
}

enum Cmd {
    Keys(Vec<u8>),
    Resize(u16, u16),
    Roam,
    Close,
}

#[derive(Debug, thiserror::Error)]
pub enum MoshError {
    #[error(transparent)]
    Crypto(#[from] crate::crypto::CryptoError),
    #[error("udp: {0}")]
    Io(#[from] std::io::Error),
    #[error("session closed")]
    Closed,
}

/// Handle to a running session. Dropping it closes the session.
pub struct MoshClient {
    tx: mpsc::UnboundedSender<Cmd>,
    /// Mirrors the loop's `local_num`: every Keys/Resize command becomes exactly one new state.
    next_state: std::sync::atomic::AtomicU64,
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<MoshEvent>>,
}

impl MoshClient {
    /// Start talking to `mosh-server` at `server` with the key it printed. Must run inside a
    /// tokio runtime. `cols`/`rows` is the initial window, sent as the first user state.
    pub async fn connect(server: SocketAddr, key: &str, cols: u16, rows: u16) -> Result<MoshClient, MoshError> {
        let crypto = Session::from_printable_key(key)?;
        let socket = bind_for(server).await?;
        let (tx, cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, rx) = mpsc::unbounded_channel();
        let mut state = Loop::new(crypto, socket, server, ev_tx);
        state.push(UserEvent::Resize { cols, rows });
        tokio::spawn(state.run(cmd_rx));
        Ok(MoshClient { tx, next_state: std::sync::atomic::AtomicU64::new(1), rx: tokio::sync::Mutex::new(rx) })
    }

    /// Queue keystrokes; returns the client state number they belong to, which the server's
    /// `EchoAck` later confirms (used for local echo prediction).
    pub fn send_keys(&self, bytes: Vec<u8>) -> Result<u64, MoshError> {
        let n = self.next_state.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        self.tx.send(Cmd::Keys(bytes)).map_err(|_| MoshError::Closed)?;
        Ok(n)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), MoshError> {
        self.next_state.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.tx.send(Cmd::Resize(cols, rows)).map_err(|_| MoshError::Closed)
    }

    /// Rebind to a fresh local socket now (call on a network change); the server follows.
    pub fn roam(&self) -> Result<(), MoshError> {
        self.tx.send(Cmd::Roam).map_err(|_| MoshError::Closed)
    }

    pub fn close(&self) {
        let _ = self.tx.send(Cmd::Close);
    }

    /// Next event; `Closed` repeats once the session is over.
    pub async fn recv(&self) -> MoshEvent {
        self.rx.lock().await.recv().await.unwrap_or(MoshEvent::Closed)
    }
}

async fn bind_for(server: SocketAddr) -> std::io::Result<UdpSocket> {
    let local: SocketAddr = if server.is_ipv4() { "0.0.0.0:0".parse().unwrap() } else { "[::]:0".parse().unwrap() };
    let s = UdpSocket::bind(local).await?;
    s.connect(server).await?;
    Ok(s)
}

fn now16() -> u16 {
    (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() & 0xffff) as u16
}

struct Loop {
    crypto: Session,
    socket: UdpSocket,
    server: SocketAddr,
    events: mpsc::UnboundedSender<MoshEvent>,
    seq: u64,
    instruction_id: u64,
    assembler: Assembler,

    // Our (client→server) states: `local_num` is the newest; `pending` holds events of states
    // newer than what the server acknowledged.
    local_num: u64,
    server_acked: u64,
    pending: Vec<(u64, Vec<UserEvent>)>,
    last_sent_num: u64,
    last_send: Instant,

    // Their (server→client) state.
    remote_num: u64,
    ack_due: Option<Instant>,
    saved_ts: Option<(u16, Instant)>,
    srtt: Option<Duration>,

    last_heard: Instant,
    stale_reported: bool,
    stale_secs: u64,
    expected_rx_seq: u64,
    closing: bool,
}

impl Loop {
    fn new(crypto: Session, socket: UdpSocket, server: SocketAddr, events: mpsc::UnboundedSender<MoshEvent>) -> Loop {
        let now = Instant::now();
        Loop {
            crypto,
            socket,
            server,
            events,
            seq: 0,
            instruction_id: 0,
            assembler: Assembler::default(),
            local_num: 0,
            server_acked: 0,
            pending: Vec::new(),
            last_sent_num: 0,
            last_send: now - HEARTBEAT,
            remote_num: 0,
            ack_due: None,
            saved_ts: None,
            srtt: None,
            last_heard: now,
            stale_reported: false,
            stale_secs: 0,
            expected_rx_seq: 0,
            closing: false,
        }
    }

    fn push(&mut self, e: UserEvent) {
        self.local_num += 1;
        self.pending.push((self.local_num, vec![e]));
    }

    fn rto(&self) -> Duration {
        self.srtt.map(|r| (r * 2).clamp(MIN_RTO, MAX_RTO)).unwrap_or(MAX_RTO)
    }

    /// When the loop must wake next to send something.
    fn next_deadline(&self) -> Instant {
        let mut t = self.last_send + HEARTBEAT;
        if let Some(a) = self.ack_due {
            t = t.min(a);
        }
        if self.local_num > self.server_acked {
            t = t.min(if self.local_num > self.last_sent_num { Instant::now() } else { self.last_send + self.rto() });
        }
        // Wake at least twice a second for staleness reporting and auto-roam.
        t.min(Instant::now() + Duration::from_millis(500))
    }

    async fn send_state(&mut self) {
        let (old, new, diff) = if self.closing {
            (self.local_num, SHUTDOWN_NUM, Vec::new())
        } else if self.local_num > self.server_acked {
            let events: Vec<UserEvent> = self
                .pending
                .iter()
                .filter(|(n, _)| *n > self.server_acked)
                .flat_map(|(_, e)| e.iter().cloned())
                .collect();
            (self.server_acked, self.local_num, encode_user_message(&events))
        } else {
            (self.local_num, self.local_num, Vec::new())
        };
        let inst = Instruction { old_num: old, new_num: new, ack_num: self.remote_num, throwaway_num: self.server_acked, diff };
        let reply = match self.saved_ts.take() {
            Some((ts, at)) => ts.wrapping_add(at.elapsed().as_millis().min(60_000) as u16),
            None => NO_TIMESTAMP,
        };
        self.instruction_id += 1;
        for frag in fragment(self.instruction_id, &inst.encode()) {
            let dgram = self.crypto.seal(self.seq, &encode_packet(now16(), reply, &frag));
            self.seq += 1;
            let _ = self.socket.send(&dgram).await;
        }
        self.last_sent_num = self.local_num;
        self.last_send = Instant::now();
        self.ack_due = None;
    }

    fn receive(&mut self, dgram: &[u8]) -> bool {
        let Ok((seq, plain)) = self.crypto.open(dgram) else { return false };
        let Ok((ts, ts_reply, payload)) = decode_packet(&plain) else { return false };
        // Only a newer datagram proves the server is alive: a replayed or reordered one must not
        // refresh liveness or timing (an on-path attacker could otherwise hide an outage).
        let fresh = seq >= self.expected_rx_seq;
        if fresh {
            self.expected_rx_seq = seq + 1;
            self.last_heard = Instant::now();
            if self.stale_reported {
                self.stale_reported = false;
                let _ = self.events.send(MoshEvent::Stale(None));
            }
            self.saved_ts = Some((ts, Instant::now()));
        }
        if fresh && ts_reply != NO_TIMESTAMP {
            let rtt = Duration::from_millis(now16().wrapping_sub(ts_reply) as u64);
            if rtt < Duration::from_secs(5) {
                self.srtt = Some(match self.srtt {
                    Some(s) => (s * 7 + rtt) / 8,
                    None => rtt,
                });
            }
        }
        let Ok(Some(whole)) = self.assembler.add(payload) else { return true };
        let Ok(inst) = Instruction::decode(&whole) else { return true };

        if inst.ack_num > self.server_acked && inst.ack_num <= self.local_num {
            self.server_acked = inst.ack_num;
            let acked = self.server_acked;
            self.pending.retain(|(n, _)| *n > acked);
        }
        if inst.ack_num == SHUTDOWN_NUM && self.closing {
            let _ = self.events.send(MoshEvent::Closed);
            return false;
        }
        if inst.new_num == SHUTDOWN_NUM {
            // Server is going away (the remote shell exited): ack it, then stop. Its shutdown
            // state is the final screen, so the instruction carries the last diff: show it first
            // (what the shell printed as it exited, such as hc's "t1 was removed", was lost).
            if inst.old_num == self.remote_num && self.remote_num != SHUTDOWN_NUM {
                if let Ok(evs) = decode_host_message(&inst.diff) {
                    self.emit(evs);
                }
            }
            self.remote_num = SHUTDOWN_NUM;
            let _ = self.events.send(MoshEvent::Closed);
            return false;
        }
        if inst.new_num > self.remote_num {
            if inst.old_num == self.remote_num {
                match decode_host_message(&inst.diff) {
                    Ok(evs) => {
                        self.emit(evs);
                        self.remote_num = inst.new_num;
                    }
                    Err(_) => return true,
                }
            }
            // Either way tell the server where we are, so it diffs from a state we hold.
            self.ack_due.get_or_insert(Instant::now() + ACK_DELAY);
        }
        true
    }

    /// A host message's events, in the order the screen needs them.
    fn emit(&self, evs: Vec<HostEvent>) {
        // An echo ack describes the state the whole diff produces, but mosh-server puts it before
        // the diff's bytes. Report it after them, or a prediction is checked against a screen that
        // doesn't show its echo yet (and is wrongly dropped whenever the ack and echo share a diff,
        // as under latency).
        let (acks, rest): (Vec<_>, Vec<_>) = evs.into_iter().partition(|e| matches!(e, HostEvent::EchoAck(_)));
        for e in rest.into_iter().chain(acks) {
            let _ = self.events.send(MoshEvent::Host(e));
        }
    }

    async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<Cmd>) {
        let mut buf = vec![0u8; 65536];
        loop {
            let deadline = tokio::time::Instant::from_std(self.next_deadline());
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    // One state per command keeps numbering in step with MoshClient::send_keys; the
                    // diff still carries every unacked event, so bursts cost one datagram.
                    Some(Cmd::Keys(k)) => self.push(UserEvent::Keys(k)),
                    Some(Cmd::Resize(c, r)) => self.push(UserEvent::Resize { cols: c, rows: r }),
                    Some(Cmd::Roam) => self.rebind().await,
                    Some(Cmd::Close) | None => {
                        self.closing = true;
                        self.send_state().await;
                        let until = tokio::time::Instant::now() + Duration::from_millis(500);
                        while let Ok(Ok(n)) = tokio::time::timeout_at(until, self.socket.recv(&mut buf)).await {
                            if !self.receive(&buf[..n]) { break; }
                        }
                        let _ = self.events.send(MoshEvent::Closed);
                        return;
                    }
                },
                r = self.socket.recv(&mut buf) => {
                    if let Ok(n) = r {
                        let d = buf[..n].to_vec();
                        if !self.receive(&d) && (self.closing || self.remote_num == SHUTDOWN_NUM) {
                            self.send_state().await; // final ack
                            return;
                        }
                    }
                }
                _ = tokio::time::sleep_until(deadline) => {}
            }

            let now = Instant::now();
            let silent = now.saturating_duration_since(self.last_heard);
            if silent > STALE_AFTER {
                // Report once per whole second of silence, not on every wake-up.
                let secs = silent.as_secs();
                if !self.stale_reported || secs != self.stale_secs {
                    self.stale_secs = secs;
                    let _ = self.events.send(MoshEvent::Stale(Some(silent)));
                }
                self.stale_reported = true;
            }
            if silent > AUTO_ROAM_AFTER && now.saturating_duration_since(self.last_send) < HEARTBEAT {
                self.rebind().await;
                self.last_heard = now - Duration::from_secs(3); // don't rebind again immediately
            }
            let unsent = self.local_num > self.last_sent_num;
            let retransmit = self.local_num > self.server_acked && now >= self.last_send + self.rto();
            let ack = self.ack_due.is_some_and(|t| now >= t);
            let heartbeat = now >= self.last_send + HEARTBEAT;
            if unsent || retransmit || ack || heartbeat {
                self.send_state().await;
            }
        }
    }

    async fn rebind(&mut self) {
        if let Ok(s) = bind_for(self.server).await {
            self.socket = s;
            self.send_state().await;
        }
    }
}
