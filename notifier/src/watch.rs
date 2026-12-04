//! Turns the hc event stream into "this agent just became blocked" moments.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use donut_hc::{Applied, HcTerminal, Message, Table};

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub address: String,
    pub name: String,
    /// permission, question or auth.
    pub kind: Option<String>,
    /// How many agents are blocked right now (the badge).
    pub blocked_now: u32,
}

/// hc's event stream had a gap: resubscribe for a fresh snapshot.
#[derive(Debug, PartialEq)]
pub struct Resubscribe;

pub struct Watcher {
    pub table: Table,
    blocked: HashSet<String>,
    last_push: HashMap<String, Instant>,
    quiet: Duration,
    /// The first snapshot only records state: no pushes for agents already blocked at start.
    primed: bool,
}

impl Watcher {
    pub fn new(quiet: Duration) -> Watcher {
        Watcher { table: Table::default(), blocked: HashSet::new(), last_push: HashMap::new(), quiet, primed: false }
    }

    /// A reconnect re-subscribes: the next snapshot is diffed against what we knew, so a blocked
    /// transition that happened during the gap still alerts.
    pub fn resubscribing(&mut self) {
        self.table = Table::default();
    }

    /// Apply one message; returns alerts for agents that newly became blocked. `Err` asks the
    /// caller to resubscribe (gap in the stream).
    pub fn apply(&mut self, msg: &Message, now: Instant) -> Result<Vec<Alert>, Resubscribe> {
        let changed = match msg {
            Message::Response { result, .. } if result.get("terminals").is_some() => {
                let terminals = result["terminals"].as_array().cloned().unwrap_or_default();
                self.table.snapshot(result.get("seq").and_then(|s| s.as_u64()).unwrap_or(0), &terminals);
                true
            }
            m => match self.table.apply(m) {
                Applied::Changed => true,
                Applied::Unchanged => false,
                Applied::NeedsSnapshot => return Err(Resubscribe),
            },
        };
        if !changed {
            return Ok(vec![]);
        }
        let now_blocked: HashSet<String> =
            self.table.agents().into_iter().filter(|t| t.is_blocked()).map(|t| t.address.clone()).collect();
        let mut alerts = vec![];
        if self.primed {
            for addr in now_blocked.difference(&self.blocked) {
                if self.last_push.get(addr).is_some_and(|t| now.duration_since(*t) < self.quiet) {
                    continue;
                }
                let t: &HcTerminal = &self.table.terminals[addr];
                self.last_push.insert(addr.clone(), now);
                alerts.push(Alert {
                    address: addr.clone(),
                    name: alert_name(t),
                    kind: t.status.as_ref().and_then(|s| s.kind.clone()),
                    blocked_now: now_blocked.len() as u32,
                });
            }
        }
        self.primed = true;
        self.blocked = now_blocked;
        alerts.sort_by(|a, b| a.address.cmp(&b.address));
        Ok(alerts)
    }
}

