//! `git diff` for one file on the host: the shell command (every untrusted value single-quoted,
//! git told not to run external diff/textconv helpers or fsmonitor and not to take optional
//! locks) and a parser from unified-diff text to hunks of syntax-coloured lines.

use crate::syntax::{highlight, lang_for, SyntaxSpan};

/// Lines kept for one file; the rest is dropped and `truncated` set.
pub const MAX_LINES: usize = 3000;
/// Hunks kept for one file.
const MAX_HUNKS: usize = 500;
/// Characters kept per diff line.
const MAX_LINE_CHARS: usize = 2000;
/// Characters of non-diff output (git errors, our notes) passed back as `note`.
const MAX_NOTE: usize = 500;
/// Marker our script prints for its own notes (not git output).
const NOTE: &str = "donut: ";

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`
    NoNewline,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    /// The line without its `+`/`-`/` ` marker, split into coloured spans.
    pub spans: Vec<SyntaxSpan>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct DiffHunk {
    /// `@@ -1,4 +1,5 @@ fn main()` as git printed it.
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    /// No uncommitted change (already committed, or reverted).
    Unchanged,
    /// The diff couldn't be produced; `note` says why.
    Unavailable,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FileDiff {
    pub path: String,
    pub status: DiffStatus,
    pub binary: bool,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<DiffHunk>,
    /// Lines, hunks or bytes were cut.
    pub truncated: bool,
    /// Why there is no diff, or git's warnings.
    pub note: Option<String>,
}

/// POSIX single quoting. Callers refuse `'` and `\` first (see [`diff_command`]) so the result
/// reads the same under sh, bash, zsh and fish, whichever is the login shell.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The exec command that prints the uncommitted diff of `path` (absolute, normalised) against
/// HEAD, or of the whole file when it is untracked. None for a path that can't be passed safely.
pub fn diff_command(path: &str) -> Option<String> {
    let path = crate::edits::normal_path(path, None)?;
    if path.contains(['\'', '\\']) {
        return None;
    }
    let (dir, base) = path.rsplit_once('/')?;
    let dir = if dir.is_empty() { "/" } else { dir };
    // --literal-pathspecs: a name like `:(glob)*` is a file, not pathspec magic. core.fsmonitor
    // would run a hook from the repo's config; --no-ext-diff/--no-textconv likewise.
    let git = "git --no-pager --literal-pathspecs -c core.fsmonitor=false -c core.quotepath=false \
               -c diff.noprefix=false -c diff.mnemonicPrefix=false -c diff.relative=false -c color.ui=never";
    let opts = "--no-color --no-ext-diff --no-textconv";
    let (d, b) = (q(dir), q(base));
    let script = format!(
        "{prefix}export GIT_OPTIONAL_LOCKS=0; \
         cd {d} 2>/dev/null || {{ echo '{NOTE}the folder is gone'; exit 0; }}; \
         git rev-parse --is-inside-work-tree >/dev/null 2>&1 || {{ echo '{NOTE}not in a git repository'; exit 0; }}; \
         if {git} ls-files --error-unmatch -- {b} >/dev/null 2>&1; then {git} diff {opts} HEAD -- {b}; \
         elif [ -e {b} ]; then {git} diff {opts} --no-index -- /dev/null {b}; \
         else echo '{NOTE}the file is gone'; fi; exit 0",
        prefix = donut_hc::PATH_PREFIX,
    );
    Some(format!("sh -c {}", q(&script)))
}

/// Host text made safe to show as code: tabs kept, other control and format characters (escape
/// sequences, bidi overrides that reorder what a reviewer sees, zero-width) as visible `\u{XXXX}`.
fn safe(s: &str) -> std::borrow::Cow<'_, str> {
    if s.chars().all(|c| c == '\t' || donut_hc::printable(c)) {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if c == '\t' || donut_hc::printable(c) {
            out.push(c);
        } else {
            out.push_str(&format!("\\u{{{:04X}}}", c as u32));
        }
    }
    std::borrow::Cow::Owned(out)
}

