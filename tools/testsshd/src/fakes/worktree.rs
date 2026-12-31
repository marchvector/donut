//! The Files and Changes modules' git (#75): testsshd answers the app's exact worktree command
//! (`donut_ffi::worktree_command()`) by running the real script under `/bin/sh` against the
//! scenario's real repos, with the stdin the app sent. Only folders inside the sandbox are run
//! (resolved, so `..` or a link can't leave it, and never inside a `.git`); any other folder is
//! answered as gone. git reads no user or system config (no signing, hooks or identity of the
//! machine running the tests) and commits as a fixed test identity.
//!
//! A scenario promises what the Changes module shows for a repo with `expect.worktree`:
//!
//! ```json
//! "expect": {"worktree": {"work/app": {"branch": "main", "files": {"src/app.py": "M", "notes/new.md": "A"}, "added": 3, "removed": 1}}}
//! ```

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::scenario::Scenario;

/// Most stdin the fake takes (a folder, a path and a commit message fit easily).
pub const MAX_INPUT: usize = 64 * 1024;

const HEADER: &[u8] = b"donut-git 1\0";

/// Whether `cmd` is the app's worktree command.
pub fn is_command(cmd: &str) -> bool {
    cmd == donut_ffi::worktree_command()
}

/// The folder line of the app's stdin (`op\nfolder\n…`), when it is inside `root`.
fn confined(root: &Path, input: &[u8]) -> bool {
    let mut lines = input.split(|&b| b == b'\n');
    let (Some(_op), Some(folder)) = (lines.next(), lines.next()) else { return false };
    if folder.first() != Some(&b'/') {
        return false;
    }
    match crate::demo::confine(root, folder).and_then(|p| std::fs::canonicalize(p).ok()) {
        Some(p) => p.starts_with(root) && !crate::demo::in_git_dir(&p),
        None => false,
    }
}

/// The worktree command's output for `input` (all of the app's stdin) on a sandbox at `root`.
pub fn answer(root: &Path, input: &[u8]) -> Vec<u8> {
    if input.len() > MAX_INPUT || !confined(root, input) {
        return [HEADER, b"!gone\0"].concat();
    }
    let child = Command::new("/bin/sh")
        .arg("-c")
        .arg(donut_ffi::worktree_command())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // git never looks above the sandbox for a repo: a plain folder in it is "not a repo"
        // even when the temp dir sits inside a checkout (whose files it would otherwise list).
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap_or(root))
        .env("GIT_AUTHOR_NAME", "donut test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "donut test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return [HEADER, b"!nogit\0"].concat() };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    child.wait_with_output().map(|o| o.stdout).unwrap_or_default()
}

/// Check the scenario's `expect.worktree` against the real repos in `root` through the app's
/// own parser.
pub fn check_expect(sc: &Scenario, root: &Path) -> Result<(), String> {
    let Some(want) = sc.expect.get("worktree") else { return Ok(()) };
    let want = want.as_object().ok_or("expect.worktree: an object")?;
    for (path, w) in want {
        let folder = root.join(path);
        let folder = folder.to_str().ok_or("a UTF-8 sandbox")?;
        let s = donut_ffi::parse_status(folder, &answer(root, format!("status\n{folder}\n").as_bytes()), false);
        if let Some(p) = &s.problem {
            return Err(format!("{}: worktree {path}: {p}", sc.name));
        }
        if let Some(b) = w.get("branch").and_then(|b| b.as_str()) {
            if s.branch != b {
                return Err(format!("{}: worktree {path}: branch {:?}, expected {b}", sc.name, s.branch));
            }
        }
        if let Some(files) = w.get("files").and_then(|f| f.as_object()) {
            let mut got: Vec<(String, String)> = s.files.iter().map(|f| (f.path.clone(), f.kind.letter().to_owned())).collect();
            let mut exp: Vec<(String, String)> = files.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_owned())).collect();
            got.sort();
            exp.sort();
            if got != exp {
                return Err(format!("{}: worktree {path}: files {got:?}, expected {exp:?}", sc.name));
            }
        }
        for (k, n) in [("added", s.added), ("removed", s.removed)] {
            if let Some(e) = w.get(k).and_then(|v| v.as_u64()) {
                if u64::from(n) != e {
                    return Err(format!("{}: worktree {path}: {k} {n}, expected {e}", sc.name));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("donut-fake-worktree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("inside")).unwrap();
        std::fs::canonicalize(d).unwrap()
    }

    #[test]
    fn folders_outside_the_sandbox_are_gone() {
        let root = sandbox("outside");
        // A real repo inside, so its .git exists and would answer if it were let through.
        let git = Command::new("git").args(["init", "-q"]).arg(root.join("inside")).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(git.status.success());
        for folder in ["/etc", "/", "relative", &format!("{}/../", root.display()), &format!("{}/inside/.git", root.display()), &format!("{}/inside/.git/refs", root.display())] {
            let out = answer(&root, format!("status\n{folder}\n").as_bytes());
            assert_eq!(out, [HEADER, b"!gone\0"].concat(), "{folder}");
        }
        assert_eq!(answer(&root, &vec![b'x'; MAX_INPUT + 1]), [HEADER, b"!gone\0"].concat(), "oversized input");
        let inside = root.join("inside");
        let out = answer(&root, format!("status\n{}\n", inside.display()).as_bytes());
        let s = donut_ffi::parse_status(inside.to_str().unwrap(), &out, false);
        assert_eq!(s.root.as_deref(), inside.to_str(), "inside: the real script ran: {:?}", String::from_utf8_lossy(&out));
        let _ = std::fs::remove_dir_all(root);
    }
}
