//! The Files and Changes modules' git (#75): the working tree of the folder a person is looking
//! at. `git status` with line counts, one file's diff, and a commit of everything.
//!
//! **One fixed command.** Every request runs [`worktree_command`], a constant
//! `sh -c '<script>'`. What varies goes to the script on **stdin**, never into the command: the
//! operation, the folder, a file path, a commit message. So nothing a host or a person typed is
//! ever parsed by a shell. stdin is line-based, so a folder or a path with a newline in it is
//! refused before it is sent. A commit message may have newlines: it is the rest of stdin, and the
//! script saves it to a temporary file for `git commit -F`.
//!
//! **Read-only reads.** Status and diff run git with optional locks off, `core.fsmonitor` off (it
//! would run a program named in the repo's config), no external diff or textconv helpers, no
//! colour and no pager. A commit runs `git add -A` then `git commit -F <file>`: the person's own
//! hooks run, as they would in their terminal, with stdin from /dev/null.
//!
//! **Untrusted output.** Everything the host prints is capped (bytes, files, path length) and
//! parsed strictly: records are NUL-separated, statuses come from git's porcelain alphabet,
//! counts must be numbers, paths are kept as sent (they go back to the host) and get a separate
//! `display` with control, bidi and zero-width characters made visible.

use std::sync::Arc;
use std::time::Duration;

use donut_ssh::{PtyEvent, Session};

use crate::diff::FileDiff;
use crate::{on_runtime, DonutError};

/// What the script prints first: anything before it (a login banner) is skipped.
const HEADER: &[u8] = b"donut-git 1\0";
/// Most files listed (herdr-app's Files mod stops at the same number).
pub const MAX_FILES: usize = 5000;
/// Longest folder or path, in bytes, donut sends or keeps.
pub const MAX_PATH: usize = 4096;
/// Longest commit message, in characters.
pub const MAX_MESSAGE: usize = 8000;
/// Most characters of git's own output shown after a commit.
const MAX_NOTE: usize = 2000;
const STATUS_BYTES: usize = 4 * 1024 * 1024;
const DIFF_BYTES: usize = 2 * 1024 * 1024;
const COMMIT_BYTES: usize = 256 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(20);
/// Hooks and signing can take a while.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(90);

/// The script. No single quote may appear in it (it is wrapped in one); a test checks.
/// stdin: `op\nfolder\n` then, for `diff`, `path\n`; for `commit`, the message.
const SCRIPT: &str = r#"export GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 LC_ALL=C
R="git --no-pager --literal-pathspecs -c core.fsmonitor=false -c core.quotepath=false -c color.ui=never -c diff.noprefix=false -c diff.mnemonicPrefix=false -c diff.relative=false -c diff.autoRefreshIndex=false -c status.relativePaths=false -c status.showUntrackedFiles=all"
D="--no-color --no-ext-diff --no-textconv --no-renames"
IFS= read -r op || exit 0
IFS= read -r d || exit 0
printf "donut-git 1\0"
command -v git >/dev/null 2>&1 || { printf "!nogit\0"; exit 0; }
cd -- "$d" 2>/dev/null || { printf "!gone\0"; exit 0; }
top=$($R rev-parse --show-toplevel 2>/dev/null) || { printf "!norepo\0"; exit 0; }
[ -n "$top" ] && cd -- "$top" 2>/dev/null || { printf "!norepo\0"; exit 0; }
if $R rev-parse -q --verify HEAD >/dev/null 2>&1; then head=1; else head=0; fi
case $op in
status)
  b=$($R symbolic-ref -q --short HEAD 2>/dev/null || $R rev-parse -q --short HEAD 2>/dev/null)
  printf "root\0%s\0branch\0%s\0head\0%s\0status\0" "$top" "$b" "$head"
  $R status --porcelain=v1 -z --no-renames --untracked-files=all </dev/null 2>/dev/null
  printf "@end\0numstat\0"
  if [ $head = 1 ]; then $R diff $D --numstat -z HEAD </dev/null 2>/dev/null
  else $R diff $D --numstat -z --cached </dev/null 2>/dev/null; $R diff $D --numstat -z </dev/null 2>/dev/null; fi
  printf "@end\0done\0" ;;
diff)
  IFS= read -r p || exit 0
  printf "diff\0"
  if $R ls-files --error-unmatch -- "$p" >/dev/null 2>&1; then
    if [ $head = 1 ]; then $R diff $D HEAD -- "$p" </dev/null 2>&1; else $R diff $D --cached -- "$p" </dev/null 2>&1; fi
  elif [ -e "$p" ] || [ -L "$p" ]; then $R diff $D --no-index -- /dev/null "$p" </dev/null 2>&1
  else echo "donut: the file is gone"; fi ;;
