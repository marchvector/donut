//! UniFFI surface shared by the iOS and Android apps.
//!
//! Shape: the app implements [`DeviceSigner`] (platform keystore) and [`TerminalObserver`]
//! (redraw hooks); Rust owns the network and the emulator. Every async call runs on one
//! process-wide tokio runtime so the foreign executor never needs to be tokio-aware.

uniffi::setup_scaffolding!();

mod account;
pub use account::{claude_account_card, claude_accounts_poll_ms, AccountCard, ClaudeAccount, ClaudeAccounts, ClaudeSession, ClaudeUsage, UsageLevel, UsagePace};
mod board;
mod enrol;
mod answers;
mod files;
mod fleet;
mod focus;
mod herdr;
pub use herdr::{herdr_age, HerdrAgent, HerdrAgentGroup, HerdrEntryKind, HerdrFeed, HerdrObserver, HerdrPane, HerdrPrefs, HerdrSettings, HerdrSpace, HerdrStatus, HerdrTab, HerdrView};
mod hub;
mod layouts;
mod modules;
mod work;
pub use work::{GhKind, GhSearchRequest, GhView, WorkProblem};
mod work_jira;
pub use work_jira::{JiraRequest, JiraView};
pub use modules::{probe_command, AuthState, HostFacts, HostModules, ModuleShell, ModuleSpec, ModuleState, ModuleStatus};
pub use files::{FileEntry, RemoteFiles};
mod setup;
pub use setup::{setup_check_inputs, setup_plan, setup_suggestions, SetupInputValue, SetupObserver, SetupPlan, SetupStepResult};
mod palette;
pub use palette::{palette_rank, PaletteEntry};
mod predict;
mod repos;
mod share;
pub use share::share_file_name;
mod start;
/// Public for tools/fuzz (an untrusted-input parser); the app uses it through `HcHub`.
#[doc(hidden)]
pub mod transcript;
mod wall;
mod voice;
pub use transcript::{Bubble, BubbleKind};
pub use answers::{BlockedPrompt, PromptChoice};
mod changes;
mod diff;
/// The exact diff exec the app sends; tools/testsshd whitelists it for its scenario repos.
pub use diff::diff_command;
mod edits;
/// The Files and Changes modules' git and folders (#75).
mod folders;
mod worktree;
pub use folders::{focus_folder, WorkFolder};
pub use worktree::{parse_status, worktree_command, ChangeKind, CommitOutcome, HostGit, WorktreeStatus};
mod syntax;
pub use hub::{AgentRow, HcHub, HubObserver};
pub use enrol::{parse_enrolment, Enrolment};

use std::sync::{Arc, LazyLock, Mutex};

use donut_ssh::{PtyEvent, SshError};
use donut_term::Terminal;
use tokio::runtime::Runtime;

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("donut-core")
        .enable_all()
        .build()
        .expect("tokio runtime")
});

async fn on_runtime<F, T>(fut: F) -> T
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    RUNTIME.spawn(fut).await.expect("core task panicked")
}

/// hc terminal addresses (`t12`, `machine/t12`) — refuses anything that isn't shell-safe.
#[uniffi::export]
pub fn is_valid_address(address: String) -> bool {
    donut_hc::is_address(&address)
}

/// PTY command that shows one hc terminal full screen (or the picker when `address` is None).
#[uniffi::export]
pub fn attach_command(address: Option<String>) -> String {
    donut_hc::attach_command(address.as_deref())
}

/// Version string, used by the app shells to prove the Rust core is linked.
#[uniffi::export]
pub fn core_version() -> String {
    format!("donut-core {}", env!("CARGO_PKG_VERSION"))
}

// ---------------------------------------------------------------- errors

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum DonutError {
    #[error("host key not pinned; server presented {fingerprint}")]
    HostKeyUnpinned { fingerprint: String },
    #[error("host key mismatch: expected {expected}, got {got}")]
    HostKeyMismatch { expected: String, got: String },
    #[error("authentication rejected for {user}")]
    AuthRejected { user: String },
    #[error("{detail}")]
    Key { detail: String },
    #[error("{detail}")]
    Network { detail: String },
    #[error("session closed")]
    Closed,
}