/// What the lock screen calls an agent: its hc name, else its folder, else its address. Never the
/// terminal title, which whatever runs in the terminal can set to anything.
fn alert_name(t: &HcTerminal) -> String {
    let raw = t
        .name
        .clone()
        .or_else(|| t.cwd.as_deref().and_then(|c| c.rsplit('/').find(|p| !p.is_empty())).map(str::to_owned))
        .unwrap_or_else(|| t.address.clone());
    raw.chars().filter(|c| !c.is_control()).take(60).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use donut_hc::parse_line;

    fn ev(seq: u64, t: &str, state: &str) -> Message {
        parse_line(&format!(
            r#"{{"jsonrpc":"2.0","method":"event","params":{{"seq":{seq},"terminal":"{t}","type":"status","data":{{"status":{{"app":"claude","state":"{state}","kind":"question"}}}}}}}}"#
        ))
        .unwrap()
    }

    fn snapshot() -> Message {
        parse_line(r#"{"id":2,"jsonrpc":"2.0","result":{"seq":10,"terminals":[
            {"address":"t1","name":"web-lead","state":"live","status":{"app":"claude","state":"working"}},
            {"address":"t2","name":"ops","state":"live","status":{"app":"claude","state":"blocked","kind":"permission"}},
            {"address":"t3","name":"zsh","state":"live","status":null}]}}"#.replace('\n', "").as_str()).unwrap()
    }

    #[test]
    fn pushes_only_on_transition_into_blocked() {
        let t0 = Instant::now();
        let mut w = Watcher::new(Duration::from_secs(60));
        assert_eq!(w.apply(&snapshot(), t0).unwrap(), vec![], "already-blocked t2 at start is not news");
        let a = w.apply(&ev(11, "t1", "blocked"), t0).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].address.as_str(), a[0].name.as_str(), a[0].kind.as_deref(), a[0].blocked_now), ("t1", "web-lead", Some("question"), 2));
        assert_eq!(w.apply(&ev(12, "t1", "blocked"), t0).unwrap(), vec![], "still blocked: no repeat");
    }

    #[test]
    fn titles_never_reach_the_lock_screen_and_gaps_keep_state() {
        let t0 = Instant::now();
        let mut w = Watcher::new(Duration::from_secs(60));
        let snap = parse_line(r#"{"id":2,"jsonrpc":"2.0","result":{"seq":1,"terminals":[{"address":"t9","title":"Your bank: enter PIN","cwd":"/home/u/proj","state":"live","status":{"app":"claude","state":"working"}}]}}"#).unwrap();
        w.apply(&snap, t0).unwrap();
        // Gap: resubscribe, and the fresh snapshot shows t9 blocked -> still alerts.
        w.resubscribing();
        let snap2 = parse_line(r#"{"id":2,"jsonrpc":"2.0","result":{"seq":50,"terminals":[{"address":"t9","title":"Your bank: enter PIN","cwd":"/home/u/proj","state":"live","status":{"app":"claude","state":"blocked"}}]}}"#).unwrap();
        let a = w.apply(&snap2, t0).unwrap();
        assert_eq!(a.len(), 1, "transition during the gap is not lost");
        assert_eq!(a[0].name, "proj", "folder, not the terminal title");
    }

    #[test]
    fn quiet_period_and_gaps() {
        let t0 = Instant::now();
        let mut w = Watcher::new(Duration::from_secs(60));
        w.apply(&snapshot(), t0).unwrap();
        assert_eq!(w.apply(&ev(11, "t1", "blocked"), t0).unwrap().len(), 1);
        w.apply(&ev(12, "t1", "working"), t0).unwrap();
        assert!(w.apply(&ev(13, "t1", "blocked"), t0 + Duration::from_secs(5)).unwrap().is_empty(), "flapping is quieted");
        w.apply(&ev(14, "t1", "working"), t0).unwrap();
        assert_eq!(w.apply(&ev(15, "t1", "blocked"), t0 + Duration::from_secs(61)).unwrap().len(), 1);
        assert!(w.apply(&ev(99, "t1", "working"), t0).is_err(), "a seq gap asks for a resubscribe");
    }

    /// The quiet period outlives a reconnect: an agent pushed for, then seen blocked again in
    /// the snapshot after a gap's re-subscribe inside 60 s, gets no second push.
    #[test]
    fn quiet_period_outlives_a_resubscribe() {
        let t0 = Instant::now();
        let mut w = Watcher::new(Duration::from_secs(60));
        w.apply(&snapshot(), t0).unwrap();
        assert_eq!(w.apply(&ev(11, "t1", "blocked"), t0).unwrap().len(), 1);
        w.apply(&ev(12, "t1", "working"), t0 + Duration::from_secs(2)).unwrap();
        assert!(w.apply(&ev(20, "t1", "working"), t0 + Duration::from_secs(3)).is_err(), "a gap");
        w.resubscribing();
        let again = parse_line(r#"{"id":2,"jsonrpc":"2.0","result":{"seq":30,"terminals":[
            {"address":"t1","name":"web-lead","state":"live","status":{"app":"claude","state":"blocked","kind":"question"}},
            {"address":"t2","name":"ops","state":"live","status":{"app":"claude","state":"blocked","kind":"permission"}}]}}"#.replace('\n', "").as_str()).unwrap();
        assert_eq!(w.apply(&again, t0 + Duration::from_secs(5)).unwrap(), vec![], "t1 is still inside its quiet period");
        // Past it, the same transition pushes again.
        w.apply(&ev(31, "t1", "working"), t0 + Duration::from_secs(70)).unwrap();
        assert_eq!(w.apply(&ev(32, "t1", "blocked"), t0 + Duration::from_secs(70)).unwrap().len(), 1);
    }
}
