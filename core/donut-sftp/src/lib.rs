//! SFTP for donut's file browser (ShellFish-style): list, read, atomic write, mkdir, rename,
//! delete. Runs over an SSH `sftp` subsystem channel, or any byte stream (tests use the real
//! OpenSSH `sftp-server` over stdio).

use russh_sftp::client::SftpSession;
use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Debug, thiserror::Error)]
pub enum SftpError {
    #[error("{0}")]
    Remote(String),
    #[error("{path} is {size} bytes; the editor opens files up to {limit} bytes")]
    TooLarge { path: String, size: u64, limit: u64 },
    /// The file moved under the editor (a symlink re-pointed since it was opened).
    #[error("{0}")]
    Retargeted(String),
    #[error(transparent)]
    Ssh(#[from] donut_ssh::SshError),
}

impl From<russh_sftp::client::error::Error> for SftpError {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        // A status error carries the host's own message text, which is shown: cleaned and bounded.
        SftpError::Remote(shown(&e.to_string(), MAX_SHOWN_MESSAGE))
    }
}

/// The most characters of a host's error message an error shows.
pub const MAX_SHOWN_MESSAGE: usize = 512;
/// The most characters of a host path an error shows (its start and its end: the file name).
pub const MAX_SHOWN_PATH: usize = 160;

/// A character that may be shown: no C0/C1 controls, bidi controls or zero-width tricks.
fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Host text as an error may show it: controls, bidi and zero-width characters dropped, and at
/// most `max` characters, the middle elided ("…") so a path keeps its start and its file name.
pub fn shown(s: &str, max: usize) -> String {
    let clean: Vec<char> = s.chars().filter(|&c| printable(c)).collect();
    if clean.len() <= max {
        return clean.into_iter().collect();
    }
    let head = max / 3;
    let tail = max - head - 1;
    clean[..head].iter().chain(std::iter::once(&'…')).chain(&clean[clean.len() - tail..]).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    /// Seconds since the epoch.
    pub modified: Option<u32>,
    /// Unix mode bits (permissions only).
    pub mode: Option<u32>,
}

pub struct Sftp {
    s: SftpSession,
}

/// 128 random bits for temp names (per-process random SipHash keys plus a counter).
fn random_suffix() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let word = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n ^ salt);
        h.finish()
    };
    format!("{:016x}{:016x}", word(0), word(u64::MAX))
}

/// Read from `r` into `buf`, at most `cap` bytes.
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(r: R, buf: &mut Vec<u8>, cap: u64) -> Result<(), SftpError> {
    use tokio::io::AsyncReadExt;
    r.take(cap).read_to_end(buf).await.map_err(|e| SftpError::Remote(e.to_string()))?;
    Ok(())
}

/// Join a directory and a name without doubling slashes.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// Parent directory of an absolute path ("/" stays "/").
pub fn parent(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].into(),
    }
}

impl Sftp {
    pub async fn over_ssh(session: &donut_ssh::Session) -> Result<Sftp, SftpError> {
        let stream = session.open_subsystem("sftp").await?;
        Self::over_stream(stream).await
    }