impl From<SshError> for DonutError {
    fn from(e: SshError) -> Self {
        match e {
            SshError::HostKeyUnpinned { fingerprint } => DonutError::HostKeyUnpinned { fingerprint },
            SshError::HostKeyMismatch { expected, got } => DonutError::HostKeyMismatch { expected, got },
            SshError::AuthRejected { user } => DonutError::AuthRejected { user },
            SshError::BadKey(m) | SshError::Signer(m) => DonutError::Key { detail: m },
            SshError::Protocol(m) => DonutError::Network { detail: m },
            e @ (SshError::Unresolvable { .. }
            | SshError::ConnectTimeout { .. }
            | SshError::Unreachable { .. }
            | SshError::NotSsh { .. }
            | SshError::HandshakeTimeout { .. }) => DonutError::Network { detail: e.to_string() },
            SshError::Closed => DonutError::Closed,
        }
    }
}

// ---------------------------------------------------------------- foreign traits

/// Implemented by the app over the Secure Enclave / Android Keystore.
#[uniffi::export(with_foreign)]
pub trait DeviceSigner: Send + Sync {
    fn public_key_openssh(&self) -> String;
    /// ECDSA P-256 / SHA-256 signature of `data`, DER encoded.
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, DonutError>;
}

struct SignerBridge(Arc<dyn DeviceSigner>);

impl donut_ssh::DeviceSigner for SignerBridge {
    fn public_key_openssh(&self) -> String {
        self.0.public_key_openssh()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        self.0.sign_der(data).map_err(|e| e.to_string())
    }
}

/// Redraw hooks. Called from a core thread: hop to the UI thread and pull `snapshot()`.
#[uniffi::export(with_foreign)]
pub trait TerminalObserver: Send + Sync {
    fn on_update(&self);
    fn on_title(&self, title: String);
    fn on_bell(&self);
    /// The remote side ended. `exit_status` is absent when the channel dropped without one.
    fn on_exit(&self, exit_status: Option<u32>);
    /// mosh only: seconds since the server was last heard (show a banner), or None once it's back.
    fn on_connection(&self, stale_seconds: Option<u32>);
}

// ---------------------------------------------------------------- records

#[derive(uniffi::Record, Clone)]
pub struct HostTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub host_key_pin: Option<String>,
}

#[derive(uniffi::Record)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl From<donut_term::Rgb> for Rgb {
    fn from(c: donut_term::Rgb) -> Self {
        Rgb { r: c.r, g: c.g, b: c.b }
    }
}

#[derive(uniffi::Record)]
pub struct TermRun {
    pub col: u16,
    pub text: String,
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
}

#[derive(uniffi::Record)]
pub struct TermRow {
    pub runs: Vec<TermRun>,
}

/// A locally predicted character (mosh): draw it underlined over the real cell.
#[derive(uniffi::Record)]
pub struct PredictedCell {
    pub row: u16,
    pub col: u16,
    pub text: String,
}

#[derive(uniffi::Record)]
pub struct TermSnapshot {
    pub cols: u16,
    pub rows: Vec<TermRow>,
    pub predictions: Vec<PredictedCell>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub scroll_offset: u32,
}

impl From<donut_term::Snapshot> for TermSnapshot {
    fn from(s: donut_term::Snapshot) -> Self {
        TermSnapshot {
            cols: s.cols,
            rows: s
                .rows
                .into_iter()
                .map(|runs| TermRow {
                    runs: runs
                        .into_iter()
                        .map(|r| TermRun {
                            col: r.col,
                            text: r.text,
                            fg: r.fg.into(),
                            bg: r.bg.into(),
                            bold: r.bold,
                            italic: r.italic,
                            underline: r.underline,
                            strike: r.strike,
                            dim: r.dim,
                        })
                        .collect(),
                })
                .collect(),
            predictions: Vec::new(),
            cursor_row: s.cursor_row,
            cursor_col: s.cursor_col,
            cursor_visible: s.cursor_visible,
            scroll_offset: s.scroll_offset,
        }
    }
}

#[derive(uniffi::Enum, Clone)]
pub enum TermKey {
    Char { c: String },
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F { n: u8 },
}

#[derive(uniffi::Record, Clone, Copy, Default)]
pub struct KeyMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

fn to_key(k: &TermKey) -> Option<donut_term::Key> {
    use donut_term::Key;
    Some(match k {
        TermKey::Char { c } => Key::Char(c.chars().next()?),
        TermKey::Enter => Key::Enter,
        TermKey::Tab => Key::Tab,
        TermKey::Backspace => Key::Backspace,
        TermKey::Escape => Key::Escape,
        TermKey::Up => Key::Up,
        TermKey::Down => Key::Down,
        TermKey::Left => Key::Left,
        TermKey::Right => Key::Right,
        TermKey::Home => Key::Home,
        TermKey::End => Key::End,
        TermKey::PageUp => Key::PageUp,
        TermKey::PageDown => Key::PageDown,
        TermKey::Insert => Key::Insert,
        TermKey::Delete => Key::Delete,
        TermKey::F { n } => Key::F(*n),
    })
}

