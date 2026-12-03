//! The Changes tab over FFI: `HcHub.changes(address)` lists the files an agent edited (from its
//! transcript, edits.rs) and `HcHub.file_diff(path)` shows one file's uncommitted `git diff` on
//! the host (diff.rs). Read-only: nothing here commits, stages or reverts.

use std::time::Duration;

use donut_ssh::{PtyEvent, Session};

use crate::diff::FileDiff;
use crate::edits::EditedFile;
use crate::hub::HcHub;
use crate::{on_runtime, DonutError};

/// Transcript tail read for edits (edits older than this are not listed; `truncated` says so).
const TRANSCRIPT_TAIL: u64 = 4 * 1024 * 1024;
/// Most bytes of `git diff` output read; the channel is dropped past this.
const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;
const DIFF_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(uniffi::Record, Clone, Debug)]
pub struct AgentChanges {
    /// The agent's working directory, when hc knows it.
    pub cwd: Option<String>,
    /// Most recently edited first.
    pub files: Vec<EditedFile>,
    /// Only the transcript's tail was read: older edits may be missing.
    pub truncated: bool,
}

/// Run `command` and collect at most `max` bytes of its output (stdout and stderr together),
/// giving up after `timeout`. Returns (output, cut short).
pub(crate) async fn exec_bounded(session: &Session, command: &str, max: usize, timeout: Duration) -> Result<(Vec<u8>, bool), DonutError> {
    let stream = session.open_stream(command).await?;
    let deadline = tokio::time::Instant::now() + timeout;
    let mut out = Vec::new();
    loop {
        let ev = tokio::time::timeout_at(deadline, stream.recv())
            .await
            .map_err(|_| DonutError::Network { message: "the host took too long to answer".into() })?;
        match ev {
            PtyEvent::Data(d) => {
                out.extend_from_slice(&d);
                if out.len() > max {
                    out.truncate(max);
                    return Ok((out, true)); // dropping the stream closes the channel
                }
            }
            PtyEvent::Exit(_) => {}
            PtyEvent::Closed => return Ok((out, false)),
        }
    }
}

#[uniffi::export]
impl HcHub {
    /// Files the agent edited (Edit, MultiEdit, Write, NotebookEdit calls in its Claude
    /// transcript), most recent first. Errors when hc doesn't know the agent's Claude session.
    pub async fn changes(&self, address: String) -> Result<AgentChanges, DonutError> {
        if !donut_hc::is_address(&address) {
            return Err(DonutError::Network { message: "bad terminal address".into() });
        }
        let t = self.table.lock().unwrap().terminals.get(&address).cloned();
        let t = t.ok_or_else(|| DonutError::Network { message: "no such terminal".into() })?;
        let cwd = t.labels.get("claude.cwd").cloned().or(t.cwd.clone());
        let path = match (t.labels.get("claude.session"), cwd.as_deref()) {
            (Some(s), Some(c)) => crate::transcript::transcript_path(c, s),
            _ => None,
        }
        .ok_or_else(|| DonutError::Network { message: "hc doesn't know this terminal's Claude session".into() })?;
        let session = self.session.clone();
        on_runtime(async move {
            let sftp = donut_sftp::Sftp::over_ssh(&session).await?;
            let (bytes, truncated) = sftp.read_tail(&path, TRANSCRIPT_TAIL).await?;
            let files = crate::edits::edited_files(&bytes, truncated, cwd.as_deref());
            Ok(AgentChanges { cwd: cwd.and_then(|c| crate::edits::normal_path(&c, None)), files, truncated })
        })
        .await
    }

    /// The uncommitted `git diff` of one file (absolute path on the host) against HEAD, or the
    /// whole file when git doesn't track it yet. Read-only.
    pub async fn file_diff(&self, path: String) -> Result<FileDiff, DonutError> {
        let path = crate::edits::normal_path(&path, None).ok_or_else(|| DonutError::Network { message: "bad file path".into() })?;
        let command = crate::diff::diff_command(&path)
            .ok_or_else(|| DonutError::Network { message: "donut can't diff a path with quotes or backslashes".into() })?;
        let session = self.session.clone();
        on_runtime(async move {
            let (bytes, cut) = exec_bounded(&session, &command, MAX_DIFF_BYTES, DIFF_TIMEOUT).await?;
            Ok(crate::diff::parse(&path, &String::from_utf8_lossy(&bytes), cut))
        })
        .await
    }
}
