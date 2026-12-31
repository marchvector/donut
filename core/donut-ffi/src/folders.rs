//! Which folder the Files and Changes modules show (#75): the focused pane's working folder.
//!
//! herdr-app's Files and Changes mods follow the focused pane: its live cwd, else its space's
//! folder. On the phone, focus is phone-local, so the apps hand in the focused terminal's address
//! (or none) and [`focus_folder`] picks from [`HcHub::working_folders`]: every distinct folder of
//! this host's terminals and of the herdr-app doc's spaces, the spaces first in the doc's order.
//! Terminals on other machines (`machine/t3`) and spaces on another machine are left out: their
//! folders aren't on this SSH host.

use std::collections::BTreeMap;

use donut_hc::HcTerminal;
use serde_json::{json, Value};

use crate::hub::HcHub;
use crate::worktree::valid_folder;

/// Most folders offered.
pub const MAX_FOLDERS: usize = 200;
const MAX_SPACES: usize = 200;
const MAX_LABEL: usize = 80;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct WorkFolder {
    /// Absolute, on the SSH host.
    pub path: String,
    /// What to call it: the space's name, else the terminal's, else the folder's own name.
    pub label: String,
    /// The herdr-app space it belongs to, if any.
    pub space: Option<String>,
    /// The terminals working in it (local addresses).
    pub addresses: Vec<String>,
}

/// A folder path donut will offer: absolute and sendable, without a trailing slash.
fn folder(p: &str) -> Option<String> {
    let p = if p.len() > 1 { p.trim_end_matches('/') } else { p };
    valid_folder(p).then(|| p.to_owned())
}

