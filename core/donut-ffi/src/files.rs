//! RemoteFiles: the SFTP file browser surface for the apps.

use std::sync::Arc;

use donut_sftp::{Entry, Sftp, SftpError};

use crate::{on_runtime, DonutError};

/// The editor refuses files bigger than this (it holds them in memory).
pub const EDIT_LIMIT: u64 = 8 * 1024 * 1024;

impl From<SftpError> for DonutError {
    fn from(e: SftpError) -> Self {
        match e {
            SftpError::Ssh(s) => s.into(),
            other => DonutError::Network { message: other.to_string() },
        }
    }
}

#[derive(uniffi::Record, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<u32>,
    pub mode: Option<u32>,
}

impl From<Entry> for FileEntry {
    fn from(e: Entry) -> Self {
        FileEntry { name: e.name, path: e.path, is_dir: e.is_dir, is_symlink: e.is_symlink, size: e.size, modified: e.modified, mode: e.mode }
    }
}

#[derive(uniffi::Object)]
pub struct RemoteFiles {
    sftp: Arc<Sftp>,
}

impl RemoteFiles {
    pub(crate) fn new(sftp: Sftp) -> Arc<Self> {
        Arc::new(RemoteFiles { sftp: Arc::new(sftp) })
    }
}

#[uniffi::export]
impl RemoteFiles {
    pub async fn home(&self) -> Result<String, DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.home().await?) }).await
    }

    /// Folders first, then by name.
    pub async fn list(&self, dir: String) -> Result<Vec<FileEntry>, DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.list(&dir).await?.into_iter().map(Into::into).collect()) }).await
    }

    pub async fn stat(&self, path: String) -> Result<FileEntry, DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.stat(&path).await?.into()) }).await
    }

    /// Whole file, up to the editor limit.
    pub async fn read(&self, path: String) -> Result<Vec<u8>, DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.read(&path, EDIT_LIMIT).await?) }).await
    }

    /// Replace (or create) a file atomically, keeping its permissions.
    pub async fn write(&self, path: String, data: Vec<u8>) -> Result<(), DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.write_atomic(&path, &data).await?) }).await
    }

    /// The file `path` really is (symlinks followed). The editor keeps it from open to save.
    pub async fn real_path(&self, path: String) -> Result<String, DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.canonical(&path).await?) }).await
    }

    /// The editor's save: like `write`, but only into `opened` (`real_path` at open) and only
    /// while `path` still resolves to it; a symlink re-pointed since is refused.
    pub async fn write_opened(&self, path: String, opened: String, data: Vec<u8>) -> Result<(), DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.write_opened(&path, &opened, &data).await?) }).await
    }

    pub async fn mkdir(&self, path: String) -> Result<(), DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.mkdir(&path).await?) }).await
    }

    pub async fn rename(&self, from: String, to: String) -> Result<(), DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.rename(&from, &to).await?) }).await
    }

    /// Delete a file or an empty folder.
    pub async fn remove(&self, path: String) -> Result<(), DonutError> {
        let s = self.sftp.clone();
        on_runtime(async move { Ok(s.remove(&path).await?) }).await
    }
}

/// Join a folder path and a name.
#[uniffi::export]
pub fn path_join(dir: String, name: String) -> String {
    donut_sftp::join(&dir, &name)
}

#[uniffi::export]
pub fn path_parent(path: String) -> String {
    donut_sftp::parent(&path)
}
