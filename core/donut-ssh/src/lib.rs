//! SSH client for donut: pinned host keys, device-key auth through a native signer, PTY and exec
//! channels.
//!
//! Private keys never enter Rust: the app passes a [`DeviceSigner`] backed by the Secure Enclave
//! (iOS) or StrongBox/Keystore (Android) that returns a DER ECDSA P-256 signature.

mod net;
mod sig;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{HashAlg, PublicKey};
use russh::{ChannelMsg, Disconnect, Pty as PtyMode};
use tokio::sync::{mpsc, Mutex};

pub use net::Timeouts;
pub use sig::{der_to_ssh_ecdsa, fingerprint};
/// Re-exported so subsystem users (SFTP) name the same channel types.
pub use russh;

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("host key not pinned; server presented {fingerprint}")]
    HostKeyUnpinned { fingerprint: String },
    #[error("host key mismatch: expected {expected}, got {got}")]
    HostKeyMismatch { expected: String, got: String },
    #[error("authentication rejected for {user}")]
    AuthRejected { user: String },
    #[error("bad device key: {0}")]
    BadKey(String),
    #[error("signer failed: {0}")]
    Signer(String),
    /// The host name doesn't resolve (a typo, or DNS on this network is down).
    #[error("can't find {host}: the name doesn't resolve. Check the spelling, or this network's DNS")]
    Unresolvable { host: String },
    /// Nothing answered the TCP connect in time (host off, or only reachable over a VPN such as
    /// Tailscale that isn't connected).
    #[error("no answer from {host} port {port} after {secs} s. The host may be off, or reachable only over a VPN (such as Tailscale) that isn't connected")]
    ConnectTimeout { host: String, port: u16, secs: u64 },
    /// The TCP connect failed outright (refused, no route).
    #[error("can't reach {host} port {port}: {reason}")]
    Unreachable { host: String, port: u16, reason: String },
    /// Something answered, but it doesn't speak SSH: a Wi-Fi sign-in page, a proxy, or another
    /// service on that port. Nothing the server sent is shown (it's untrusted).
    #[error("{host} port {port} answered, but not with SSH: {looks_like}")]
    NotSsh { host: String, port: u16, looks_like: String },
    /// TCP connected, but the SSH handshake and login didn't finish in time.
    #[error("{host} port {port} accepted the connection, but SSH didn't finish within {secs} s. The network may be very slow, or something is in the way")]
    HandshakeTimeout { host: String, port: u16, secs: u64 },
    #[error("ssh: {0}")]
    Protocol(String),
    #[error("channel closed")]
    Closed,
}

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        SshError::Protocol(e.to_string())
    }
}

/// The device key, held by the platform keystore.
pub trait DeviceSigner: Send + Sync {
    /// OpenSSH public key line, e.g. `ecdsa-sha2-nistp256 AAAA... donut`.
    fn public_key_openssh(&self) -> String;
    /// ECDSA P-256 over SHA-256 of `data`, DER encoded (what SecKey / java.security return).
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    /// `SHA256:...` OpenSSH fingerprint of the server's host key. `None` fails the connect with
    /// [`SshError::HostKeyUnpinned`] so the UI can show the fingerprint and ask (no silent TOFU).
    pub host_key_pin: Option<String>,
}

struct PinHandler {
    pin: Option<String>,
    seen: Arc<std::sync::Mutex<Option<String>>>,
}

impl client::Handler for PinHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            return Ok(false);
        };
        let fp = fingerprint(key);
        let ok = self.pin.as_deref() == Some(fp.as_str());
        *self.seen.lock().unwrap() = Some(fp);
        Ok(ok)
    }
}

struct NativeSigner<'a>(&'a dyn DeviceSigner);

impl russh::Signer for NativeSigner<'_> {
    type Error = SignErr;

    async fn auth_sign(
        &mut self,
        _key: &russh::keys::agent::AgentIdentity,
        _hash_alg: Option<HashAlg>,
        mut to_sign: Vec<u8>,
    ) -> Result<Vec<u8>, Self::Error> {
        let der = self.0.sign_der(to_sign.clone()).map_err(SignErr::Native)?;
        let blob = der_to_ssh_ecdsa(&der).map_err(SignErr::Native)?;
        sig::append_signature(&mut to_sign, "ecdsa-sha2-nistp256", &blob);
        Ok(to_sign)
    }
}

#[derive(Debug)]
enum SignErr {
    Native(String),
    Send,
}

impl From<russh::SendError> for SignErr {
    fn from(_: russh::SendError) -> Self {
        SignErr::Send
    }
}

/// An authenticated SSH connection. Cheap to share; channels are opened on demand.
pub struct Session {
    handle: Handle<PinHandler>,
    peer: SocketAddr,
}

impl Session {
    /// [`Session::connect_with`] the default [`Timeouts`].
    pub async fn connect(target: &Target, signer: &dyn DeviceSigner) -> Result<Session, SshError> {
        Self::connect_with(target, signer, Timeouts::default()).await
    }

