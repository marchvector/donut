//! What is the phone's own, per host: space colours, folds (an agent's helpers, a space's nested
//! spaces, a space's tab list), and which space, tab and pane are selected and whether the pane
//! is zoomed. None of it touches the host: selecting, focusing and zooming are phone-local.
//! Kept by the apps as a small JSON blob, read forgivingly (garbage reads as nothing chosen).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use crate::doc::is_id;

/// Bytes of a stored blob read.
pub const MAX_PREFS_BYTES: usize = 64 * 1024;
/// Entries kept per map or set.
pub const MAX_PREFS_ENTRIES: usize = 256;

/// The space colours, as nest-side's palette (`ansi6` … in herdr-app's theme).
pub const PALETTE: [&str; 6] = ["cyan", "yellow", "blue", "magenta", "green", "red"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Prefs {
    /// space id → colour (one of [`PALETTE`]).
    pub colors: BTreeMap<String, String>,
    /// agent address → its helpers folded (true) or shown (false), as the person last chose.
    pub folds: BTreeMap<String, bool>,
    /// Spaces whose tab list is open (`space_tabs: click`).
    pub tabs_open: BTreeSet<String>,
    /// Spaces whose nested spaces are folded away.
    pub space_folds: BTreeSet<String>,
    /// The selected space.
    pub space: Option<String>,
    /// space → its selected tab.
    pub tab: BTreeMap<String, String>,
    /// tab → its selected pane.
    pub pane: BTreeMap<String, String>,
    /// The selected pane fills the screen.
    pub zoomed: bool,
    /// The agent the person picked (an address): the focused terminal while it is live.
    pub focus: Option<String>,
    /// Focus follows the selected pane: the person has picked a space, tab, pane or agent. Until
    /// then nothing is focused, and Files, Changes and Account keep their own defaults.
    pub follow: bool,
}

/// An id that may be stored: a herdr id, optionally on a machine (`lab/sp1`), or an address.
fn ok_id(s: &str) -> bool {
    s.len() <= 160 && s.split('/').all(is_id) && s.split('/').count() <= 2
}

impl Prefs {
    pub fn from_json(s: Option<&str>) -> Prefs {
        let Some(s) = s.filter(|s| s.len() <= MAX_PREFS_BYTES) else { return Prefs::default() };
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(s) else { return Prefs::default() };
        let map = |k: &str| -> Vec<(String, &Value)> {
            o.get(k)
                .and_then(Value::as_object)
                .map(|m| m.iter().filter(|(a, _)| ok_id(a)).take(MAX_PREFS_ENTRIES).map(|(a, v)| (a.clone(), v)).collect())
                .unwrap_or_default()
        };
        let strs = |k: &str| -> BTreeMap<String, String> {
            map(k).into_iter().filter_map(|(a, v)| Some((a, v.as_str().filter(|b| ok_id(b))?.to_owned()))).collect()
        };
        let set = |k: &str| -> BTreeSet<String> {
            o.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).filter(|s| ok_id(s)).take(MAX_PREFS_ENTRIES).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        Prefs {
            colors: map("colors").into_iter().filter_map(|(a, v)| Some((a, PALETTE.iter().find(|p| v.as_str() == Some(p))?.to_string()))).collect(),
            folds: map("folds").into_iter().filter_map(|(a, v)| Some((a, v.as_bool()?))).collect(),
            tabs_open: set("tabs_open"),
            space_folds: set("space_folds"),
            space: o.get("space").and_then(Value::as_str).filter(|s| ok_id(s)).map(str::to_owned),
            tab: strs("tab"),
            pane: strs("pane"),
            zoomed: o.get("zoomed").and_then(Value::as_bool).unwrap_or(false),
            focus: o.get("focus").and_then(Value::as_str).filter(|s| ok_id(s)).map(str::to_owned),
            follow: o.get("follow").and_then(Value::as_bool).unwrap_or(false),
        }
    }

    pub fn to_json(&self) -> String {
        let mut o = Map::new();
        o.insert("version".into(), json!(1));
        if !self.colors.is_empty() {
            o.insert("colors".into(), json!(self.colors));
        }
        if !self.folds.is_empty() {
            o.insert("folds".into(), json!(self.folds));
        }
        if !self.tabs_open.is_empty() {
            o.insert("tabs_open".into(), json!(self.tabs_open));
        }
        if !self.space_folds.is_empty() {
            o.insert("space_folds".into(), json!(self.space_folds));
        }
        if let Some(s) = &self.space {
            o.insert("space".into(), json!(s));
        }
        if !self.tab.is_empty() {
            o.insert("tab".into(), json!(self.tab));
        }
        if !self.pane.is_empty() {
            o.insert("pane".into(), json!(self.pane));
        }
        if self.zoomed {
            o.insert("zoomed".into(), json!(true));
        }
        if let Some(f) = &self.focus {
            o.insert("focus".into(), json!(f));
        }
        if self.follow {
            o.insert("follow".into(), json!(true));
        }
        Value::Object(o).to_string()
    }

    /// Give every space in `spaces` a colour, the least used one first (nest-side's rule), and
    /// forget the colours of spaces that are gone when `prune`. True when anything changed.
    pub fn assign_colors(&mut self, spaces: &[String], prune: bool) -> bool {
        let before = self.colors.clone();
        if prune {
            let keep: BTreeSet<&String> = spaces.iter().collect();
            self.colors.retain(|k, _| keep.contains(k));
        }
        let mut counts: BTreeMap<&str, usize> = PALETTE.iter().map(|p| (*p, 0)).collect();
        for c in self.colors.values() {
            if let Some(n) = counts.get_mut(c.as_str()) {
                *n += 1;
            }
        }
        for s in spaces {
            if self.colors.contains_key(s) || self.colors.len() >= MAX_PREFS_ENTRIES {
                continue;
            }
            // The first palette colour with the lowest count.
            let pick = PALETTE.iter().min_by_key(|p| counts[**p]).copied().unwrap_or(PALETTE[0]);
            *counts.get_mut(pick).unwrap() += 1;
            self.colors.insert(s.clone(), pick.to_owned());
        }
        self.colors != before
    }

    /// Forget folds, tab lists and selections of spaces and agents that are gone. Only call with
    /// a complete picture (every machine's doc read, the terminal table loaded). A selected tab or
    /// pane that isn't there is kept while its space is (a tab just started from the phone shows
    /// up a moment after it is selected; one that never does falls back to the first).
    pub fn prune(&mut self, spaces: &BTreeSet<String>, addresses: &BTreeSet<String>) -> bool {
        let before = self.clone();
        self.tabs_open.retain(|s| spaces.contains(s));
        self.space_folds.retain(|s| spaces.contains(s));
        self.tab.retain(|s, _| spaces.contains(s));
        self.folds.retain(|a, _| addresses.contains(a));
        if self.space.as_ref().is_some_and(|s| !spaces.contains(s)) {
            self.space = None;
        }
        // A focused agent that is gone: focus falls back to the selected pane.
        if self.focus.as_ref().is_some_and(|a| !addresses.contains(a)) {
            self.focus = None;
        }
        *self != before
    }

    /// Flip an agent's helpers between folded and shown (`folded`: how they show now).
    pub fn set_fold(&mut self, address: &str, folded: bool) {
        if ok_id(address) && (self.folds.len() < MAX_PREFS_ENTRIES || self.folds.contains_key(address)) {
            self.folds.insert(address.to_owned(), folded);
        }
    }

    fn toggle(set: &mut BTreeSet<String>, id: &str) {
        if !set.remove(id) && ok_id(id) && set.len() < MAX_PREFS_ENTRIES {
            set.insert(id.to_owned());
        }
    }

    pub fn toggle_tabs(&mut self, space: &str) {
        Self::toggle(&mut self.tabs_open, space);
    }

    pub fn toggle_space_fold(&mut self, space: &str) {
        Self::toggle(&mut self.space_folds, space);
    }

    /// The person picked a space, tab or pane: focus follows the selected pane from now on.
    fn picked(&mut self) {
        self.focus = None;
        self.follow = true;
    }

    pub fn select_space(&mut self, space: &str) {
        if ok_id(space) {
            self.space = Some(space.to_owned());
            self.zoomed = false;
            self.picked();
        }
    }

    /// The person picked an agent (Agents): it is the focused terminal, and where it lives (its
    /// space, tab and pane, when it is in herdr-app's layout) is selected so Tabs and Panes follow.
    pub fn focus_agent(&mut self, address: &str, space: Option<&str>, tab: Option<&str>, pane: Option<&str>) {
        if !ok_id(address) {
            return;
        }
        match (space, tab) {
            (Some(s), Some(t)) => {
                self.select_tab(s, t);
                if let Some(p) = pane {
                    self.select_pane(t, p);
                }
            }
            (Some(s), None) => self.select_space(s),
            _ => {}
        }
        self.focus = Some(address.to_owned());
        self.follow = true;
    }

    pub fn select_tab(&mut self, space: &str, tab: &str) {
        if ok_id(space) && ok_id(tab) {
            if self.tab.len() >= MAX_PREFS_ENTRIES && !self.tab.contains_key(space) {
                self.tab.clear();
            }
            self.space = Some(space.to_owned());
            self.tab.insert(space.to_owned(), tab.to_owned());
            self.zoomed = false;
            self.picked();
        }
    }

    pub fn select_pane(&mut self, tab: &str, pane: &str) {
        if ok_id(tab) && ok_id(pane) {
            // Selections of tabs long gone aren't pruned (see `prune`): start over at the cap.
            if self.pane.len() >= MAX_PREFS_ENTRIES && !self.pane.contains_key(tab) {
                self.pane.clear();
            }
            self.pane.insert(tab.to_owned(), pane.to_owned());
            self.picked();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_forgives() {
        let mut p = Prefs::default();
        p.set_fold("lab/t3", true);
        p.toggle_tabs("sp1");
        p.select_tab("sp1", "tb2");
        p.select_pane("tb2", "p7");
        p.zoomed = true;
        assert!(p.assign_colors(&["sp1".into(), "sp2".into()], false));
        let back = Prefs::from_json(Some(&p.to_json()));
        assert_eq!(back, p);
        assert_eq!(back.colors.values().cloned().collect::<Vec<_>>(), ["cyan", "yellow"]);
        for junk in ["", "nope", "[]", "{\"colors\": 5}", &"x".repeat(MAX_PREFS_BYTES + 1)] {
            assert_eq!(Prefs::from_json(Some(junk)), Prefs::default(), "{junk:?}");
        }
        let hostile = Prefs::from_json(Some(r##"{"colors": {"sp1": "#ff0000", "../x": "red"}, "space": "a/b/c", "folds": {"t1": "yes"}}"##));
        assert_eq!(hostile, Prefs::default());
    }

    #[test]
    fn colours_go_to_the_least_used_and_stay() {
        let mut p = Prefs::default();
        let ids: Vec<String> = (0..8).map(|i| format!("sp{i}")).collect();
        p.assign_colors(&ids, false);
        assert_eq!(p.colors["sp6"], "cyan", "the seventh space wraps round");
        let before = p.colors["sp3"].clone();
        assert!(!p.assign_colors(&ids, false), "nothing new: unchanged");
        assert!(p.assign_colors(&ids[3..4], true), "pruned to one");
        assert_eq!(p.colors.len(), 1);
        assert_eq!(p.colors["sp3"], before, "a space keeps its colour");
    }

    #[test]
    fn selecting_a_space_unzooms_and_prune_forgets_the_gone() {
        let mut p = Prefs { zoomed: true, ..Default::default() };
        p.select_space("sp1");
        assert!(!p.zoomed);
        p.select_tab("sp9", "tb9");
        p.set_fold("t1", false);
        let spaces: BTreeSet<String> = ["sp1".to_string()].into();
        p.select_tab("sp1", "tb-soon");
        assert!(p.prune(&spaces, &BTreeSet::new()));
        assert_eq!(p.tab.get("sp1").map(String::as_str), Some("tb-soon"), "a tab not there yet stays selected");
        p.tab.clear();
        assert_eq!((p.space.as_deref(), p.tab.len(), p.folds.len()), (Some("sp1"), 0, 0));
    }
}