commit)
  m=$(mktemp 2>/dev/null) || { printf "rc\0%s\0out\0%s\0" 1 "no temporary file for the message"; exit 0; }
  trap "rm -f \"\$m\"" EXIT
  cat >"$m"
  out=$(git -c core.fsmonitor=false add -A </dev/null 2>&1) && out=$(git -c core.fsmonitor=false commit -q -F "$m" </dev/null 2>&1)
  rc=$?
  printf "rc\0%s\0" "$rc"
  [ $rc = 0 ] && printf "hash\0%s\0" "$($R rev-parse -q --short HEAD 2>/dev/null)"
  printf "out\0%s\0" "$out" ;;
esac
exit 0
"#;

/// The one exec command every worktree request uses (the script, single-quoted for `sh -c`).
/// tools/testsshd answers exactly this command.
pub fn worktree_command() -> String {
    format!("sh -c '{}{SCRIPT}'", donut_hc::PATH_PREFIX)
}

// ---------------------------------------------------------------- records

/// One changed file's state, as git's porcelain letter folds into it (herdr-app's Changes mod
/// shows the same four).
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Changed, or its type changed.
    Modified,
    /// New: staged as added, or untracked.
    Added,
    Deleted,
    /// A merge conflict.
    Conflicted,
}

impl ChangeKind {
    /// The one-letter mark the Files tree and the Changes list show.
    pub fn letter(self) -> &'static str {
        match self {
            ChangeKind::Modified => "M",
            ChangeKind::Added => "A",
            ChangeKind::Deleted => "D",
            ChangeKind::Conflicted => "U",
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ChangedFile {
    /// Relative to the repository root, exactly as git printed it (sent back for its diff).
    pub path: String,
    /// The path made safe to show: control, bidi and zero-width characters as visible escapes.
    pub display: String,
    pub kind: ChangeKind,
    /// Not tracked by git yet (its lines aren't counted: `added` is 0).
    pub untracked: bool,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
    /// Its diff can be asked for (a path with a newline can't go over the line-based stdin).
    pub diffable: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct WorktreeStatus {
    /// The folder asked about.
    pub folder: String,
    /// The repository root (git's toplevel), or None when the folder isn't in one.
    pub root: Option<String>,
    /// The branch, or the short commit when detached; empty in a repository with no commits.
    pub branch: String,
    /// Whether the repository has a commit yet.
    pub has_head: bool,
    pub files: Vec<ChangedFile>,
    pub added: u32,
    pub removed: u32,
    /// More than [`MAX_FILES`] files changed, or the output was cut: only the first are listed.
    pub truncated: bool,
    /// Why there is no repository status: "Not a git repository", "The folder is gone", ….
    pub problem: Option<String>,
}

impl WorktreeStatus {
    fn without(folder: &str, problem: &str) -> WorktreeStatus {
        WorktreeStatus {
            folder: folder.to_owned(),
            root: None,
            branch: String::new(),
            has_head: false,
            files: Vec::new(),
            added: 0,
            removed: 0,
            truncated: false,
            problem: Some(problem.to_owned()),
        }
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CommitOutcome {
    pub ok: bool,
    /// The new commit's short hash.
    pub hash: Option<String>,
    /// What git said (made safe to show, capped): a hook's complaint, "nothing to commit".
    pub output: String,
}

// ---------------------------------------------------------------- input checks

/// A folder or path donut will send: non-empty, not too long, no NUL, CR or newline.
fn sendable(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_PATH && !s.contains(['\0', '\n', '\r'])
}

/// An absolute folder the script can `cd` to.
pub fn valid_folder(folder: &str) -> bool {
    folder.starts_with('/') && sendable(folder)
}

/// A repo-relative path the diff may ask for: relative, no `..` component.
fn valid_rel_path(path: &str) -> bool {
    sendable(path) && !path.starts_with('/') && !path.split('/').any(|c| c == "..")
}

/// A commit message as the person typed it, made safe to commit: CRLF as LF, no control
/// characters but newline and tab, no bidi or zero-width tricks, trimmed, capped. None when
/// nothing is left.
pub fn clean_message(message: &str) -> Option<String> {
    let text: String = message
        .replace("\r\n", "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || donut_hc::printable(c))
        .take(MAX_MESSAGE)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| format!("{text}\n"))
}

/// Host text shown as text: newline, tab and CR as `\n` `\t` `\r`, other controls and format
/// characters (bidi, zero-width) as `\u{XXXX}`.
pub fn visible(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if !donut_hc::printable(c) => out.push_str(&format!("\\u{{{:04X}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Git's message after a commit: printable lines only (newlines kept), capped.
fn note(s: &str) -> String {
    let text: String = s.chars().filter(|&c| c == '\n' || donut_hc::printable(c)).take(MAX_NOTE).collect();
    text.trim().to_owned()
}

// ---------------------------------------------------------------- parsing

/// The script's records after its header (anything before the header is skipped). None when
/// there is no header: not our script's output.
fn records(out: &[u8]) -> Option<Vec<&[u8]>> {
    let at = out.windows(HEADER.len()).position(|w| w == HEADER)?;
    let body = &out[at + HEADER.len()..];
    let mut fields: Vec<&[u8]> = body.split(|&b| b == 0).collect();
    // The last field is whatever followed the final NUL: empty when the output was whole.
    fields.pop();
    Some(fields)
}

fn problem_of(field: &[u8]) -> Option<&'static str> {
    Some(match field {
        b"!nogit" => "git isn't installed on the host",
        b"!gone" => "The folder is gone",
        b"!norepo" => "Not a git repository",
        _ => return None,
    })
}

fn text(field: &[u8]) -> Option<String> {
    std::str::from_utf8(field).ok().map(str::to_owned)
}

/// A porcelain v1 entry `XY path` → (kind, untracked, path). Unknown status letters are refused.
fn porcelain(entry: &[u8]) -> Option<(ChangeKind, bool, &[u8])> {
    if entry.len() < 4 || entry[2] != b' ' {
        return None;
    }
    let (x, y) = (entry[0], entry[1]);
    const LETTERS: &[u8] = b" MTADRCU?!";
    if !LETTERS.contains(&x) || !LETTERS.contains(&y) {
        return None;
    }
    let xy = [x, y];
    let path = &entry[3..];
    let kind = match &xy {
        b"!!" => return None, // ignored files are never asked for
        b"??" => return Some((ChangeKind::Added, true, path)),
        _ if x == b'U' || y == b'U' || &xy == b"AA" || &xy == b"DD" => ChangeKind::Conflicted,
        _ if x == b'D' || y == b'D' => ChangeKind::Deleted,
        _ if x == b'A' || y == b'A' => ChangeKind::Added,
        _ => ChangeKind::Modified,
    };
    Some((kind, false, path))
}

/// A numstat `-z` entry `added\tremoved\tpath` → (added, removed, binary, path).
fn numstat(entry: &[u8]) -> Option<(u32, u32, bool, &[u8])> {
    let mut it = entry.splitn(3, |&b| b == b'\t');
    let (a, r, path) = (it.next()?, it.next()?, it.next()?);
    if path.is_empty() {
        return None;
    }
    let count = |f: &[u8]| -> Option<Option<u32>> {
        if f == b"-" {
            return Some(None);
        }
        if f.is_empty() || f.len() > 9 || !f.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(f).ok()?.parse().ok().map(Some)
    };
    let (a, r) = (count(a)?, count(r)?);
    Some((a.unwrap_or(0), r.unwrap_or(0), a.is_none() || r.is_none(), path))
}

/// The status op's output. `cut` says the output itself was cut at the byte cap.
pub fn parse_status(folder: &str, out: &[u8], cut: bool) -> WorktreeStatus {
    let Some(fields) = records(out) else {
        return WorktreeStatus::without(folder, "The host's answer wasn't git status");
    };
    if let Some(p) = fields.first().and_then(|f| problem_of(f)) {
        return WorktreeStatus::without(folder, p);
    }
    let mut s = WorktreeStatus::without(folder, "The host's answer wasn't git status");
    let mut it = fields.into_iter();
    let mut entries: Vec<(ChangeKind, bool, &[u8])> = Vec::new();
    let mut stats: std::collections::HashMap<&[u8], (u32, u32, bool)> = std::collections::HashMap::new();
    let mut done = false;
    while let Some(key) = it.next() {
        match key {
            b"root" => {
                s.root = it.next().and_then(text).filter(|r| valid_folder(r));
            }
            b"branch" => s.branch = it.next().map(|b| donut_hc::shown(&String::from_utf8_lossy(b), 200)).unwrap_or_default(),
            b"head" => s.has_head = it.next() == Some(b"1"),
            b"status" => {
                for e in it.by_ref() {
                    if e == b"@end" {
                        break;
                    }
                    if entries.len() >= MAX_FILES {
                        s.truncated = true;
                        continue;
                    }
                    if let Some(p) = porcelain(e) {
                        entries.push(p);
                    }
                }
            }
            b"numstat" => {
                for e in it.by_ref() {
                    if e == b"@end" {
                        break;
                    }
                    if stats.len() >= MAX_FILES * 2 {
                        continue;
                    }
                    if let Some((a, r, bin, path)) = numstat(e) {
                        // Without a commit, staged and unstaged counts are two lists: add them up.
                        let old = stats.entry(path).or_insert((0, 0, false));
                        *old = (old.0.saturating_add(a), old.1.saturating_add(r), old.2 || bin);
                    }
                }
            }
            b"done" => {
                done = true;
                break;
            }
            _ => {}
        }
    }
    if s.root.is_none() {
        return s;
    }
    s.problem = None;
    s.truncated |= cut || !done;
    let mut seen = std::collections::HashSet::new();
    for (kind, untracked, raw) in entries {
        if raw.len() > MAX_PATH || !seen.insert(raw) {
            continue;
        }
        let path = String::from_utf8_lossy(raw).into_owned();
        let lossless = path.as_bytes() == raw;
        let (added, removed, binary) = stats.get(raw).copied().unwrap_or((0, 0, false));
        s.added = s.added.saturating_add(added);
        s.removed = s.removed.saturating_add(removed);
        s.files.push(ChangedFile {
            display: visible(&path),
            diffable: lossless && valid_rel_path(&path),
            path,
            kind,
            untracked,
            added,
            removed,
            binary,
        });
    }
    s
}

/// The diff op's output, through the Changes tab's own unified-diff parser.
pub fn parse_file_diff(root: &str, path: &str, out: &[u8], cut: bool) -> FileDiff {
    let full = format!("{}/{path}", root.trim_end_matches('/'));
    let unavailable = |note: &str| FileDiff {
        path: full.clone(),
        status: crate::diff::DiffStatus::Unavailable,
        binary: false,
        added: 0,
        removed: 0,
        hunks: Vec::new(),
        truncated: cut,
        note: Some(note.to_owned()),
    };
    let Some(at) = out.windows(HEADER.len()).position(|w| w == HEADER) else {
        return unavailable("The host's answer wasn't a diff");
    };
    let body = &out[at + HEADER.len()..];
    if let Some(p) = body.split(|&b| b == 0).next().and_then(problem_of) {
        return unavailable(p);
    }
    let Some(diff) = body.strip_prefix(b"diff\0") else {
        return unavailable("The host's answer wasn't a diff");
    };
    crate::diff::parse(&full, &String::from_utf8_lossy(diff), cut)
}

/// The commit op's output.
pub fn parse_commit(out: &[u8]) -> CommitOutcome {
    let failed = |why: &str| CommitOutcome { ok: false, hash: None, output: why.to_owned() };
    let Some(fields) = records(out) else {
        return failed("The host's answer wasn't a commit result");
    };
    if let Some(p) = fields.first().and_then(|f| problem_of(f)) {
        return failed(p);
    }
    let (mut rc, mut hash, mut output) = (None, None, String::new());
    let mut it = fields.into_iter();
    while let Some(key) = it.next() {
        let value = it.next();
        match key {
            b"rc" => rc = value.and_then(text),
            b"hash" => {
                hash = value
                    .and_then(text)
                    .filter(|h| (4..=64).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()))
            }
            b"out" => output = value.map(|o| note(&String::from_utf8_lossy(o))).unwrap_or_default(),
            _ => {}
        }
    }
    match rc.as_deref() {
        Some("0") => CommitOutcome { ok: true, hash, output },
        Some(_) => CommitOutcome { ok: false, hash: None, output: if output.is_empty() { "git commit failed".into() } else { output } },
        None => failed("The commit's result never arrived; check the repository on the host"),
    }
}

/// The git mark for a path in the Files tree, from a status: a file's own letter, or for a
/// folder the mark of what changed inside it (a conflict over a deletion over the rest). `path`
/// is absolute.
pub fn mark_for(status: &WorktreeStatus, path: &str, is_dir: bool) -> Option<ChangeKind> {
    let root = status.root.as_deref()?.trim_end_matches('/');
    let rel = path.strip_prefix(root)?.strip_prefix('/')?.trim_end_matches('/');
    if rel.is_empty() {
        return None;
    }
    if !is_dir {
        return status.files.iter().find(|f| f.path == rel).map(|f| f.kind);
    }
    let prefix = format!("{rel}/");
    let rank = |k: ChangeKind| match k {
        ChangeKind::Conflicted => 3,
        ChangeKind::Deleted => 2,
        ChangeKind::Added => 1,
        ChangeKind::Modified => 0,
    };
    status.files.iter().filter(|f| f.path.starts_with(&prefix)).map(|f| f.kind).max_by_key(|&k| rank(k)).map(|k| match k {
        // A folder holding only new files is itself new; anything else inside makes it modified.
        ChangeKind::Added if status.files.iter().any(|f| f.path.starts_with(&prefix) && f.kind != ChangeKind::Added) => ChangeKind::Modified,
        k => k,
    })
}

// ---------------------------------------------------------------- transport

/// Run the worktree command with `input` on stdin; at most `max` bytes back.
async fn run(session: &Session, input: Vec<u8>, max: usize, timeout: Duration) -> Result<(Vec<u8>, bool), DonutError> {
    let deadline = tokio::time::Instant::now() + timeout;
    let slow = || DonutError::Network { detail: "the host took too long to answer".into() };
    let stream = tokio::time::timeout_at(deadline, session.open_stream(&worktree_command())).await.map_err(|_| slow())??;
    stream.write(input)?;
    stream.eof()?;
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, stream.recv()).await.map_err(|_| slow())? {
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

fn input(op: &str, folder: &str, rest: &[&str]) -> Vec<u8> {
    let mut s = format!("{op}\n{folder}\n");
    for r in rest {
        s.push_str(r);
    }
    s.into_bytes()
}

fn bad(detail: &str) -> DonutError {
    DonutError::Network { detail: detail.into() }
}

/// Git on a host, over an SSH connection the app already has (Files' or the hub's).
#[derive(uniffi::Object)]
pub struct HostGit {
    session: Arc<Session>,
}

#[uniffi::export]
impl HostGit {
    #[uniffi::constructor]
    pub fn new(ssh: Arc<crate::SshSession>) -> Arc<HostGit> {
        Arc::new(HostGit { session: ssh.inner.clone() })
    }

    /// The working tree of the repository `folder` is in: changed files with line counts.
    /// A folder outside a repository is not an error: `problem` says so.
    pub async fn status(&self, folder: String) -> Result<WorktreeStatus, DonutError> {
        if !valid_folder(&folder) {
            return Err(bad("donut can't use this folder's name"));
        }
        let session = self.session.clone();
        on_runtime(async move {
            let (out, cut) = run(&session, input("status", &folder, &[]), STATUS_BYTES, READ_TIMEOUT).await?;
            Ok(parse_status(&folder, &out, cut))
        })
        .await
    }

    /// One changed file's diff against HEAD (the whole file when untracked). `root` is the
    /// status's root and `path` a [`ChangedFile::path`].
    pub async fn diff(&self, root: String, path: String) -> Result<FileDiff, DonutError> {
        if !valid_folder(&root) || !valid_rel_path(&path) {
            return Err(bad("donut can't diff a file with this name"));
        }
        let session = self.session.clone();
        on_runtime(async move {
            let (out, cut) = run(&session, input("diff", &root, &[&path, "\n"]), DIFF_BYTES, READ_TIMEOUT).await?;
            Ok(parse_file_diff(&root, &path, &out, cut))
        })
        .await
    }

    /// `git add -A && git commit -F <message>` in the repository at `root`. The app asks the
    /// person first. The message is cleaned ([`clean_message`]); an empty one is refused.
    pub async fn commit(&self, root: String, message: String) -> Result<CommitOutcome, DonutError> {
        if !valid_folder(&root) {
            return Err(bad("donut can't use this folder's name"));
        }
        let message = clean_message(&message).ok_or_else(|| bad("the commit message is empty"))?;
        let session = self.session.clone();
        on_runtime(async move {
            let (out, cut) = run(&session, input("commit", &root, &[&message]), COMMIT_BYTES, COMMIT_TIMEOUT).await?;
            let mut o = parse_commit(&out);
            if cut && !o.ok {
                o.output = format!("{} (cut short)", o.output);
            }
            Ok(o)
        })
        .await
    }
}

/// The Files tree's mark for a path (absolute) from a status: "M", "A", "D", "U" or None.
#[uniffi::export]
pub fn worktree_mark(status: &WorktreeStatus, path: String, is_dir: bool) -> Option<String> {
    mark_for(status, &path, is_dir).map(|k| k.letter().to_owned())
}

/// The exact command the worktree requests exec (tools/testsshd answers it).
#[uniffi::export]
pub fn worktree_exec_command() -> String {
    worktree_command()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(parts: &[&[u8]]) -> Vec<u8> {
        let mut v = b"Last login: banner\n".to_vec();
        v.extend_from_slice(HEADER);
        for p in parts {
            v.extend_from_slice(p);
            v.push(0);
        }
        v
    }

    const ROOT: &str = "/home/u/repo";

    fn sample() -> Vec<u8> {
        out(&[
            b"root", ROOT.as_bytes(), b"branch", b"main", b"head", b"1", b"status",
            b" M src/app.py", b" D old.txt", b"?? notes/new.md", b"UU both.txt", b"A  staged.rs", b"!! ignored", b"zz bogus", b"@end",
            b"numstat", b"2\t1\tsrc/app.py", b"0\t1\told.txt", b"-\t-\tlogo.png", b"x\t1\tbad", b"3\t0\tstaged.rs", b"@end",
            b"done",
        ])
    }

    #[test]
    fn the_script_has_no_single_quote_and_reads_everything_from_stdin() {
        assert!(!SCRIPT.contains('\''), "the script is wrapped in single quotes");
        assert!(worktree_command().starts_with("sh -c '") && worktree_command().ends_with('\''));
        assert!(!SCRIPT.contains("eval"), "nothing is re-parsed by the shell");
        for op in ["status)", "diff)", "commit)"] {
            assert!(SCRIPT.contains(op));
        }
    }

    #[test]
    fn status_parses_kinds_counts_and_skips_junk() {
        let s = parse_status(ROOT, &sample(), false);
        assert_eq!(s.problem, None);
        assert_eq!(s.root.as_deref(), Some(ROOT));
        assert_eq!(s.branch, "main");
        assert!(s.has_head && !s.truncated);
        let kinds: Vec<_> = s.files.iter().map(|f| (f.path.as_str(), f.kind, f.untracked)).collect();
        assert_eq!(
            kinds,
            [
                ("src/app.py", ChangeKind::Modified, false),
                ("old.txt", ChangeKind::Deleted, false),
                ("notes/new.md", ChangeKind::Added, true),
                ("both.txt", ChangeKind::Conflicted, false),
                ("staged.rs", ChangeKind::Added, false),
            ],
            "ignored and unknown letters dropped"
        );
        assert_eq!((s.files[0].added, s.files[0].removed), (2, 1));
        assert_eq!((s.added, s.removed), (5, 2), "a bad count line is dropped, the rest add up");
    }

    #[test]
    fn status_reports_no_repo_gone_and_garbage() {
        assert_eq!(parse_status("/x", &out(&[b"!norepo"]), false).problem.as_deref(), Some("Not a git repository"));
        assert_eq!(parse_status("/x", &out(&[b"!gone"]), false).problem.as_deref(), Some("The folder is gone"));
        assert_eq!(parse_status("/x", &out(&[b"!nogit"]), false).problem.as_deref(), Some("git isn't installed on the host"));
        let g = parse_status("/x", b"root\0/etc\0", false);
        assert!(g.problem.is_some() && g.root.is_none(), "no header: not ours");
        let rel = parse_status("/x", &out(&[b"root", b"relative/root", b"done"]), false);
        assert!(rel.root.is_none() && rel.problem.is_some(), "a relative root is refused");
    }

    #[test]
    fn status_cut_short_is_truncated_and_caps_files() {
        let mut v = sample();
        v.truncate(v.len() - 6); // loses "done\0"
        assert!(parse_status(ROOT, &v, false).truncated);
        assert!(parse_status(ROOT, &sample(), true).truncated);
        let mut parts: Vec<Vec<u8>> = vec![b"root".to_vec(), ROOT.as_bytes().to_vec(), b"status".to_vec()];
        for i in 0..MAX_FILES + 10 {
            parts.push(format!("?? f{i}").into_bytes());
        }
        parts.push(b"@end".to_vec());
        parts.push(b"done".to_vec());
        let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
        let s = parse_status(ROOT, &out(&refs), false);
        assert_eq!(s.files.len(), MAX_FILES);
        assert!(s.truncated);
    }

    #[test]
    fn hostile_paths_are_shown_escaped_and_not_diffable() {
        let s = parse_status(
            ROOT,
            &out(&[b"root", ROOT.as_bytes(), b"branch", b"ma\x1b[31min\xe2\x80\xae", b"status", b"?? a\nb", b"?? evil\xe2\x80\xaetxt.exe", b"?? ../up", b"?? bad\xff", b"@end", b"done"]),
            false,
        );
        assert_eq!(s.branch, "ma[31min", "escape and bidi stripped from the branch");
        assert_eq!(s.files[0].display, "a\\nb");
        assert!(!s.files[0].diffable, "a newline can't go over stdin");
        assert_eq!(s.files[1].display, "evil\\u{202E}txt.exe");
        assert!(s.files[1].diffable);
        assert!(!s.files[2].diffable, "no .. components");
        assert!(!s.files[3].diffable, "not UTF-8: it wouldn't round-trip");
    }

    #[test]
    fn numstat_without_head_adds_staged_and_unstaged() {
        let s = parse_status(
            ROOT,
            &out(&[b"root", ROOT.as_bytes(), b"head", b"0", b"status", b"AM a.txt", b"@end", b"numstat", b"2\t0\ta.txt", b"1\t1\ta.txt", b"@end", b"done"]),
            false,
        );
        assert!(!s.has_head);
        assert_eq!((s.files[0].added, s.files[0].removed), (3, 1));
    }

    #[test]
    fn diff_goes_through_the_unified_parser() {
        let d = parse_file_diff(ROOT, "src/app.py", &out(&[b"diff"]).iter().chain(b"diff --git a/src/app.py b/src/app.py\n--- a/src/app.py\n+++ b/src/app.py\n@@ -1,2 +1,2 @@\n def main():\n-    return 1\n+    return 2\n").copied().collect::<Vec<_>>(), false);
        assert_eq!(d.path, "/home/u/repo/src/app.py");
        assert_eq!((d.added, d.removed), (1, 1));
        assert_eq!(d.hunks.len(), 1);
        let gone = parse_file_diff(ROOT, "x", &out(&[b"!gone"]), false);
        assert_eq!(gone.note.as_deref(), Some("The folder is gone"));
        assert_eq!(parse_file_diff(ROOT, "x", b"diff --git", false).status, crate::diff::DiffStatus::Unavailable);
    }

    #[test]
    fn commit_outcomes() {
        let ok = parse_commit(&out(&[b"rc", b"0", b"hash", b"abc1234", b"out", b""]));
        assert_eq!(ok, CommitOutcome { ok: true, hash: Some("abc1234".into()), output: String::new() });
        let fail = parse_commit(&out(&[b"rc", b"1", b"out", b"pre-commit: \x1b]0;pwn\x07lint failed\n"]));
        assert!(!fail.ok && fail.hash.is_none());
        assert_eq!(fail.output, "pre-commit: ]0;pwnlint failed");
        let bad_hash = parse_commit(&out(&[b"rc", b"0", b"hash", b"$(rm -rf)", b"out", b""]));
        assert!(bad_hash.ok && bad_hash.hash.is_none());
        assert!(!parse_commit(&out(&[b"rc"])).ok, "no rc value: unknown, not success");
        assert!(!parse_commit(b"").ok);
    }

    #[test]
    fn messages_are_cleaned_and_inputs_checked() {
        assert_eq!(clean_message("  fix: it\r\n\r\nbody\x1b[2J\u{202E}  ").as_deref(), Some("fix: it\n\nbody[2J\n"));
        assert_eq!(clean_message(" \n\t "), None);
        assert_eq!(clean_message(&"x".repeat(MAX_MESSAGE * 2)).unwrap().len(), MAX_MESSAGE + 1);
        assert!(valid_folder("/a b/c'd\"$(x)"), "quotes are fine: nothing is parsed by a shell");
        assert!(!valid_folder("rel") && !valid_folder("/a\nb") && !valid_folder(""));
        assert!(!valid_rel_path("/abs") && !valid_rel_path("a/../b") && valid_rel_path("a/..b"));
        assert_eq!(input("diff", "/r", &["p", "\n"]), b"diff\n/r\np\n");
    }

    #[test]
    fn marks_for_files_and_folders() {
        let s = parse_status(ROOT, &sample(), false);
        let m = |p: &str, d: bool| mark_for(&s, p, d);
        assert_eq!(m("/home/u/repo/src/app.py", false), Some(ChangeKind::Modified));
        assert_eq!(m("/home/u/repo/src", true), Some(ChangeKind::Modified));
        assert_eq!(m("/home/u/repo/notes", true), Some(ChangeKind::Added), "only new files inside");
        assert_eq!(m("/home/u/repo/README.md", false), None);
        assert_eq!(m("/home/u/repo", true), None);
        assert_eq!(m("/home/u/repository/src/app.py", false), None, "a sibling with the same prefix");
        assert_eq!(m("/elsewhere/src/app.py", false), None);
        let sib = parse_status(ROOT, &out(&[b"root", ROOT.as_bytes(), b"status", b"?? docs-old/a.md", b"@end", b"done"]), false);
        assert_eq!(mark_for(&sib, "/home/u/repo/docs", true), None, "a sibling folder sharing the name's start");
        assert_eq!(mark_for(&sib, "/home/u/repo/docs-old", true), Some(ChangeKind::Added));
    }

    /// The real script under sh against a real repository (git with no user config).
    mod real {
        use super::*;
        use std::io::Write;
        use std::path::{Path, PathBuf};
        use std::process::{Command, Stdio};

        fn git(dir: &Path, args: &[&str]) {
            let ok = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
        }

        fn script(stdin: &[u8], home: &Path) -> Vec<u8> {
            let mut child = Command::new("/bin/sh")
                .arg("-c")
                .arg(worktree_command())
                .env("HOME", home)
                .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(stdin).unwrap();
            child.wait_with_output().unwrap().stdout
        }

        /// A repo in a folder whose name a shell would mangle, with every kind of change.
        fn repo() -> (PathBuf, PathBuf) {
            let base = std::env::temp_dir().join(format!("donut-worktree-{}-{:?}", std::process::id(), std::thread::current().id()));
            let _ = std::fs::remove_dir_all(&base);
            let dir = base.join("it's a $(repo) \"x\"");
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(base.join("gitconfig"), "[user]\n\tname = t\n\temail = t@example.invalid\n[commit]\n\tgpgsign = false\n").unwrap();
            std::fs::write(dir.join("src/app.py"), "a\nb\n").unwrap();
            std::fs::write(dir.join("old.txt"), "x\n").unwrap();
            git(&dir, &["init", "-q"]);
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-q", "-m", "init"]);
            std::fs::write(dir.join("src/app.py"), "a\nc\nd\n").unwrap();
            std::fs::remove_file(dir.join("old.txt")).unwrap();
            std::fs::write(dir.join("new file.md"), "n\n").unwrap();
            (base, std::fs::canonicalize(&dir).unwrap())
        }

        #[test]
        fn status_diff_and_commit_against_a_real_repo() {
            let (base, dir) = repo();
            let folder = dir.join("src").to_str().unwrap().to_owned();
            let s = parse_status(&folder, &script(&input("status", &folder, &[]), &base), false);
            assert_eq!(s.problem, None, "{s:?}");
            assert_eq!(s.root.as_deref(), dir.to_str(), "the root, from a subfolder");
            assert_eq!(s.branch, "main");
            let mut got: Vec<_> = s.files.iter().map(|f| (f.path.as_str(), f.kind, f.added, f.removed)).collect();
            got.sort_by_key(|g| g.0);
            assert_eq!(got, [("new file.md", ChangeKind::Added, 0, 0), ("old.txt", ChangeKind::Deleted, 0, 1), ("src/app.py", ChangeKind::Modified, 2, 1)]);

            let root = s.root.clone().unwrap();
            let d = parse_file_diff(&root, "src/app.py", &script(&input("diff", &root, &["src/app.py", "\n"]), &base), false);
            assert_eq!((d.added, d.removed, d.status), (2, 1, crate::diff::DiffStatus::Modified), "{d:?}");
            let n = parse_file_diff(&root, "new file.md", &script(&input("diff", &root, &["new file.md", "\n"]), &base), false);
            assert_eq!((n.added, n.status), (1, crate::diff::DiffStatus::Added), "an untracked file is all new: {n:?}");

            let message = clean_message("feat: it's \"done\" $(touch pwned) `touch pwned2`\n\nbody").unwrap();
            // The repo's own hook refuses: a failure with git's (hook's) words, escapes stripped.
            let hook = dir.join(".git/hooks/pre-commit");
            std::fs::write(&hook, "#!/bin/sh\nprintf 'lint \\033[31mfailed\\n'\nexit 1\n").unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let refused = parse_commit(&script(&input("commit", &root, &[&message]), &base));
            assert!(!refused.ok && refused.hash.is_none(), "{refused:?}");
            assert_eq!(refused.output, "lint [31mfailed", "the hook's words, without the escape");
            std::fs::remove_file(&hook).unwrap();
            let c = parse_commit(&script(&input("commit", &root, &[&message]), &base));
            assert!(c.ok, "{c:?}");
            assert!(c.hash.as_deref().is_some_and(|h| h.len() >= 4));
            assert!(!dir.join("pwned").exists() && !dir.join("pwned2").exists() && !Path::new("pwned").exists(), "the message is never run");
            let log = Command::new("git").arg("-C").arg(&dir).args(["log", "-1", "--format=%B"]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), message.trim(), "the message arrives byte for byte");
            let after = parse_status(&root, &script(&input("status", &root, &[]), &base), false);
            assert!(after.files.is_empty(), "add -A took everything: {after:?}");
            let again = parse_commit(&script(&input("commit", &root, &[&message]), &base));
            assert!(!again.ok, "nothing to commit is a failure");

            let outside = base.to_str().unwrap().to_owned();
            assert_eq!(parse_status(&outside, &script(&input("status", &outside, &[]), &base), false).problem.as_deref(), Some("Not a git repository"));
            let gone = format!("{outside}/nope");
            assert_eq!(parse_status(&gone, &script(&input("status", &gone, &[]), &base), false).problem.as_deref(), Some("The folder is gone"));
            let _ = std::fs::remove_dir_all(&base);
        }
    }
}
