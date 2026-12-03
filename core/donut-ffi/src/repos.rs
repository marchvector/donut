//! Git roots and branches for the `repo` layout, resolved on the host with one bounded exec of
//! `donut_layout::GIT_ROOTS_COMMAND` (a fixed command: the cwds go over its stdin, never into a
//! shell string) and cached per cwd for this hub.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use donut_layout::{normal_dir, RepoFact, MAX_GIT_DIRS, MAX_GIT_OUTPUT};
use donut_ssh::{PtyEvent, Session};

use crate::DonutError;

/// How long a resolved cwd is trusted: roots rarely change, branches do.
const TTL: Duration = Duration::from_secs(60);
/// Most cwds remembered (the cache is dropped when it would grow past this).
const MAX_CACHE: usize = 1024;
/// The whole exec, from opening the channel to its last byte; what came back by then is kept.
const TIMEOUT: Duration = Duration::from_secs(10);

/// cwd (normalised) → what the host said, and when.
#[derive(Default)]
pub(crate) struct RepoCache {
    map: Mutex<BTreeMap<String, (Option<RepoFact>, Instant)>>,
}

impl RepoCache {
    /// The normalised dirs of `cwds` that need asking (unknown or stale), at most
    /// `MAX_GIT_DIRS`; the rest wait for the next render. cwds that aren't clean absolute
    /// paths are never asked about (they group under Other).
    pub(crate) fn todo(&self, cwds: &[String], now: Instant) -> Vec<String> {
        let map = self.map.lock().unwrap();
        let mut v: Vec<String> = cwds
            .iter()
            .filter_map(|c| normal_dir(c))
            .filter(|d| map.get(d).is_none_or(|(_, at)| now.saturating_duration_since(*at) >= TTL))
            .collect();
        v.sort();
        v.dedup();
        v.truncate(MAX_GIT_DIRS);
        v
    }

    /// Remember what one exec said about `dirs` (indexes into it).
    pub(crate) fn store(&self, dirs: &[String], found: Vec<(usize, Option<RepoFact>)>, now: Instant) {
        let mut map = self.map.lock().unwrap();
        if map.len() + found.len() > MAX_CACHE {
            map.clear();
        }
        for (i, fact) in found {
            if let Some(d) = dirs.get(i) {
                map.insert(d.clone(), (fact, now));
            }
        }
    }

    /// `Context::repos` and `Context::branches` for `cwds` (keyed by the raw cwd, as the table
    /// has it). Stale entries still answer until they are refreshed.
    pub(crate) fn context(&self, cwds: &[String]) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let map = self.map.lock().unwrap();
        let (mut repos, mut branches) = (BTreeMap::new(), BTreeMap::new());
        for c in cwds {
            let Some((Some(fact), _)) = normal_dir(c).and_then(|d| map.get(&d)) else { continue };
            repos.insert(c.clone(), fact.root.clone());
            if let Some(b) = &fact.branch {
                branches.insert(c.clone(), b.clone());
            }
        }
        (repos, branches)
    }
}

/// Run `GIT_ROOTS_COMMAND` once for `dirs` (already from `RepoCache::todo`). Output past
/// `MAX_GIT_OUTPUT` or `TIMEOUT` is cut off: cwds it didn't cover stay unresolved.
pub(crate) async fn resolve(session: &Session, dirs: &[String]) -> Result<Vec<(usize, Option<RepoFact>)>, DonutError> {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let timed_out = || DonutError::Network { message: "git lookup timed out".into() };
    let pty = tokio::time::timeout_at(deadline, session.open_stream(donut_layout::GIT_ROOTS_COMMAND)).await.map_err(|_| timed_out())??;
    pty.write(donut_layout::git_roots_input(dirs))?;
    pty.eof()?;
    let (mut out, mut exit) = (Vec::new(), None);
    loop {
        match tokio::time::timeout_at(deadline, pty.recv()).await {
            Err(_) => break,
            Ok(PtyEvent::Data(d)) => {
                out.extend_from_slice(&d);
                if out.len() >= MAX_GIT_OUTPUT {
                    break;
                }
            }
            Ok(PtyEvent::Exit(code)) => exit = Some(code),
            Ok(PtyEvent::Closed) => break,
        }
    }
    drop(pty); // closes the channel if the host is still going
    if exit == Some(donut_layout::GIT_MISSING_EXIT) {
        return Err(DonutError::Network { message: "git isn't installed on this host".into() });
    }
    Ok(donut_layout::parse_git_roots(dirs, &out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn cached_per_cwd_with_ttl() {
        let c = RepoCache::default();
        let t0 = Instant::now();
        let cwds = s(&["/src/app/web/", "/src/app/web", "/tmp", "rel", "/a/../b", "/src/lib"]);
        let todo = c.todo(&cwds, t0);
        assert_eq!(todo, s(&["/src/app/web", "/src/lib", "/tmp"]), "normalised, deduped, unsafe cwds never asked");
        // The host answered two of three (the output was cut short): /tmp stays to do.
        c.store(&todo, vec![(0, Some(RepoFact { root: "/src/app".into(), branch: Some("main".into()) })), (1, None)], t0);
        assert_eq!(c.todo(&cwds, t0 + Duration::from_secs(1)), s(&["/tmp"]));
        let (repos, branches) = c.context(&cwds);
        assert_eq!(repos.get("/src/app/web/").map(String::as_str), Some("/src/app"), "keyed by the raw cwd");
        assert_eq!(repos.get("/src/app/web").map(String::as_str), Some("/src/app"));
        assert_eq!(branches.get("/src/app/web").map(String::as_str), Some("main"));
        assert!(!repos.contains_key("/src/lib") && !repos.contains_key("rel"));
        // After the TTL everything is asked again (branches move), but stale facts still answer.
        assert_eq!(c.todo(&cwds, t0 + TTL), s(&["/src/app/web", "/src/lib", "/tmp"]));
        assert_eq!(c.context(&cwds).0.len(), 2);
    }

    #[test]
    fn bounded() {
        let c = RepoCache::default();
        let now = Instant::now();
        let many: Vec<String> = (0..MAX_CACHE + 10).map(|i| format!("/d/{i:05}")).collect();
        assert_eq!(c.todo(&many, now).len(), MAX_GIT_DIRS);
        for chunk in many.chunks(MAX_GIT_DIRS) {
            let dirs = chunk.to_vec();
            c.store(&dirs, (0..dirs.len()).map(|i| (i, None)).collect(), now);
        }
        assert!(c.map.lock().unwrap().len() <= MAX_CACHE);
        // Out-of-range indexes from the parser can't happen, but are ignored anyway.
        c.store(&s(&["/x"]), vec![(5, None)], now);
        assert!(!c.map.lock().unwrap().contains_key("/x"));
    }
}