fn clip(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

/// `@@ -a[,b] +c[,d] @@ …` → (a, c).
fn hunk_starts(h: &str) -> Option<(u32, u32)> {
    let mut it = h.strip_prefix("@@ ")?.split(' ');
    let start = |t: &str, sign: char| t.strip_prefix(sign)?.split(',').next()?.parse::<u32>().ok();
    Some((start(it.next()?, '-')?, start(it.next()?, '+')?))
}

/// Parse git's output for one file. `cut` says the output itself was cut short.
pub fn parse(path: &str, output: &str, cut: bool) -> FileDiff {
    let lang = lang_for(path);
    let mut d = FileDiff {
        path: path.to_owned(),
        status: DiffStatus::Modified,
        binary: false,
        added: 0,
        removed: 0,
        hunks: Vec::new(),
        truncated: cut,
        note: None,
    };
    let mut notes: Vec<&str> = Vec::new();
    let mut seen_header = false;
    let mut kept = 0usize;
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in output.lines() {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            if seen_header {
                break; // one file per request; anything after is not ours
            }
            seen_header = true;
            in_hunk = false;
            continue;
        }
        if !seen_header {
            notes.push(line.strip_prefix(NOTE).unwrap_or(line));
            continue;
        }
        if line.starts_with("@@") {
            let h = line;
            in_hunk = true;
            let Some((o, n)) = hunk_starts(h) else {
                in_hunk = false;
                continue;
            };
            (old_no, new_no) = (o, n);
            if d.hunks.len() >= MAX_HUNKS {
                d.truncated = true;
                in_hunk = false;
                continue;
            }
            d.hunks.push(DiffHunk { header: clip(&safe(h), 200), old_start: o, new_start: n, lines: Vec::new() });
            continue;
        }
        if !in_hunk {
            if line.starts_with("new file mode") {
                d.status = DiffStatus::Added;
            } else if line.starts_with("deleted file mode") {
                d.status = DiffStatus::Deleted;
            } else if line.starts_with("rename from") || line.starts_with("rename to") {
                d.status = DiffStatus::Renamed;
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                d.binary = true;
            }
            continue;
        }
        let (kind, body) = match line.chars().next() {
            Some('+') => (DiffLineKind::Added, &line[1..]),
            Some('-') => (DiffLineKind::Removed, &line[1..]),
            Some(' ') => (DiffLineKind::Context, &line[1..]),
            Some('\\') => (DiffLineKind::NoNewline, line),
            None => (DiffLineKind::Context, ""), // some tools strip the space of an empty line
            _ => {
                in_hunk = false; // unexpected text ends the hunk (e.g. stderr interleaved)
                continue;
            }
        };
        let (o, n) = match kind {
            DiffLineKind::Added => {
                d.added += 1;
                new_no += 1;
                (None, Some(new_no - 1))
            }
            DiffLineKind::Removed => {
                d.removed += 1;
                old_no += 1;
                (Some(old_no - 1), None)
            }
            DiffLineKind::Context => {
                old_no += 1;
                new_no += 1;
                (Some(old_no - 1), Some(new_no - 1))
            }
            DiffLineKind::NoNewline => (None, None),
        };
        if kept >= MAX_LINES {
            d.truncated = true;
            continue; // keep counting +/- for the totals
        }
        kept += 1;
        let body = clip(&safe(body), MAX_LINE_CHARS);
        let spans = if kind == DiffLineKind::NoNewline { highlight(&body, None) } else { highlight(&body, lang) };
        d.hunks.last_mut().unwrap().lines.push(DiffLine { kind, old_line: o, new_line: n, spans });
    }
    if !seen_header {
        // Our own notes and git's errors both mean no diff could be made.
        if output.trim().is_empty() {
            d.status = DiffStatus::Unchanged;
            notes.push("No uncommitted changes: it matches HEAD (already committed, or put back).");
        } else {
            d.status = DiffStatus::Unavailable;
        }
    }
    let note = notes.iter().map(|s| safe(s.trim())).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    d.note = (!note.is_empty()).then(|| clip(&note, MAX_NOTE));
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::SyntaxKind;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn modified_file() {
        let d = parse("/r/src/main.rs", &fixture("modified.diff"), false);
        assert_eq!((d.status, d.added, d.removed, d.hunks.len(), d.truncated), (DiffStatus::Modified, 3, 1, 2, false));
        let h = &d.hunks[0];
        assert_eq!((h.old_start, h.new_start), (1, 1));
        assert!(h.header.ends_with("fn main()"));
        let added: Vec<_> = h.lines.iter().filter(|l| l.kind == DiffLineKind::Added).collect();
        assert_eq!(added[0].new_line, Some(3));
        assert_eq!(added[0].old_line, None);
        let removed = h.lines.iter().find(|l| l.kind == DiffLineKind::Removed).unwrap();
        assert_eq!((removed.old_line, removed.new_line), (Some(3), None));
        let ctx = h.lines.last().unwrap();
        assert_eq!((ctx.kind, ctx.old_line, ctx.new_line), (DiffLineKind::Context, Some(4), Some(5)));
        assert!(added[0].spans.iter().any(|s| s.kind == SyntaxKind::Keyword && s.text == "let"));
        assert_eq!(d.hunks[1].old_start, 20);
        assert_eq!(d.hunks[1].lines.last().unwrap().kind, DiffLineKind::NoNewline);
        assert_eq!(d.note, None);
    }

    #[test]
    fn new_and_binary_files() {
        let d = parse("/r/notes.py", &fixture("added.diff"), false);
        assert_eq!((d.status, d.added, d.removed), (DiffStatus::Added, 2, 0));
        assert_eq!(d.hunks[0].lines[0].new_line, Some(1));
        let b = parse("/r/logo.png", "diff --git a/logo.png b/logo.png\nindex 1..2 100644\nBinary files a/logo.png and b/logo.png differ\n", false);
        assert!(b.binary && b.hunks.is_empty());
        let del = parse("/r/x", "diff --git a/x b/x\ndeleted file mode 100644\n--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n", false);
        assert_eq!((del.status, del.removed), (DiffStatus::Deleted, 1));
    }

    #[test]
    fn notes_and_empty_output() {
        let none = parse("/r/a.rs", "", false);
        assert_eq!(none.status, DiffStatus::Unchanged);
        assert!(none.note.unwrap().starts_with("No uncommitted changes"));
        let gone = parse("/r/a.rs", "donut: not in a git repository\n", false);
        assert_eq!((gone.status, gone.note.as_deref()), (DiffStatus::Unavailable, Some("not in a git repository")));
        let err = parse("/r/a.rs", "fatal: ambiguous argument 'HEAD'\n", false);
        assert_eq!(err.status, DiffStatus::Unavailable);
        let warn = parse("/r/src/main.rs", &format!("warning: CRLF will be replaced\n{}", fixture("modified.diff")), false);
        assert_eq!((warn.status, warn.note.as_deref()), (DiffStatus::Modified, Some("warning: CRLF will be replaced")));
    }

    #[test]
    fn hostile_output_is_bounded() {
        let mut s = String::from("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,1 +1,99999 @@\n");
        for _ in 0..(MAX_LINES + 50) {
            s.push('+');
            s.push_str(&"y".repeat(3000));
            s.push('\n');
        }
        s.push_str("diff --git a/other b/other\n@@ -1 +1 @@\n+not ours\n");
        let d = parse("/r/a", &s, true);
        assert!(d.truncated);
        assert_eq!(d.added as usize, MAX_LINES + 50, "totals still count");
        assert_eq!(d.hunks[0].lines.len(), MAX_LINES);
        let text: String = d.hunks[0].lines[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text.chars().count(), MAX_LINE_CHARS + 1);
        assert!(parse("/r/a", "diff --git a/a b/a\n@@ garbage @@\n+x\n", false).hunks.is_empty());
    }

    #[test]
    fn control_and_bidi_characters_in_file_text_are_made_visible() {
        // Trojan Source: a bidi override makes the line read differently from what it is.
        let d = parse("/r/a.py", "\x1b]0;t\x07warn\ndiff --git a/a.py b/a.py\n@@ -1 +1 @@ x\u{202E}\n+if ok:\u{202E} # \u{2066}\tfoo\x1b[2J\n", false);
        let text: String = d.hunks[0].lines[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "if ok:\\u{202E} # \\u{2066}\tfoo\\u{001B}[2J", "tabs kept, the rest visible");
        assert_eq!(d.hunks[0].header, "@@ -1 +1 @@ x\\u{202E}");
        assert_eq!(parse("/r/a", "\x1b]0;t\x07warn\n", false).note.as_deref(), Some("\\u{001B}]0;t\\u{0007}warn"));
    }

    #[test]
    fn command_quotes_every_untrusted_value() {
        let c = diff_command("/srv/my repo/$(id)/a;b.rs").unwrap();
        assert!(c.starts_with("sh -c '"));
        // Inside the outer quotes the inner quotes become '\'' — the path is never bare.
        assert!(c.contains(r"cd '\''/srv/my repo/$(id)'\''"));
        assert!(c.contains(r"-- '\''a;b.rs'\''"));
        assert!(c.contains("--literal-pathspecs") && c.contains("--no-ext-diff") && c.contains("core.fsmonitor=false"));
        assert_eq!(diff_command("/a/it's.rs"), None);
        assert_eq!(diff_command("/a/b\\c"), None);
        assert_eq!(diff_command("/a/../etc/passwd"), None);
        assert_eq!(diff_command("relative.rs"), None);
        assert_eq!(diff_command("/a/b\nc"), None);
        assert!(diff_command("/top.rs").unwrap().contains(r"cd '\''/'\''"));
    }

    /// Runs the real command through `sh` against a scratch repo (skips if git is missing).
    #[test]
    fn command_runs_against_a_real_repo() {
        use std::process::Command;
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("donut-diff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("re po $x");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git").current_dir(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("a;b.rs"), "fn main() {\n    old();\n}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("a;b.rs"), "fn main() {\n    new();\n}\n").unwrap();
        std::fs::write(repo.join(":(glob)new.py"), "print('hi')\n").unwrap();
        let run = |p: &std::path::Path| {
            let cmd = diff_command(p.to_str().unwrap()).unwrap();
            let out = Command::new("sh").arg("-c").arg(&cmd).output().unwrap();
            parse(p.to_str().unwrap(), &String::from_utf8_lossy(&out.stdout), false)
        };
        let m = run(&repo.join("a;b.rs"));
        assert_eq!((m.status, m.added, m.removed), (DiffStatus::Modified, 1, 1), "{m:?}");
        let n = run(&repo.join(":(glob)new.py"));
        assert_eq!((n.status, n.added), (DiffStatus::Added, 1), "{n:?}");
        let gone = run(&repo.join("missing.rs"));
        assert_eq!((gone.status, gone.note.as_deref()), (DiffStatus::Unavailable, Some("the file is gone")));
        std::fs::write(dir.join("loose.txt"), "x").unwrap();
        assert_eq!(run(&dir.join("loose.txt")).note.as_deref(), Some("not in a git repository"));
        // Committed again: nothing left to show.
        git(&["commit", "-q", "-am", "two"]);
        assert_eq!(run(&repo.join("a;b.rs")).status, DiffStatus::Unchanged);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
