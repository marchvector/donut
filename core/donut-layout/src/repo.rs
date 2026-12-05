//! Git facts for the `repo` layout: which repository a cwd is in, and its branch.
//!
//! Sans IO like the rest of the crate: this module owns the one fixed command the caller runs on
//! the host, what it writes to the command's stdin, and how the output is parsed. Paths never
//! reach a shell: [`GIT_ROOTS_COMMAND`] is a constant, the cwds travel on stdin one per line and
//! the script only ever expands them inside double quotes. Everything coming back is untrusted
//! and checked before use.

/// Most cwds resolved by one run of [`GIT_ROOTS_COMMAND`].
pub const MAX_GIT_DIRS: usize = 256;
/// Most output bytes read from one run (a line is at most ~1.3 KiB, so 256 lines fit easily).
pub const MAX_GIT_OUTPUT: usize = 1 << 20;
/// Exit status of [`GIT_ROOTS_COMMAND`] when git isn't on the host's PATH.
pub const GIT_MISSING_EXIT: u32 = 3;
const MAX_PATH: usize = 1024;
const MAX_BRANCH: usize = 255;

/// The command run (with no PTY) on the host. It reads one absolute directory per line on stdin
/// and prints `<index>\t<git root or empty>\t<branch or empty>` per line, in input order. The
/// branch is the short symbolic ref, or the short commit hash on a detached HEAD.
///
/// It is a fixed string: no input is ever interpolated into it. Inside the single-quoted script
/// the directory is only used as `"$d"`, an argument to `git -C`, so a cwd like `/x/$(rm -rf ~)`
/// is just a directory name. Locks and prompts are off, so it never writes or waits.
pub const GIT_ROOTS_COMMAND: &str = "sh -c 'command -v git >/dev/null 2>&1 || exit 3; \
export GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0 LC_ALL=C; i=0; \
while IFS= read -r d; do \
r=$(git -C \"$d\" rev-parse --show-toplevel 2>/dev/null) || r=; b=; \
if [ -n \"$r\" ]; then b=$(git -C \"$d\" symbolic-ref -q --short HEAD 2>/dev/null || git -C \"$d\" rev-parse -q --short HEAD 2>/dev/null) || b=; fi; \
printf \"%s\\t%s\\t%s\\n\" \"$i\" \"$r\" \"$b\"; i=$((i+1)); \
done'";

/// The repository a cwd is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFact {
    /// Absolute path of the work tree's top level.
    pub root: String,
    /// Branch, or a short commit hash when HEAD is detached; None in a repo with no commits.
    pub branch: Option<String>,
}

