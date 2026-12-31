//! A space's git info (repo, branch, ahead/behind), as nest-side's space rows show it, for the
//! folder its first terminal is in.
//!
//! One exec answers every folder of a machine: a fixed script, `sh -c '<script>' sh <dir>…`, with
//! the folders as positional arguments, each single-quoted ([`quote`]) after [`normal_dir`]
//! accepted it, so no folder can reach the shell as code. On another machine the same argv goes
//! through hc `machine.exec` (no shell line at all). The output is untrusted: bounded, parsed
//! strictly, its text cleaned.

use crate::doc::MAX_NAME;

/// Folders asked about in one exec.
pub const MAX_GIT_DIRS: usize = 64;
/// Bytes of output read.
pub const MAX_GIT_OUTPUT: usize = 256 * 1024;
/// Bytes of one folder.
pub const MAX_DIR: usize = 1024;
/// How long one exec may take, in ms.
pub const GIT_TIMEOUT_MS: u64 = 10_000;

/// The script: for each folder argument, `g<TAB>i<TAB>common<TAB>top<TAB>branch<TAB>ahead<TAB>behind`
/// for a repo, `n<TAB>i` for anything else (i counts from 1). Ref-only reads: no worktree scan.
/// Tabs and newlines in paths are turned into spaces, so one folder is one line. No single quote
/// inside (it is run as `sh -c '<script>'`).
pub const GIT_SCRIPT: &str = concat!(
    r#"PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"; i=0; "#,
    r#"for d in "$@"; do i=$((i+1)); "#,
    r#"if cd "$d" 2>/dev/null && top=$(git rev-parse --show-toplevel 2>/dev/null </dev/null) && "#,
    r#"common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null </dev/null || git rev-parse --git-common-dir 2>/dev/null </dev/null); then "#,
    r#"b=$(git symbolic-ref -q --short HEAD 2>/dev/null </dev/null) || b=; "#,
    r#"c=$(git rev-list --left-right --count "HEAD...@{upstream}" 2>/dev/null </dev/null) || c="0 0"; "#,
    r#"printf "g\t%s\t%s\t%s\t%s\t%s\n" "$i" "$(printf %s "$common" | tr "\t\n\r" "   ")" "$(printf %s "$top" | tr "\t\n\r" "   ")" "$(printf %s "$b" | tr "\t\n\r" "   ")" "$(printf %s "$c" | tr "\t\n\r" "   ")"; "#,
    r#"else printf "n\t%s\n" "$i"; fi; cd /; done"#
);