    /// Resolve, connect and authenticate, each stage bounded by `timeouts`, so a dead network,
    /// a black-holed address or a host that never finishes SSH fails with a clear error instead
    /// of hanging.
    pub async fn connect_with(target: &Target, signer: &dyn DeviceSigner, timeouts: Timeouts) -> Result<Session, SshError> {
        let public = PublicKey::from_openssh(signer.public_key_openssh().trim())
            .map_err(|e| SshError::BadKey(e.to_string()))?;
        let (tcp, peer) = net::open(&target.host, target.port, &timeouts).await?;
        let (stream, sniffed) = net::Sniff::new(tcp);
        let deadline = timeouts.handshake;
        let started = tokio::time::timeout(deadline, Self::handshake(target, public, signer, stream)).await;
        let not_ssh = || {
            net::not_ssh(&sniffed.lock().unwrap()).map(|looks_like| SshError::NotSsh {
                host: target.host.clone(),
                port: target.port,
                looks_like: looks_like.into(),
            })
        };
        match started {
            Ok(Ok(handle)) => Ok(Session { handle, peer }),
            // A host-key or auth verdict is the real answer even if the bytes looked odd.
            Ok(Err(e @ (SshError::HostKeyUnpinned { .. } | SshError::HostKeyMismatch { .. } | SshError::AuthRejected { .. } | SshError::BadKey(_) | SshError::Signer(_)))) => Err(e),
            Ok(Err(e)) => Err(not_ssh().unwrap_or(e)),
            Err(_) => Err(not_ssh().unwrap_or(SshError::HandshakeTimeout {
                host: target.host.clone(),
                port: target.port,
                secs: deadline.as_secs_f64().ceil() as u64,
            })),
        }
    }

    async fn handshake(target: &Target, public: PublicKey, signer: &dyn DeviceSigner, stream: net::Sniff) -> Result<Handle<PinHandler>, SshError> {
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(15)),
            keepalive_max: 3,
            nodelay: true,
            ..Default::default()
        });
        let seen = Arc::new(std::sync::Mutex::new(None));
        let handler = PinHandler { pin: target.host_key_pin.clone(), seen: seen.clone() };
        let mut handle = match client::connect_stream(config, stream, handler).await {
            Ok(h) => h,
            Err(e) => {
                if let Some(got) = seen.lock().unwrap().clone() {
                    return Err(match &target.host_key_pin {
                        None => SshError::HostKeyUnpinned { fingerprint: got },
                        Some(p) if *p != got => {
                            SshError::HostKeyMismatch { expected: p.clone(), got }
                        }
                        Some(_) => e.into(),
                    });
                }
                return Err(e.into());
            }
        };
        let res = handle
            .authenticate_publickey_with(
                &target.user,
                public,
                None,
                &mut NativeSigner(signer),
            )
            .await
            .map_err(|e| match e {
                SignErr::Native(m) => SshError::Signer(m),
                SignErr::Send => SshError::Closed,
            })?;
        if !res.success() {
            return Err(SshError::AuthRejected { user: target.user.clone() });
        }
        Ok(handle)
    }

    /// The address the SSH connection actually reached. mosh's UDP goes here, not to a fresh
    /// lookup of the name, which could pick another address family the server isn't on.
    pub fn peer_addr(&self) -> SocketAddr {
        self.peer
    }

    /// Run a command without a PTY and collect stdout (stderr is appended after it).
    pub async fn exec(&self, command: &str) -> Result<ExecOutput, SshError> {
        let mut ch = self.handle.channel_open_session().await?;
        ch.exec(true, command).await?;
        let mut out = ExecOutput::default();
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => out.stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => out.exit_status = Some(exit_status),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Open an interactive PTY running the login shell, or `command` (e.g. `hc attach t3`).
    pub async fn open_pty(
        &self,
        cols: u16,
        rows: u16,
        command: Option<&str>,
    ) -> Result<Pty, SshError> {
        let ch = self.handle.channel_open_session().await?;
        ch.request_pty(true, "xterm-256color", cols as u32, rows as u32, 0, 0, &[
            (PtyMode::IUTF8, 1),
        ])
        .await?;
        match command {
            Some(c) => ch.exec(true, c).await?,
            None => ch.request_shell(true).await?,
        }
        Ok(Pty::spawn(ch))
    }

    /// Forward `127.0.0.1:<local_port>` on this device to `remote_host:remote_port` as seen from
    /// the SSH server (`ssh -L`). Port 0 picks a free port; the bound port is returned. Listens on
    /// loopback only, so nothing else on the network can use the tunnel.
    pub async fn forward_local(
        self: &std::sync::Arc<Self>,
        local_port: u16,
        remote_host: String,
        remote_port: u16,
    ) -> Result<Forward, SshError> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", local_port))
            .await
            .map_err(|e| SshError::Protocol(format!("can't listen on 127.0.0.1:{local_port}: {e}")))?;
        let port = listener.local_addr().map_err(|e| SshError::Protocol(e.to_string()))?.port();
        let session = self.clone();
        let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
        let active = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = active.clone();
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    a = listener.accept() => a,
                    _ = stop_rx.changed() => return,
                };
                let Ok((mut sock, peer)) = accepted else { continue };
                let (session, host, counter) = (session.clone(), remote_host.clone(), counter.clone());
                tokio::spawn(async move {
                    let Ok(ch) = session
                        .handle
                        .channel_open_direct_tcpip(host, remote_port as u32, peer.ip().to_string(), peer.port() as u32)
                        .await
                    else {
                        return;
                    };
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let mut stream = ch.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
                    counter.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                });
            }
        });
        Ok(Forward { port, stop: stop_tx, active })
    }

    /// Open a subsystem channel (e.g. `sftp`) as a byte stream.
    pub async fn open_subsystem(&self, name: &str) -> Result<russh::ChannelStream<client::Msg>, SshError> {
        let ch = self.handle.channel_open_session().await?;
        ch.request_subsystem(true, name).await?;
        Ok(ch.into_stream())
    }

    /// Open a raw exec channel for a line protocol (e.g. `hc connect`).
    pub async fn open_stream(&self, command: &str) -> Result<Pty, SshError> {
        let ch = self.handle.channel_open_session().await?;
        ch.exec(true, command).await?;
        Ok(Pty::spawn(ch))
    }

    pub async fn close(&self) {
        let _ = self.handle.disconnect(Disconnect::ByApplication, "", "en").await;
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }
}