// ---------------------------------------------------------------- objects

#[derive(uniffi::Object)]
pub struct SshSession {
    /// mosh's UDP goes to the address this reached ([`donut_ssh::Session::peer_addr`]).
    pub(crate) inner: Arc<donut_ssh::Session>,
}

#[uniffi::export]
impl SshSession {
    /// Connect and authenticate. Fails with `HostKeyUnpinned` when `target.host_key_pin` is
    /// absent so the UI can confirm the fingerprint (or scan the enrolment QR) first.
    #[uniffi::constructor]
    pub async fn connect(
        target: HostTarget,
        signer: Arc<dyn DeviceSigner>,
    ) -> Result<Arc<SshSession>, DonutError> {
        on_runtime(async move {
            let t = donut_ssh::Target {
                host: target.host,
                port: target.port,
                user: target.user,
                host_key_pin: target.host_key_pin,
            };
            let session = donut_ssh::Session::connect(&t, &SignerBridge(signer)).await?;
            Ok(Arc::new(SshSession { inner: Arc::new(session) }))
        })
        .await
    }

    /// Run a command and return stdout as text (lossy UTF-8).
    pub async fn exec(&self, command: String) -> Result<String, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move {
            let out = s.exec(&command).await?;
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        })
        .await
    }

    /// Open an interactive terminal over the SSH channel: the login shell, or `command`
    /// (e.g. `hc attach t3`).
    pub async fn open_terminal(
        &self,
        cols: u16,
        rows: u16,
        command: Option<String>,
        observer: Arc<dyn TerminalObserver>,
    ) -> Result<Arc<TerminalSession>, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move {
            let pty = Arc::new(s.open_pty(cols, rows, command.as_deref()).await?);
            Ok(TerminalSession::start_ssh(pty, cols, rows, observer))
        })
        .await
    }

    /// Start `mosh-server` over this SSH connection and switch to UDP. The SSH session is no
    /// longer needed afterwards (close it to save battery); the mosh session roams on its own.
    pub async fn open_mosh(
        &self,
        cols: u16,
        rows: u16,
        command: Option<String>,
        observer: Arc<dyn TerminalObserver>,
    ) -> Result<Arc<TerminalSession>, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move {
            let out = s.exec(&donut_mosh::server_command(command.as_deref())).await?;
            let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
            let info = donut_mosh::parse_connect(&text).ok_or_else(|| DonutError::Network { detail: if text.contains("not found") {
                    "mosh-server is not installed on the host (brew install mosh / apt install mosh)".into()
                } else {
                    format!("mosh-server did not start: {}", text.trim())
                },
            })?;
            // The address SSH reached, not a fresh lookup: `-s` binds mosh-server to the address
            // the SSH connection came in on, and a name with both A and AAAA records could
            // resolve to the other family (or fail to resolve at all on a flaky DNS).
            let addr = std::net::SocketAddr::new(s.peer_addr().ip(), info.port);
            let client = donut_mosh::MoshClient::connect(addr, &info.key, cols, rows)
                .await
                .map_err(|e| DonutError::Network { detail: e.to_string() })?;
            Ok(TerminalSession::start_mosh(Arc::new(client), cols, rows, observer))
        })
        .await
    }

    /// Start the herdr dashboard feed (agents, Needs you) over this connection. Needs `hc` on
    /// the host; uses a full-shell key, not herdr-mobile's hc-gate.
    pub async fn open_hub(&self, observer: Arc<dyn HubObserver>) -> Result<Arc<HcHub>, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move { HcHub::start(s, observer).await }).await
    }

    /// Forward 127.0.0.1:`local_port` on this device (0 = any free port) to
    /// `remote_host:remote_port` as the server sees it, like `ssh -L`. Loopback only.
    pub async fn forward_local(&self, local_port: u16, remote_host: String, remote_port: u16) -> Result<Arc<PortForward>, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move {
            let f = s.forward_local(local_port, remote_host.clone(), remote_port).await?;
            Ok(Arc::new(PortForward { inner: f, remote_host, remote_port }))
        })
        .await
    }

    /// Probe what the host has (#71): hc and its API, the herdr-app doc, git, gh and its login,
    /// twg, cswap, claude, the notifier, the OS and its package manager. One bounded exec of a
    /// fixed script (20 s, 64 KiB); facts it didn't reach stay unknown. Feed the result to
    /// `HostModules::set_facts` and keep `facts_json()` in the per-host store.
    pub async fn probe_host(&self) -> Result<HostFacts, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move { modules::probe(&s).await.map(Into::into) }).await
    }

    /// SFTP file browser over this connection.
    pub async fn open_files(&self) -> Result<Arc<RemoteFiles>, DonutError> {
        let s = self.inner.clone();
        on_runtime(async move { Ok(RemoteFiles::new(donut_sftp::Sftp::over_ssh(&s).await?)) }).await
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    /// Named `disconnect`, not `close`: that collides with Kotlin's AutoCloseable.close().
    pub async fn disconnect(&self) {
        let s = self.inner.clone();
        on_runtime(async move { s.close().await }).await
    }
}