fn base(p: &str) -> String {
    donut_hc::shown(p.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/"), MAX_LABEL)
}

struct Space {
    id: String,
    name: String,
    folder: Option<String>,
}

/// The spaces in a `doc.get {name: "herdr-app"}` result (`{"value": {"spaces": [...]}}`).
fn spaces(result: Option<&Value>) -> Vec<Space> {
    let Some(list) = result.and_then(|r| r.get("value")).and_then(|v| v.get("spaces")).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .take(MAX_SPACES)
        .filter_map(|s| {
            let id = s.get("id")?.as_str()?.to_owned();
            if id.is_empty() || id.len() > 200 {
                return None;
            }
            // A space on another machine: its folder isn't on this host.
            if s.get("machine").and_then(Value::as_str).is_some_and(|m| !m.is_empty()) {
                return None;
            }
            let name = s.get("name").and_then(Value::as_str).map(|n| donut_hc::shown(n, MAX_LABEL)).unwrap_or_default();
            Some(Space { id, name, folder: s.get("folder").and_then(Value::as_str).and_then(folder) })
        })
        .collect()
}

/// Every folder of `terminals` and of the doc's spaces, once each: per space (in the doc's
/// order) its terminals' folders then the space's own, then the remaining terminals' (agents
/// first).
pub fn folders_from(terminals: &[HcTerminal], doc: Option<&Value>) -> Vec<WorkFolder> {
    let spaces = spaces(doc);
    let mut out: Vec<WorkFolder> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |path: String, label: String, space: Option<&str>, address: Option<&str>, out: &mut Vec<WorkFolder>| {
        let i = match at.get(&path) {
            Some(&i) => i,
            None => {
                if out.len() >= MAX_FOLDERS {
                    return;
                }
                at.insert(path.clone(), out.len());
                out.push(WorkFolder { path, label, space: space.map(str::to_owned), addresses: Vec::new() });
                out.len() - 1
            }
        };
        if let Some(a) = address {
            if !out[i].addresses.iter().any(|x| x == a) {
                out[i].addresses.push(a.to_owned());
            }
        }
    };
    let local: Vec<&HcTerminal> = terminals.iter().filter(|t| !t.address.contains('/') && t.state != "finished").collect();
    let space_of = |t: &HcTerminal| t.labels.get("herdr.space").cloned();
    for s in &spaces {
        let label = if s.name.is_empty() { None } else { Some(s.name.clone()) };
        for t in local.iter().filter(|t| space_of(t).as_deref() == Some(&s.id)) {
            if let Some(p) = t.cwd.as_deref().and_then(folder) {
                let l = label.clone().unwrap_or_else(|| t.display_name());
                add(p, l, Some(&s.id), Some(&t.address), &mut out);
            }
        }
        if let Some(p) = &s.folder {
            let l = label.clone().unwrap_or_else(|| base(p));
            add(p.clone(), l, Some(&s.id), None, &mut out);
        }
    }
    let mut rest: Vec<&&HcTerminal> = local.iter().collect();
    rest.sort_by_key(|t| (!t.is_agent(), t.address.trim_start_matches('t').parse::<u64>().unwrap_or(u64::MAX), t.address.clone()));
    for t in rest {
        if let Some(p) = t.cwd.as_deref().and_then(folder) {
            add(p, t.display_name(), None, Some(&t.address), &mut out);
        }
    }
    out
}

/// The folder to show: the focused terminal's (its live cwd), else the first offered.
#[uniffi::export]
pub fn focus_folder(folders: Vec<WorkFolder>, focused: Option<String>) -> Option<String> {
    focused
        .and_then(|a| folders.iter().find(|f| f.addresses.contains(&a)).map(|f| f.path.clone()))
        .or_else(|| folders.first().map(|f| f.path.clone()))
}

#[uniffi::export]
impl HcHub {
    /// The folders the Files and Changes modules can follow ([`folders_from`]): this host's
    /// terminals' working folders and the herdr-app doc's spaces. The doc is best effort: without
    /// it (an older hc, no herdr-app) the terminals' folders are still offered.
    pub async fn working_folders(&self) -> Vec<WorkFolder> {
        let doc = self.hc_request("doc.get", json!({"name": "herdr-app"})).await.ok();
        let terminals: Vec<HcTerminal> = self.table.lock().unwrap().terminals.values().cloned().collect();
        folders_from(&terminals, doc.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(v: Value) -> HcTerminal {
        HcTerminal::from_value(&v).unwrap()
    }

    fn terminals() -> Vec<HcTerminal> {
        vec![
            t(json!({"address": "t9", "name": "shell", "cwd": "/home/u/misc/"})),
            t(json!({"address": "t2", "name": "api", "cwd": "/home/u/api", "status": {"state": "idle", "app": "claude"}, "labels": {"herdr.space": "sp1"}})),
            t(json!({"address": "t3", "name": "api-2", "cwd": "/home/u/api", "labels": {"herdr.space": "sp1"}})),
            t(json!({"address": "t4", "name": "agent", "cwd": "/home/u/web", "status": {"state": "working", "app": "claude"}})),
            t(json!({"address": "k3s/t1", "name": "remote", "cwd": "/root"})),
            t(json!({"address": "t5", "name": "rel", "cwd": "relative"})),
            t(json!({"address": "t6", "name": "nl", "cwd": "/a\nb"})),
        ]
    }

    fn doc() -> Value {
        json!({"value": {"spaces": [
            {"id": "sp1", "name": "API \u{202E}", "folder": "/home/u/api/", "tabs": []},
            {"id": "sp2", "name": "", "folder": "/home/u/docs"},
            {"id": "sp3", "name": "far", "folder": "/srv", "machine": "k3s"},
            {"id": 7, "name": "bad"},
        ]}, "version": 3})
    }

    #[test]
    fn spaces_first_then_terminals_agents_first() {
        let f = folders_from(&terminals(), Some(&doc()));
        let paths: Vec<_> = f.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["/home/u/api", "/home/u/docs", "/home/u/web", "/home/u/misc"]);
        assert_eq!(f[0].label, "API ", "space name, bidi stripped");
        assert_eq!(f[0].addresses, ["t2", "t3"]);
        assert_eq!(f[0].space.as_deref(), Some("sp1"));
        assert_eq!(f[1].label, "docs", "an unnamed space is its folder's name");
        assert_eq!(f[2].label, "agent");
        assert!(f.iter().all(|f| !f.addresses.iter().any(|a| a.contains('/'))), "other machines left out");
    }

    #[test]
    fn without_the_doc_terminals_still_count() {
        let f = folders_from(&terminals(), None);
        let paths: Vec<_> = f.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["/home/u/api", "/home/u/web", "/home/u/misc"]);
        assert!(folders_from(&terminals(), Some(&json!({"value": null}))).len() == 3);
    }

    #[test]
    fn focus_follows_the_focused_terminal() {
        let f = folders_from(&terminals(), Some(&doc()));
        assert_eq!(focus_folder(f.clone(), Some("t4".into())).as_deref(), Some("/home/u/web"));
        assert_eq!(focus_folder(f.clone(), Some("t3".into())).as_deref(), Some("/home/u/api"));
        assert_eq!(focus_folder(f.clone(), Some("t99".into())).as_deref(), Some("/home/u/api"), "unknown: the first");
        assert_eq!(focus_folder(f, None).as_deref(), Some("/home/u/api"));
        assert_eq!(focus_folder(vec![], None), None);
    }

    #[test]
    fn folders_are_capped() {
        let many: Vec<HcTerminal> = (0..MAX_FOLDERS + 50).map(|i| t(json!({"address": format!("t{i}"), "cwd": format!("/d/{i}")}))).collect();
        assert_eq!(folders_from(&many, None).len(), MAX_FOLDERS);
    }
}