/// A cwd from hc, made safe to hand to the host: absolute, bounded, no control characters, no
/// `.`/`..` components, no trailing or doubled slash. None when it can't be trusted as a path.
pub fn normal_dir(cwd: &str) -> Option<String> {
    if !cwd.starts_with('/') || cwd.len() > MAX_PATH || cwd.chars().any(char::is_control) {
        return None;
    }
    let parts: Vec<&str> = cwd.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| *p == "." || *p == "..") {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

/// stdin for [`GIT_ROOTS_COMMAND`]: the dirs (already [`normal_dir`]-checked), one per line.
/// Callers send at most [`MAX_GIT_DIRS`]; any past it are dropped here.
pub fn git_roots_input(dirs: &[String]) -> Vec<u8> {
    let mut v = Vec::new();
    for d in dirs.iter().take(MAX_GIT_DIRS) {
        debug_assert!(normal_dir(d).as_deref() == Some(d.as_str()));
        v.extend_from_slice(d.as_bytes());
        v.push(b'\n');
    }
    v
}

/// Parse [`GIT_ROOTS_COMMAND`]'s output for the `dirs` it was given: `(index into dirs, fact)` for
/// every line that parsed (None: not in a repo). Lines that don't parse, repeat an index or name
/// one out of range are ignored, so a cwd the output doesn't cover stays unresolved. A root that
/// isn't a clean absolute path, or `/` itself, counts as no repo; a bad branch is dropped.
pub fn parse_git_roots(dirs: &[String], out: &[u8]) -> Vec<(usize, Option<RepoFact>)> {
    let n = dirs.len().min(MAX_GIT_DIRS);
    let mut seen = vec![false; n];
    let mut v = Vec::new();
    let out = &out[..out.len().min(MAX_GIT_OUTPUT)];
    for line in out.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else { continue };
        let mut f = line.split('\t');
        let (Some(i), Some(root), Some(branch), None) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        // Canonical decimal only, so `007` or `+7` isn't taken as 7.
        let Some(i) = i.parse::<usize>().ok().filter(|&k| k < n && !seen[k] && k.to_string() == i) else { continue };
        seen[i] = true;
        let fact = normal_dir(root).filter(|r| r != "/" && r == root).map(|root| RepoFact {
            root,
            branch: Some(branch).filter(|b| !b.is_empty() && b.len() <= MAX_BRANCH && b.chars().all(|c| !c.is_control() && crate::printable(c))).map(str::to_owned),
        });
        v.push((i, fact));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cwds_are_checked() {
        assert_eq!(normal_dir("/a//b/c/").as_deref(), Some("/a/b/c"));
        assert_eq!(normal_dir("/").as_deref(), Some("/"));
        assert_eq!(normal_dir("relative"), None);
        assert_eq!(normal_dir("/a/../etc"), None);
        assert_eq!(normal_dir("/a/./b"), None);
        assert_eq!(normal_dir("/a/\0b"), None);
        assert_eq!(normal_dir("/a\nb"), None, "a newline would split the stdin line");
        assert_eq!(normal_dir("/a\tb"), None);
        assert_eq!(normal_dir(&format!("/{}", "x".repeat(2000))), None);
        assert_eq!(normal_dir("/x/$(rm -rf ~)/'q'").as_deref(), Some("/x/$(rm -rf ~)/'q'"), "shell syntax is just a name");
    }

    #[test]
    fn input_is_one_dir_per_line_and_bounded() {
        assert_eq!(git_roots_input(&dirs(&["/a", "/b c"])), b"/a\n/b c\n");
        let many: Vec<String> = (0..300).map(|i| format!("/d{i}")).collect();
        assert_eq!(git_roots_input(&many).iter().filter(|&&b| b == b'\n').count(), MAX_GIT_DIRS);
    }

    #[test]
    fn output_is_parsed_strictly() {
        let d = dirs(&["/src/app/web", "/tmp", "/src/lib", "/x", "/y"]);
        let out = b"motd noise\n0\t/src/app\tmain\n1\t\t\n2\t/src/lib\t\n0\t/evil\tx\n9\t/oob\tx\n3\trelative\tmain\n4\t/\tmain\n";
        let got = parse_git_roots(&d, out);
        assert_eq!(got, vec![
            (0, Some(RepoFact { root: "/src/app".into(), branch: Some("main".into()) })),
            (1, None),
            (2, Some(RepoFact { root: "/src/lib".into(), branch: None })),
            (3, None),
            (4, None),
        ]);
        // Extra fields, padded indexes, control characters in a branch, a root that isn't clean.
        let got = parse_git_roots(&d, b"0\t/a\tb\textra\n01\t/a\tb\n+1\t/a\tb\n2\t/a/../b\tm\n3\t/r\tfeat/\x1b[31mred\n");
        assert_eq!(got, vec![(2, None), (3, Some(RepoFact { root: "/r".into(), branch: None }))]);
        let long = format!("0\t/r\t{}\n", "b".repeat(300));
        assert_eq!(parse_git_roots(&d, long.as_bytes()), vec![(0, Some(RepoFact { root: "/r".into(), branch: None }))]);
    }

    /// Runs the real command through a real `sh` (as the host's login shell would), against real
    /// repositories, with cwds full of shell syntax.
    #[test]
    fn command_against_real_git() {
        let has = |c: &str| std::process::Command::new(c).arg("--version").output().is_ok_and(|o| o.status.success());
        if !has("git") {
            eprintln!("git not installed: skipping");
            return;
        }
        let base = std::env::temp_dir().join(format!("donut-layout-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let base = {
            std::fs::create_dir_all(&base).unwrap();
            base.canonicalize().unwrap() // /var → /private/var on macOS: git reports the real path
        };
        let b = base.to_str().unwrap().to_owned();
        let git = |dir: &str, args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(dir).args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").output().unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        let canary = format!("{b}/canary");
        let app = format!("{b}/app $(touch {canary})");
        let deep = format!("{app}/src/`touch {canary}`; '\"x");
        let detached = format!("{b}/det");
        let empty = format!("{b}/empty");
        let plain = format!("{b}/plain");
        for d in [&deep, &detached, &empty, &plain] {
            std::fs::create_dir_all(d).unwrap();
        }
        git(&app, &["init", "-q", "-b", "feat/x"]);
        git(&detached, &["init", "-q", "-b", "main"]);
        git(&detached, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "c"]);
        git(&detached, &["checkout", "-q", "--detach"]);
        git(&empty, &["init", "-q", "-b", "trunk"]);

        let list = vec![deep.clone(), plain.clone(), detached.clone(), app.clone(), format!("{b}/missing"), empty.clone()];
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg(GIT_ROOTS_COMMAND)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CEILING_DIRECTORIES", &b) // the temp dir may itself sit in a repo
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(&git_roots_input(&list)).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let mut got = parse_git_roots(&list, &out.stdout);
        got.sort_by_key(|(i, _)| *i);
        let fact = |root: &str, branch: Option<&str>| Some(RepoFact { root: root.into(), branch: branch.map(Into::into) });
        assert_eq!(got[0], (0, fact(&app, Some("feat/x"))), "unborn branch still names itself; root is the repo, not the cwd");
        assert_eq!(got[1], (1, None));
        let (i, f) = &got[2];
        let f = f.as_ref().unwrap();
        assert_eq!((*i, f.root.as_str()), (2, detached.as_str()));
        assert!(f.branch.as_deref().is_some_and(|h| h.len() >= 7 && h.chars().all(|c| c.is_ascii_hexdigit())), "detached: short hash, got {:?}", f.branch);
        assert_eq!(got[3], (3, fact(&app, Some("feat/x"))));
        assert_eq!(got[4], (4, None), "a missing dir is no repo");
        assert_eq!(got[5], (5, fact(&empty, Some("trunk"))));
        assert_eq!(got.len(), 6);
        assert!(!std::path::Path::new(&canary).exists(), "a cwd was run as shell code");
        let _ = std::fs::remove_dir_all(&base);
    }
}