#[derive(uniffi::Object)]
pub struct PortForward {
    inner: donut_ssh::Forward,
    remote_host: String,
    remote_port: u16,
}

#[uniffi::export]
impl PortForward {
    pub fn local_port(&self) -> u16 {
        self.inner.port
    }
    pub fn remote(&self) -> String {
        format!("{}:{}", self.remote_host, self.remote_port)
    }
    pub fn active_connections(&self) -> u32 {
        self.inner.active()
    }
    pub fn stop(&self) {
        self.inner.stop()
    }
}

enum Transport {
    Ssh(Arc<donut_ssh::Pty>),
    Mosh(Arc<donut_mosh::MoshClient>),
}

#[derive(uniffi::Object)]
pub struct TerminalSession {
    transport: Transport,
    term: Arc<Mutex<Terminal>>,
    predictor: Arc<Mutex<predict::Predictor>>,
}

impl TerminalSession {
    fn start_ssh(
        pty: Arc<donut_ssh::Pty>,
        cols: u16,
        rows: u16,
        observer: Arc<dyn TerminalObserver>,
    ) -> Arc<Self> {
        let term = Arc::new(Mutex::new(Terminal::new(cols, rows, 10_000)));
        let (p, t) = (pty.clone(), term.clone());
        RUNTIME.spawn(async move {
            loop {
                match p.recv().await {
                    PtyEvent::Data(bytes) => {
                        let mut res = t.lock().unwrap().feed(&bytes);
                        let reply = std::mem::take(&mut res.reply);
                        if !reply.is_empty() {
                            let _ = p.write(reply);
                        }
                        notify(&observer, res);
                    }
                    PtyEvent::Exit(code) => {
                        observer.on_exit(Some(code));
                        // Drain until the channel closes so trailing output still renders.
                        while let PtyEvent::Data(bytes) = p.recv().await {
                            t.lock().unwrap().feed(&bytes);
                            observer.on_update();
                        }
                        return;
                    }
                    PtyEvent::Closed => {
                        observer.on_exit(None);
                        return;
                    }
                }
            }
        });
        Arc::new(TerminalSession { transport: Transport::Ssh(pty), term, predictor: Default::default() })
    }

    fn start_mosh(
        client: Arc<donut_mosh::MoshClient>,
        cols: u16,
        rows: u16,
        observer: Arc<dyn TerminalObserver>,
    ) -> Arc<Self> {
        let term = Arc::new(Mutex::new(Terminal::new(cols, rows, 10_000)));
        let predictor: Arc<Mutex<predict::Predictor>> = Default::default();
        let (c, t, pr) = (client.clone(), term.clone(), predictor.clone());
        RUNTIME.spawn(async move {
            use donut_mosh::{HostEvent, MoshEvent};
            loop {
                match c.recv().await {
                    // The server's own emulator answers terminal queries; replies are dropped here.
                    MoshEvent::Host(HostEvent::Bytes(b)) => {
                        let res = {
                            let mut term = t.lock().unwrap();
                            let res = term.feed(&b);
                            pr.lock().unwrap().validate(&term);
                            res
                        };
                        notify(&observer, res);
                    }
                    MoshEvent::Host(HostEvent::Resize { cols, rows }) => {
                        t.lock().unwrap().resize(cols, rows);
                        observer.on_update();
                    }
                    MoshEvent::Host(HostEvent::EchoAck(n)) => {
                        let term = t.lock().unwrap();
                        let mut p = pr.lock().unwrap();
                        p.echo_ack(n);
                        p.validate(&term);
                        observer.on_update();
                    }
                    MoshEvent::Stale(d) => observer.on_connection(d.map(|d| d.as_secs() as u32)),
                    MoshEvent::Closed => {
                        observer.on_exit(None);
                        return;
                    }
                }
            }
        });
        Arc::new(TerminalSession { transport: Transport::Mosh(client), term, predictor })
    }