/// A running local port forward; dropping it (or `stop`) closes the listener.
pub struct Forward {
    pub port: u16,
    stop: tokio::sync::watch::Sender<bool>,
    active: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

impl Forward {
    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }
    /// Connections currently carried.
    pub fn active(&self) -> u32 {
        self.active.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Default)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_status: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum PtyEvent {
    Data(Vec<u8>),
    Exit(u32),
    Closed,
}

enum Cmd {
    Data(Vec<u8>),
    Resize(u16, u16),
    Eof,
}

/// An open channel. Reads come from [`Pty::recv`]; writes and resizes are queued so callers never
/// block on the network.
pub struct Pty {
    tx: mpsc::UnboundedSender<Cmd>,
    rx: Mutex<mpsc::Receiver<PtyEvent>>,
}

/// Chunks buffered between the channel and its reader. Bounded so a remote that outpaces the
/// reader stalls its own SSH window instead of growing our memory.
const PTY_QUEUE: usize = 256;

impl Pty {
    fn spawn(mut ch: russh::Channel<client::Msg>) -> Pty {
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Cmd>();
        let (ev_tx, ev_rx) = mpsc::channel(PTY_QUEUE);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    cmd = cmd_rx.recv() => match cmd {
                        Some(Cmd::Data(d)) => { if ch.data(&d[..]).await.is_err() { break; } }
                        Some(Cmd::Resize(c, r)) => { let _ = ch.window_change(c as u32, r as u32, 0, 0).await; }
                        Some(Cmd::Eof) => { let _ = ch.eof().await; }
                        None => { let _ = ch.close().await; break; }
                    },
                    msg = ch.wait() => match msg {
                        Some(ChannelMsg::Data { data }) => { if ev_tx.send(PtyEvent::Data(data.to_vec())).await.is_err() { break; } }
                        Some(ChannelMsg::ExtendedData { data, .. }) => { if ev_tx.send(PtyEvent::Data(data.to_vec())).await.is_err() { break; } }
                        Some(ChannelMsg::ExitStatus { exit_status }) => { let _ = ev_tx.send(PtyEvent::Exit(exit_status)).await; }
                        Some(_) => {}
                        None => break,
                    },
                }
            }
            let _ = ev_tx.send(PtyEvent::Closed).await;
        });
        Pty { tx: cmd_tx, rx: Mutex::new(ev_rx) }
    }

    pub fn write(&self, bytes: Vec<u8>) -> Result<(), SshError> {
        self.tx.send(Cmd::Data(bytes)).map_err(|_| SshError::Closed)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), SshError> {
        self.tx.send(Cmd::Resize(cols, rows)).map_err(|_| SshError::Closed)
    }

    pub fn eof(&self) -> Result<(), SshError> {
        self.tx.send(Cmd::Eof).map_err(|_| SshError::Closed)
    }

    /// Next event; `Closed` once the channel is gone (repeats after that).
    pub async fn recv(&self) -> PtyEvent {
        self.rx.lock().await.recv().await.unwrap_or(PtyEvent::Closed)
    }

    /// An event that has already arrived, without waiting: None when there is none yet (or
    /// another task is reading).
    pub fn try_recv(&self) -> Option<PtyEvent> {
        match self.rx.try_lock().ok()?.try_recv() {
            Ok(ev) => Some(ev),
            Err(mpsc::error::TryRecvError::Disconnected) => Some(PtyEvent::Closed),
            Err(mpsc::error::TryRecvError::Empty) => None,
        }
    }
}
