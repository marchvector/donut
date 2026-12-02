//! UniFFI surface shared by the iOS and Android apps.
//!
//! Shape: the app implements [`DeviceSigner`] (platform keystore) and [`TerminalObserver`]
//! (redraw hooks); Rust owns the network and the emulator. Every async call runs on one
//! process-wide tokio runtime so the foreign executor never needs to be tokio-aware.

uniffi::setup_scaffolding!();

mod enrol;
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
    #[error("{message}")]
    Key { message: String },
    #[error("{message}")]
    Network { message: String },
    #[error("session closed")]
    Closed,
}

impl From<SshError> for DonutError {
    fn from(e: SshError) -> Self {
        match e {
            SshError::HostKeyUnpinned { fingerprint } => DonutError::HostKeyUnpinned { fingerprint },
            SshError::HostKeyMismatch { expected, got } => DonutError::HostKeyMismatch { expected, got },
            SshError::AuthRejected { user } => DonutError::AuthRejected { user },
            SshError::BadKey(m) | SshError::Signer(m) => DonutError::Key { message: m },
            SshError::Protocol(m) => DonutError::Network { message: m },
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

#[derive(uniffi::Record)]
pub struct TermSnapshot {
    pub cols: u16,
    pub rows: Vec<TermRow>,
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
    inner: Arc<donut_ssh::Session>,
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

    /// Open an interactive terminal: the login shell, or `command` (e.g. `hc attach t3`).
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
            Ok(TerminalSession::start(pty, cols, rows, observer))
        })
        .await
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub async fn close(&self) {
        let s = self.inner.clone();
        on_runtime(async move { s.close().await }).await
    }
}

#[derive(uniffi::Object)]
pub struct TerminalSession {
    pty: Arc<donut_ssh::Pty>,
    term: Arc<Mutex<Terminal>>,
}

impl TerminalSession {
    fn start(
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
                        let res = t.lock().unwrap().feed(&bytes);
                        if !res.reply.is_empty() {
                            let _ = p.write(res.reply);
                        }
                        if let Some(title) = res.title {
                            observer.on_title(title);
                        }
                        if res.bell {
                            observer.on_bell();
                        }
                        observer.on_update();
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
        Arc::new(TerminalSession { pty, term })
    }

    fn send(&self, bytes: Vec<u8>) -> Result<(), DonutError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.term.lock().unwrap().scroll_to_bottom();
        Ok(self.pty.write(bytes)?)
    }
}

#[uniffi::export]
impl TerminalSession {
    pub fn snapshot(&self) -> TermSnapshot {
        self.term.lock().unwrap().snapshot().into()
    }

    /// Visible screen as plain lines (copy-all, accessibility).
    pub fn text(&self) -> Vec<String> {
        self.term.lock().unwrap().text()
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

    /// Pasted or dictated text: bracketed when the remote asked for it, ESC stripped.
    pub fn paste(&self, text: String) -> Result<(), DonutError> {
        let bytes = self.term.lock().unwrap().encode_paste(&text);
        self.send(bytes)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), DonutError> {
        self.term.lock().unwrap().resize(cols, rows);
        Ok(self.pty.resize(cols, rows)?)
    }

    /// Scroll the viewport into history (positive = older).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().unwrap().scroll(lines);
    }

    pub fn close(&self) {
        let _ = self.pty.eof();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_named() {
        assert!(super::core_version().starts_with("donut-core "));
    }
}
