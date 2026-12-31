//! New tab / New agent into a space from the phone (#73): `terminal.run` labelled with the space
//! and a fresh tab id (`herdr.space` / `herdr.tab`, that machine's own ids), which herdr-app adopts
//! as a new tab in that space. Until it does, the view shows it as a pending tab. This starts a
//! terminal; it never edits the layout (no doc.set, no rename, move, close or split).

use serde_json::{json, Value};

use crate::doc::{bare, is_id, machine_of};
use crate::git::normal_dir;
use crate::view::{new_tab_id, SPACE_LABEL, TAB_LABEL};

/// What to start in the new tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTab {
    /// That machine's own shell.
    Shell,
    /// Claude, with an optional first prompt.
    Agent,
}

/// `terminal.run` params for a new tab in `space` (an id as the view has it: `sp1` or
/// `lab/sp1`), started in the space's `folder` when it is a clean absolute path, and the new tab's
/// id (as the view will name it). Err when something can't be trusted.
pub fn new_tab_params(space: &str, folder: Option<&str>, what: NewTab, prompt: &str) -> Result<(Value, String), String> {
    let machine = machine_of(space);
    let id = bare(space);
    if !is_id(id) || machine.is_some_and(|m| !crate::doc::is_machine(m)) {
        return Err("that isn't a space".into());
    }
    let cwd = folder.and_then(normal_dir);
    let mut p = match what {
        NewTab::Agent => donut_hc::run::run_params(&donut_hc::run::RunSpec { template: None, prompt: prompt.into(), cwd: cwd.clone(), name: None })
            .map_err(|e| e.to_string())?,
        NewTab::Shell => {
            let mut p = json!({"argv": [], "labels": {donut_hc::run::STARTED_LABEL.0: donut_hc::run::STARTED_LABEL.1}, "no_parent": true});
            if let Some(c) = &cwd {
                p["cwd"] = json!(c);
            }
            p
        }
    };
    let tab = new_tab_id();
    p["labels"][SPACE_LABEL] = json!(id);
    p["labels"][TAB_LABEL] = json!(tab);
    if let Some(m) = machine {
        p["on"] = json!(m);
    }
    Ok((p, crate::doc::on(machine, &tab)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_place_the_new_tab_in_its_space() {
        let (p, tab) = new_tab_params("sp-api", Some("/src/api/"), NewTab::Agent, "fix it").unwrap();
        assert_eq!(p["argv"], json!(["claude", "fix it"]));
        assert_eq!((p["labels"]["herdr.space"].as_str(), p["labels"]["herdr.tab"].as_str()), (Some("sp-api"), Some(tab.as_str())));
        assert_eq!((p["cwd"].as_str(), p.get("on")), (Some("/src/api"), None));
        assert_eq!(p["labels"]["donut.started"], "phone");
        let (p, tab) = new_tab_params("lab/sp-gpu", Some("~/gpu"), NewTab::Shell, "").unwrap();
        assert_eq!((p["argv"].clone(), p["on"].as_str(), p.get("cwd")), (json!([]), Some("lab"), None), "a ~ folder isn't sent");
        assert!(tab.starts_with("lab/tb"), "the view names a remote tab with its machine");
        assert_eq!(p["labels"]["herdr.space"], "sp-gpu", "labels use that machine's own ids");
        assert!(new_tab_params("../x", None, NewTab::Shell, "").is_err());
        assert!(new_tab_params("-m/sp1", None, NewTab::Shell, "").is_err());
        assert!(new_tab_params("sp1", None, NewTab::Agent, &"x".repeat(20_000)).is_err());
    }
}
