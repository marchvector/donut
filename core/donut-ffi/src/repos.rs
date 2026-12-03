//! Git roots and branches for the `repo` layout, resolved on the host with one bounded exec of
//! `donut_layout::GIT_ROOTS_COMMAND` (a fixed command: the cwds go over its stdin, never into a
//! shell string) and cached per cwd for this hub.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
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
/// A cwd git stalled on (a dead network mount, a huge repo) isn't asked about again for this
/// long, so later renders neither block on it nor pile hung processes up on the host.
const STALL_BACKOFF: Duration = Duration::from_secs(300);
/// Dirs of a run that failed outright (no channel, no git) wait this long before the next try.
const RETRY_AFTER: Duration = Duration::from_secs(15);

/// cwd (normalised) → what the host said, and when; plus the dirs not to ask about yet.
#[derive(Default)]
pub(crate) struct RepoCache {
    map: Mutex<BTreeMap<String, (Option<RepoFact>, Instant)>>,
    /// dir → don't ask before this.
    skip: Mutex<BTreeMap<String, Instant>>,
    /// A lookup is running for this hub (renders don't start a second exec meanwhile).
    busy: AtomicBool,
}

/// Holds `RepoCache::busy` until dropped (also when the render future is cancelled).
pub(crate) struct Lookup<'a>(&'a AtomicBool);

impl Drop for Lookup<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What one run of `GIT_ROOTS_COMMAND` said, and whether it ran out of time.
pub(crate) struct Resolved {
    pub(crate) found: Vec<(usize, Option<RepoFact>)>,
    pub(crate) timed_out: bool,
}

impl RepoCache {
    /// The normalised dirs of `cwds` that need asking (unknown or stale), at most
    /// `MAX_GIT_DIRS`; the rest wait for the next render. cwds that aren't clean absolute
    /// paths are never asked about (they group under Other).
    pub(crate) fn todo(&self, cwds: &[String], now: Instant) -> Vec<String> {
        let map = self.map.lock().unwrap();
        let skip = self.skip.lock().unwrap();
        let mut v: Vec<String> = cwds
            .iter()
            .filter_map(|c| normal_dir(c))
            .filter(|d| map.get(d).is_none_or(|(_, at)| now.saturating_duration_since(*at) >= TTL))
            .filter(|d| skip.get(d).is_none_or(|until| now >= *until))
            .collect();
        v.sort();
        v.dedup();
        v.truncate(MAX_GIT_DIRS);
        v
    }