    pub async fn over_stream<S>(stream: S) -> Result<Sftp, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Ok(Sftp { s: SftpSession::new(stream).await? })
    }

    /// The login directory, absolute.
    pub async fn home(&self) -> Result<String, SftpError> {
        Ok(self.s.canonicalize(".").await?)
    }

    /// Directory listing: folders first, then by name (case-insensitive); `.`/`..` dropped.
    pub async fn list(&self, dir: &str) -> Result<Vec<Entry>, SftpError> {
        let mut out: Vec<Entry> = self
            .s
            .read_dir(dir)
            .await?
            .filter(|e| e.file_name() != "." && e.file_name() != "..")
            .map(|e| {
                let m = e.metadata();
                let name = e.file_name();
                Entry {
                    path: join(dir, &name),
                    name,
                    is_dir: m.is_dir(),
                    is_symlink: m.is_symlink(),
                    size: m.size.unwrap_or(0),
                    modified: m.mtime,
                    mode: m.permissions.map(|p| p & 0o7777),
                }
            })
            .collect();
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(out)
    }

    pub async fn stat(&self, path: &str) -> Result<Entry, SftpError> {
        let m = self.s.metadata(path).await?;
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string();
        Ok(Entry {
            name,
            path: path.into(),
            is_dir: m.is_dir(),
            is_symlink: m.is_symlink(),
            size: m.size.unwrap_or(0),
            modified: m.mtime,
            mode: m.permissions.map(|p| p & 0o7777),
        })
    }

    /// Read a whole regular file, refusing anything over `limit` bytes. The cap is enforced while
    /// reading too, so a lying stat (a FIFO, /dev/zero, a growing log) can't exhaust memory.
    pub async fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>, SftpError> {
        let m = self.s.metadata(path).await?;
        if !m.is_regular() {
            return Err(SftpError::Remote(format!("{path} is not a regular file")));
        }
        let size = m.size.unwrap_or(0);
        if size > limit {
            return Err(SftpError::TooLarge { path: path.into(), size, limit });
        }
        let f = self.s.open(path).await?;
        let mut buf = Vec::with_capacity(size as usize);
        read_capped(f, &mut buf, limit + 1).await?;
        if buf.len() as u64 > limit {
            return Err(SftpError::TooLarge { path: path.into(), size: buf.len() as u64, limit });
        }
        Ok(buf)
    }

    /// The last `max` bytes of a regular file (whole file when smaller), for big append-only logs
    /// such as Claude transcripts. The first partial line is the caller's to drop.
    pub async fn read_tail(&self, path: &str, max: u64) -> Result<(Vec<u8>, bool), SftpError> {
        use tokio::io::AsyncSeekExt;
        let m = self.s.metadata(path).await?;
        if !m.is_regular() {
            return Err(SftpError::Remote(format!("{path} is not a regular file")));
        }
        let size = m.size.unwrap_or(0);
        let mut f = self.s.open(path).await?;
        let start = size.saturating_sub(max);
        if start > 0 {
            f.seek(std::io::SeekFrom::Start(start)).await.map_err(|e| SftpError::Remote(e.to_string()))?;
        }
        let mut buf = Vec::with_capacity((size - start) as usize);
        read_capped(f, &mut buf, max).await?;
        Ok((buf, start > 0))
    }

    /// Write atomically: an exclusive, randomly named temp file beside the target (never
    /// following a planted name or symlink), created with the target's permissions (0600 for a
    /// new file), then renamed over it. Saving through a symlink writes the file it points to and
    /// keeps the link.
    pub async fn write_atomic(&self, path: &str, data: &[u8]) -> Result<(), SftpError> {
        use russh_sftp::protocol::{FileAttributes, OpenFlags};
        use tokio::io::AsyncWriteExt;
        let target = match self.s.symlink_metadata(path).await {
            Ok(m) if m.is_symlink() => self.s.canonicalize(path).await?,
            _ => path.to_owned(),
        };
        let mode = match self.s.metadata(&target).await {
            Ok(m) => m.permissions.map(|p| p & 0o7777).unwrap_or(0o600),
            Err(_) => 0o600,
        };
        let dir = parent(&target);
        let name = target.rsplit('/').next().unwrap_or("file");
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(mode);
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE | OpenFlags::TRUNCATE;
        let (tmp, mut f) = {
            let mut tries = 0;
            loop {
                let tmp = join(&dir, &format!(".{name}.donut-{}.tmp", random_suffix()));
                match self.s.open_with_flags_and_attributes(&tmp, flags, attrs.clone()).await {
                    Ok(f) => break (tmp, f),
                    Err(_) if tries < 3 => tries += 1,
                    Err(e) => return Err(e.into()),
                }
            }
        };
        let written = async {
            f.write_all(data).await.map_err(|e| SftpError::Remote(e.to_string()))?;
            f.shutdown().await.map_err(|e| SftpError::Remote(e.to_string()))?;
            // Some servers apply the umask at create: set the mode explicitly, and fail if we can't.
            self.s.set_metadata(&tmp, attrs.clone()).await?;
            Ok::<(), SftpError>(())
        }
        .await;
        if let Err(e) = written {
            let _ = self.s.remove_file(&tmp).await;
            return Err(e);
        }
        let renamed = match self.s.posix_rename(&tmp, &target).await {
            Ok(true) => Ok(()),
            // Plain SFTP v3 rename refuses to replace: remove first (small, unavoidable window).
            _ => {
                let _ = self.s.remove_file(&target).await;
                self.s.rename(&tmp, &target).await
            }
        };
        if renamed.is_err() {
            let _ = self.s.remove_file(&tmp).await;
        }
        Ok(renamed?)
    }

    /// The absolute path `path` resolves to, symlinks followed (what an editor really opened).
    pub async fn canonical(&self, path: &str) -> Result<String, SftpError> {
        Ok(self.s.canonicalize(path).await?)
    }

    /// Save an editor's file: `write_atomic` to `opened` (the [`canonical`](Self::canonical) path
    /// read when the file was opened), and only while `path` still resolves there. A symlink
    /// re-pointed since opening is refused, never followed to its new target, so an edit can't
    /// land in a file the user never opened.
    pub async fn write_opened(&self, path: &str, opened: &str, data: &[u8]) -> Result<(), SftpError> {
        let now = match self.s.canonicalize(path).await {
            Ok(p) => p,
            // Gone since it was opened: recreate it only where it was, never through a link.
            Err(_) if path == opened => path.to_owned(),
            Err(e) => return Err(e.into()),
        };
        if now != opened {
            // Every part is host text (`now` is the host's realpath reply, `opened` an earlier
            // one): shown in a dialog, so cleaned and bounded. The comparison above used them raw.
            let name = shown(path.trim_end_matches('/').rsplit('/').next().unwrap_or(path), MAX_SHOWN_PATH);
            let (now, opened) = (shown(&now, MAX_SHOWN_PATH), shown(opened, MAX_SHOWN_PATH));
            return Err(SftpError::Retargeted(format!("{name} now points to {now}, not the file you opened ({opened}); not saving")));
        }
        self.write_atomic(opened, data).await
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), SftpError> {
        Ok(self.s.create_dir(path).await?)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SftpError> {
        Ok(self.s.rename(from, to).await?)
    }

    /// Delete a file or an empty folder.
    pub async fn remove(&self, path: &str) -> Result<(), SftpError> {
        if self.s.metadata(path).await?.is_dir() {
            Ok(self.s.remove_dir(path).await?)
        } else {
            Ok(self.s.remove_file(path).await?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("/a", "b"), "/a/b");
        assert_eq!(join("/", "b"), "/b");
        assert_eq!(parent("/a/b/c"), "/a/b");
        assert_eq!(parent("/a"), "/");
        assert_eq!(parent("/a/b/"), "/a");
    }

    #[test]
    fn shown_text_is_clean_and_bounded() {
        assert_eq!(shown("/home/t/secret\u{202E}txt.exe\u{200B}\x1b[31m\u{7}", 100), "/home/t/secrettxt.exe[31m");
        assert_eq!(shown("a\u{2066}b\u{FEFF}c\u{061C}\u{200F}\u{85}", 100), "abc");
        let long = format!("/start/{}/the-name.txt", "d".repeat(100_000));
        let s = shown(&long, MAX_SHOWN_PATH);
        assert_eq!(s.chars().count(), MAX_SHOWN_PATH);
        assert!(s.starts_with("/start/d") && s.ends_with("d/the-name.txt") && s.contains('…'), "{s}");
        assert_eq!(shown("/exactly", 8), "/exactly");
        assert_eq!(shown("/exactly!", 8).chars().count(), 8);
    }
}