    fn send(&self, bytes: Vec<u8>) -> Result<(), DonutError> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut term = self.term.lock().unwrap();
        term.scroll_to_bottom();
        match &self.transport {
            Transport::Ssh(p) => Ok(p.write(bytes)?),
            Transport::Mosh(c) => {
                let state = c.send_keys(bytes.clone()).map_err(|_| DonutError::Closed)?;
                self.predictor.lock().unwrap().typed(&bytes, state, &term);
                Ok(())
            }
        }
    }
}

fn notify(observer: &Arc<dyn TerminalObserver>, res: donut_term::FeedResult) {
    if let Some(title) = res.title {
        observer.on_title(title);
    }
    if res.bell {
        observer.on_bell();
    }
    observer.on_update();
}

#[uniffi::export]
impl TerminalSession {
    pub fn snapshot(&self) -> TermSnapshot {
        let term = self.term.lock().unwrap();
        let mut snap: TermSnapshot = term.snapshot().into();
        if snap.scroll_offset == 0 {
            if let Some((cells, (row, col))) = self.predictor.lock().unwrap().overlay() {
                snap.predictions = cells
                    .iter()
                    .map(|p| PredictedCell { row: p.row, col: p.col, text: p.ch.to_string() })
                    .collect();
                snap.cursor_row = row;
                snap.cursor_col = col;
            }
        }
        snap
    }

    /// Visible screen as plain lines (copy-all, accessibility).
    pub fn text(&self) -> Vec<String> {
        self.term.lock().unwrap().text()
    }

    /// Whether the remote enabled bracketed paste (multi-line pastes arrive as one block).
    pub fn bracketed_paste(&self) -> bool {
        self.term.lock().unwrap().input_mode().bracketed_paste
    }

    /// True when this session runs over mosh (UDP, roams, survives sleep).
    pub fn is_mosh(&self) -> bool {
        matches!(self.transport, Transport::Mosh(_))
    }

    /// A key from the key bar or a hardware keyboard.
    pub fn send_key(&self, key: TermKey, mods: KeyMods) -> Result<(), DonutError> {
        let Some(k) = to_key(&key) else { return Ok(()) };
        let app_cursor = self.term.lock().unwrap().input_mode().app_cursor;
        let m = donut_term::Modifiers { ctrl: mods.ctrl, alt: mods.alt, shift: mods.shift };
        self.send(donut_term::encode_key(k, m, app_cursor))
    }

    /// Typed text from the soft keyboard, sent as-is.
    pub fn send_text(&self, text: String) -> Result<(), DonutError> {
        self.send(text.into_bytes())
    }

    /// Insert text without running it: like `paste`, but without bracketed paste the newlines
    /// become spaces so nothing is submitted.
    pub fn insert(&self, text: String) -> Result<(), DonutError> {
        let bytes = self.term.lock().unwrap().encode_insert(&text);
        self.send(bytes)
    }

    /// Pasted or dictated text: bracketed when the remote asked for it, ESC stripped.
    pub fn paste(&self, text: String) -> Result<(), DonutError> {
        let bytes = self.term.lock().unwrap().encode_paste(&text);
        self.send(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), DonutError> {
        match &self.transport {
            Transport::Ssh(p) => {
                self.term.lock().unwrap().resize(cols, rows);
                Ok(p.resize(cols, rows)?)
            }
            // The grid follows the server's Resize so diffs always land on a matching screen.
            Transport::Mosh(c) => c.resize(cols, rows).map_err(|_| DonutError::Closed),
        }
    }

    /// Network changed (Wi-Fi <-> cellular, wake from sleep): rebind now instead of waiting for
    /// the silence timeout. No-op over SSH.
    pub fn roam(&self) {
        if let Transport::Mosh(c) = &self.transport {
            let _ = c.roam();
        }
    }

    /// Scroll the viewport into history (positive = older).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().unwrap().scroll(lines);
    }

    /// End the session (not `close`: that collides with Kotlin's AutoCloseable.close()).
    pub fn end(&self) {
        match &self.transport {
            Transport::Ssh(p) => {
                let _ = p.eof();
            }
            Transport::Mosh(c) => c.close(),
        }
    }
}

#[cfg(test)]
mod chaos_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_named() {
        assert!(super::core_version().starts_with("donut-core "));
    }
}