    /// Start a lookup, unless one is already running for this hub.
    pub(crate) fn begin(&self) -> Option<Lookup<'_>> {
        self.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Lookup(&self.busy))
    }

    /// Remember what one exec said about `dirs` (indexes into it). The host answers in order, so
    /// when the run timed out the first dir it didn't answer is the one git stalled on: that one
    /// is skipped for `STALL_BACKOFF`, and the dirs after it are asked next render without it.
    pub(crate) fn store(&self, dirs: &[String], r: Resolved, now: Instant) {
        let mut answered = vec![false; dirs.len()];
        {
            let mut map = self.map.lock().unwrap();
            if map.len() + r.found.len() > MAX_CACHE {
                map.clear();
            }
            for (i, fact) in r.found {
                if let Some(d) = dirs.get(i) {
                    map.insert(d.clone(), (fact, now));
                    answered[i] = true;
                }
            }
        }
        let mut skip = self.skip.lock().unwrap();
        for (d, _) in dirs.iter().zip(&answered).filter(|(_, a)| **a) {
            skip.remove(d);
        }
        if r.timed_out {
            if let Some((d, _)) = dirs.iter().zip(&answered).find(|(_, a)| !**a) {
                hold(&mut skip, d, now + STALL_BACKOFF);
            }
        }
    }

    /// A run for `dirs` failed outright: don't ask about them again for `RETRY_AFTER`.
    pub(crate) fn failed(&self, dirs: &[String], now: Instant) {
        let mut skip = self.skip.lock().unwrap();
        for d in dirs {
            hold(&mut skip, d, now + RETRY_AFTER);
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

/// Don't ask about `dir` before `until` (bounded like the cache: cleared when it would overflow).
fn hold(skip: &mut BTreeMap<String, Instant>, dir: &str, until: Instant) {
    if skip.len() >= MAX_CACHE && !skip.contains_key(dir) {
        skip.clear();
    }
    skip.insert(dir.to_owned(), until);
}

/// Run `GIT_ROOTS_COMMAND` once for `dirs` (already from `RepoCache::todo`). Output past
/// `MAX_GIT_OUTPUT` or `TIMEOUT` is cut off: cwds it didn't cover stay unresolved.
pub(crate) async fn resolve(session: &Session, dirs: &[String]) -> Result<Resolved, DonutError> {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let timed_out = || DonutError::Network { message: "git lookup timed out".into() };
    let pty = tokio::time::timeout_at(deadline, session.open_stream(donut_layout::GIT_ROOTS_COMMAND)).await.map_err(|_| timed_out())??;
    pty.write(donut_layout::git_roots_input(dirs))?;
    pty.eof()?;
    let (mut out, mut exit, mut timed_out) = (Vec::new(), None, false);
    loop {
        match tokio::time::timeout_at(deadline, pty.recv()).await {
            Err(_) => {
                timed_out = true;
                break;
            }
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
    Ok(Resolved { found: donut_layout::parse_git_roots(dirs, &out), timed_out })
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
        c.store(&todo, done(vec![(0, Some(RepoFact { root: "/src/app".into(), branch: Some("main".into()) })), (1, None)]), t0);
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
            c.store(&dirs, done((0..dirs.len()).map(|i| (i, None)).collect()), now);
        }
        assert!(c.map.lock().unwrap().len() <= MAX_CACHE);
        // Out-of-range indexes from the parser can't happen, but are ignored anyway.
        c.store(&s(&["/x"]), done(vec![(5, None)]), now);
        assert!(!c.map.lock().unwrap().contains_key("/x"));
        for i in 0..MAX_CACHE + 10 {
            c.failed(&[format!("/f/{i}")], now);
        }
        assert!(c.skip.lock().unwrap().len() <= MAX_CACHE);
    }

    #[test]
    fn a_stalled_dir_is_skipped_and_the_rest_get_their_turn() {
        let c = RepoCache::default();
        let t0 = Instant::now();
        let cwds = s(&["/a", "/b/nfs", "/c", "/d"]);
        let todo = c.todo(&cwds, t0);
        // git answered /a, then hung on /b/nfs until the timeout: /c and /d never came back.
        c.store(&todo, Resolved { found: vec![(0, None)], timed_out: true }, t0);
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(c.todo(&cwds, t1), s(&["/c", "/d"]), "the hung dir is held back, the ones after it are asked");
        c.store(&s(&["/c", "/d"]), done(vec![(0, None), (1, None)]), t1);
        assert!(c.todo(&cwds, t0 + Duration::from_secs(2)).is_empty(), "nothing re-execs while /b/nfs backs off");
        assert!(c.todo(&cwds, t0 + STALL_BACKOFF).contains(&"/b/nfs".to_string()), "tried again after the backoff");
        c.store(&s(&["/b/nfs"]), done(vec![(0, None)]), t0 + STALL_BACKOFF);
        assert!(c.skip.lock().unwrap().is_empty(), "an answer clears the hold");
        // Cut short by size, not time: nothing is held, the rest are simply asked next render.
        let c = RepoCache::default();
        c.store(&todo, Resolved { found: vec![(0, None)], timed_out: false }, t0);
        assert_eq!(c.todo(&cwds, t1), s(&["/b/nfs", "/c", "/d"]));
    }

    #[test]
    fn failed_runs_wait_and_lookups_dont_overlap() {
        let c = RepoCache::default();
        let t0 = Instant::now();
        let cwds = s(&["/a", "/b"]);
        c.failed(&c.todo(&cwds, t0), t0);
        assert!(c.todo(&cwds, t0 + Duration::from_secs(1)).is_empty());
        assert_eq!(c.todo(&cwds, t0 + RETRY_AFTER), cwds);
        let first = c.begin().expect("free");
        assert!(c.begin().is_none(), "a second render doesn't exec while one is in flight");
        drop(first);
        assert!(c.begin().is_some(), "released on drop");
    }

    fn done(found: Vec<(usize, Option<RepoFact>)>) -> Resolved {
        Resolved { found, timed_out: false }
    }
}