/// A folder that may be asked about: absolute, printable, bounded, no `.`/`..` parts; normalised.
pub fn normal_dir(d: &str) -> Option<String> {
    if !d.starts_with('/') || d.len() > MAX_DIR || d.chars().any(|c| c.is_control()) {
        return None;
    }
    let parts: Vec<&str> = d.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| *p == "." || *p == "..") {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

/// `s` as one single-quoted shell word.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The argv for `dirs` (already [`normal_dir`]): `sh -c <script> sh <dir>…`.
pub fn git_argv(dirs: &[String]) -> Vec<String> {
    let mut v = vec!["sh".to_owned(), "-c".to_owned(), GIT_SCRIPT.to_owned(), "sh".to_owned()];
    v.extend(dirs.iter().take(MAX_GIT_DIRS).cloned());
    v
}

/// The SSH exec command for `dirs` (already [`normal_dir`]): the argv, every word quoted.
pub fn git_command(dirs: &[String]) -> String {
    git_argv(dirs).iter().map(|w| if w == "sh" || w == "-c" { w.clone() } else { quote(w) }).collect::<Vec<_>>().join(" ")
}

/// The words of a command [`git_command`] built (for the dev server's fake); None for anything
/// else.
pub fn git_command_dirs(cmd: &str) -> Option<Vec<String>> {
    let rest = cmd.strip_prefix(&format!("sh -c {} sh", quote(GIT_SCRIPT)))?;
    let mut out = Vec::new();
    let mut chars = rest.chars().peekable();
    loop {
        match chars.next() {
            None => return Some(out),
            Some(' ') => {}
            _ => return None,
        }
        if chars.next() != Some('\'') {
            return None;
        }
        let mut w = String::new();
        loop {
            match chars.next()? {
                '\'' => {
                    // `'\''` is an escaped quote; anything else ends the word.
                    if chars.peek() == Some(&'\\') {
                        chars.next();
                        if chars.next() != Some('\'') || chars.next() != Some('\'') {
                            return None;
                        }
                        w.push('\'');
                    } else {
                        break;
                    }
                }
                c => w.push(c),
            }
        }
        out.push(w);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GitInfo {
    /// The repo's name (its folder, or a bare repo's).
    pub repo: String,
    /// None when HEAD is detached.
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// A linked worktree (not the repo's own checkout).
    pub linked: bool,
}

/// What one exec said: index into the asked dirs → Some(info) for a repo, None for not one.
pub fn parse_git(out: &[u8], asked: usize) -> Vec<(usize, Option<GitInfo>)> {
    let out = &out[..out.len().min(MAX_GIT_OUTPUT)];
    let text = String::from_utf8_lossy(out);
    let mut v = Vec::new();
    for line in text.lines() {
        if v.len() >= asked {
            break;
        }
        let f: Vec<&str> = line.split('\t').collect();
        let index = |s: &str| s.parse::<usize>().ok().filter(|i| (1..=asked).contains(i)).map(|i| i - 1);
        match f.as_slice() {
            ["n", i] => {
                if let Some(i) = index(i) {
                    v.push((i, None));
                }
            }
            ["g", i, common, top, branch, counts] => {
                let Some(i) = index(i) else { continue };
                let mut n = counts.split_whitespace().map(|c| c.parse::<u32>().ok().filter(|c| *c <= 1_000_000));
                let (ahead, behind) = match (n.next(), n.next(), n.next()) {
                    (Some(Some(a)), Some(Some(b)), None) => (a, b),
                    _ => (0, 0),
                };
                let Some(repo) = repo_name(common, top) else { continue };
                let branch = donut_hc::shown(branch, MAX_NAME);
                v.push((i, Some(GitInfo {
                    repo,
                    branch: (!branch.trim().is_empty()).then(|| branch.trim().to_owned()),
                    ahead,
                    behind,
                    linked: common.starts_with('/') && *common != format!("{top}/.git"),
                })));
            }
            _ => {}
        }
    }
    v
}

fn base(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// A repo's name from its git folder: the folder holding `.git`, a bare repo's own name, or the
/// folder holding a hidden bare repo (`<project>/.bare`). A relative common dir (an older git)
/// names the repo by its top folder.
fn repo_name(common: &str, top: &str) -> Option<String> {
    let name = if !common.starts_with('/') {
        base(top).to_owned()
    } else if let Some(parent) = common.strip_suffix("/.git") {
        base(parent).to_owned()
    } else if base(common) == ".bare" {
        base(&common[..common.len() - "/.bare".len()]).to_owned()
    } else {
        base(common).trim_end_matches(".git").to_owned()
    };
    let name = donut_hc::shown(&name, MAX_NAME);
    (!name.is_empty()).then_some(name)
}

/// What a space row says after its name (nest-side's git tail): the repo and branch only where
/// unusual (not already the space's name; not main or master), "repo · branch".
pub fn tail(g: &GitInfo, space_name: &str) -> Option<String> {
    let name = space_name.to_lowercase();
    let same = |s: &str| s.to_lowercase() == name;
    let branch = g.branch.as_deref().unwrap_or("detached");
    let branch = if same(branch) || branch == "main" || branch == "master" { "" } else { branch };
    let repo = if same(&g.repo) { "" } else { g.repo.as_str() };
    let s = [repo, branch].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_has_no_single_quote() {
        assert!(!GIT_SCRIPT.contains('\''));
    }

    #[test]
    fn hostile_folders_stay_one_word() {
        let dirs = vec!["/src/it's here".to_owned(), "/a/$(id)".to_owned(), "/b/`x` ; rm -rf ~".to_owned()];
        let cmd = git_command(&dirs);
        assert_eq!(git_command_dirs(&cmd).unwrap(), dirs);
        assert!(git_command_dirs("sh -c 'evil' sh '/x'").is_none());
        assert!(git_command_dirs(&format!("{cmd}; id")).is_none());
        assert_eq!(normal_dir("/a//b/"), Some("/a/b".into()));
        for bad in ["a/b", "/a/../b", "/a/./b", "/a\nb", "/a\u{0}"] {
            assert_eq!(normal_dir(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parses_strictly() {
        let out = b"g\t1\t/src/api/.git\t/src/api\tspike\t2 1\nn\t2\ng\t3\t/src/wt/.bare\t/src/wt/feature\tfeature\t0 0\ng\t9\t/x/.git\t/x\tmain\t0 0\ngarbage\ng\t4\t.git\t/src/old\t\t5 zz\n";
        let v = parse_git(out, 4);
        assert_eq!(v.len(), 4, "{v:?}");
        let api = v[0].1.as_ref().unwrap();
        assert_eq!((api.repo.as_str(), api.branch.as_deref(), api.ahead, api.behind, api.linked), ("api", Some("spike"), 2, 1, false));
        assert_eq!(v[1], (1, None));
        let wt = v[2].1.as_ref().unwrap();
        assert_eq!((wt.repo.as_str(), wt.linked), ("wt", true), "{wt:?}");
        let v = parse_git(b"g\t1\t.git\t/src/old\t\t5 zz\n", 1);
        let old = v[0].1.as_ref().unwrap();
        assert_eq!((old.repo.as_str(), old.branch.as_deref(), old.ahead), ("old", None, 0), "detached, bad counts read as 0");
        let v = parse_git("g\t1\t/r/e\u{202e}vil/.git\t/r/x\tb\u{1b}[2J\t0 0\n".as_bytes(), 1);
        let g = v[0].1.as_ref().unwrap();
        assert_eq!((g.repo.as_str(), g.branch.as_deref()), ("evil", Some("b[2J")));
    }

    #[test]
    fn the_tail_says_only_what_is_unusual() {
        let g = |repo: &str, branch: Option<&str>| GitInfo { repo: repo.into(), branch: branch.map(Into::into), ahead: 0, behind: 0, linked: false };
        assert_eq!(tail(&g("herdr", Some("spike")), "api"), Some("herdr · spike".into()));
        assert_eq!(tail(&g("api", Some("main")), "api"), None);
        assert_eq!(tail(&g("api", Some("spike")), "Spike"), Some("api".into()));
        assert_eq!(tail(&g("api", None), "api"), Some("detached".into()));
    }

    #[test]
    fn the_script_runs_against_a_real_repo() {
        let root = std::env::temp_dir().join(format!("donut-herdr-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("acme");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(&repo).args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .status().unwrap().success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "spike"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let dirs = vec![repo.to_str().unwrap().to_owned(), plain.to_str().unwrap().to_owned(), "/no/such/dir".to_owned()];
        let argv = git_argv(&dirs);
        let out = std::process::Command::new(&argv[0]).args(&argv[1..]).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        let v = parse_git(&out.stdout, dirs.len());
        assert_eq!(v.len(), 3, "{}", String::from_utf8_lossy(&out.stdout));
        let g = v[0].1.as_ref().unwrap();
        assert_eq!((g.repo.as_str(), g.branch.as_deref()), ("acme", Some("spike")));
        assert_eq!((v[1].1.clone(), v[2].1.clone()), (None, None));
        // The quoted command runs the same under a real shell.
        let out = std::process::Command::new("sh").arg("-c").arg(git_command(&dirs)).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert_eq!(parse_git(&out.stdout, dirs.len()).len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }
}
