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
    #[error(transparent)]
    Ssh(#[from] donut_ssh::SshError),
}

impl From<russh_sftp::client::error::Error> for SftpError {
    fn from(e: russh_sftp::client::error::Error) -> Self {
        SftpError::Remote(e.to_string())
    }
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

    /// Read a whole file, refusing anything over `limit` bytes before transferring it.
    pub async fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>, SftpError> {
        let size = self.s.metadata(path).await?.size.unwrap_or(0);
        if size > limit {
            return Err(SftpError::TooLarge { path: path.into(), size, limit });
        }
        Ok(self.s.read(path).await?)
    }

    /// The last `max` bytes of a file (whole file when smaller), for big append-only logs such as
    /// Claude transcripts. The first partial line is the caller's to drop.
    pub async fn read_tail(&self, path: &str, max: u64) -> Result<(Vec<u8>, bool), SftpError> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let size = self.s.metadata(path).await?.size.unwrap_or(0);
        let mut f = self.s.open(path).await?;
        let start = size.saturating_sub(max);
        if start > 0 {
            f.seek(std::io::SeekFrom::Start(start)).await.map_err(|e| SftpError::Remote(e.to_string()))?;
        }
        let mut buf = Vec::with_capacity((size - start) as usize);
        f.read_to_end(&mut buf).await.map_err(|e| SftpError::Remote(e.to_string()))?;
        Ok((buf, start > 0))
    }

    /// Write via a temp file in the same directory, then rename over the target, so a dropped
    /// connection never leaves a half-written file. Keeps the original's permissions.
    pub async fn write_atomic(&self, path: &str, data: &[u8]) -> Result<(), SftpError> {
        let dir = parent(path);
        let name = path.rsplit('/').next().unwrap_or("file");
        let tmp = join(&dir, &format!(".{name}.donut-{}.tmp", std::process::id() ^ (data.len() as u32)));
        let mode = self.s.metadata(path).await.ok().and_then(|m| m.permissions);
        self.s.write(&tmp, data).await?;
        if let Some(mode) = mode {
            let mut attrs = russh_sftp::protocol::FileAttributes::empty();
            attrs.permissions = Some(mode & 0o7777);
            let _ = self.s.set_metadata(&tmp, attrs).await;
        }
        let renamed = match self.s.posix_rename(&tmp, path).await {
            Ok(true) => Ok(()),
            // Plain SFTP v3 rename refuses to replace: remove first (small, unavoidable window).
            _ => {
                let _ = self.s.remove_file(path).await;
                self.s.rename(&tmp, path).await
            }
        };
        if renamed.is_err() {
            let _ = self.s.remove_file(&tmp).await;
        }
        Ok(renamed?)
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
}
