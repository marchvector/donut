//! Per-host module settings: which modules are on, their settings, and their order. The apps keep
//! the JSON form ([`HostSettings::to_json`]) in their per-host store; a host saved before modules
//! existed has none, and reads as the defaults.
//!
//! Only what the person chose is stored (a module turned off, a setting changed, an order), so a
//! later default reaches everyone who never touched it, and a module added later shows up with its
//! own default. Reading is forgiving but strict about content: unknown modules, unknown settings
//! and values a setting doesn't take are dropped, never kept.
//!
//! ```json
//! {"version": 1, "order": ["agents", "spaces"], "modules": {"spaces": {"enabled": false, "settings": {"space_tabs": "always"}}}}
//! ```

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::registry::{ModuleId, SettingKind};

/// The stored form's version.
pub const SETTINGS_VERSION: u64 = 1;
/// A stored blob larger than this is ignored (defaults instead).
pub const MAX_SETTINGS_JSON: usize = 64 << 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Chosen {
    enabled: Option<bool>,
    /// setting key → value (`"true"` / `"false"` for a switch).
    values: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostSettings {
    /// The person's order, when they set one (known ids, no repeats).
    order: Option<Vec<ModuleId>>,
    chosen: BTreeMap<ModuleId, Chosen>,
}

impl HostSettings {
    /// What a host with nothing stored gets.
    pub fn defaults() -> HostSettings {
        HostSettings::default()
    }

    /// Read the stored form. None, empty, unreadable, oversized or not an object: the defaults
    /// (a host saved before modules existed migrates from nothing). Another version is read for
    /// the fields this one knows.
    pub fn from_json(s: Option<&str>) -> HostSettings {
        let Some(s) = s.filter(|s| !s.trim().is_empty() && s.len() <= MAX_SETTINGS_JSON) else { return HostSettings::defaults() };
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(s) else { return HostSettings::defaults() };
        let mut out = HostSettings::defaults();
        if let Some(Value::Array(a)) = o.get("order") {
            let mut order = Vec::new();
            for id in a.iter().filter_map(Value::as_str).filter_map(ModuleId::parse) {
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            out.order = Some(order);
        }
        if let Some(Value::Object(mods)) = o.get("modules") {
            for (k, v) in mods {
                let (Some(id), Value::Object(m)) = (ModuleId::parse(k), v) else { continue };
                let spec = id.spec();
                let mut c = Chosen { enabled: m.get("enabled").and_then(Value::as_bool), ..Default::default() };
                if let Some(Value::Object(vals)) = m.get("settings") {
                    for (key, val) in vals {
                        let Some(set) = spec.setting(key) else { continue };
                        let v = match (set.kind, val) {
                            (SettingKind::Switch, Value::Bool(b)) => b.to_string(),
                            (SettingKind::Choice | SettingKind::List(_), Value::String(s)) => s.clone(),
                            _ => continue,
                        };
                        if let Some(v) = set.normalize(&v) {
                            c.values.insert(set.key, v);
                        }
                    }
                }
                if c != Chosen::default() {
                    out.chosen.insert(id, c);
                }
            }
        }
        out
    }

    /// The stored form (only what was chosen).
    pub fn to_json(&self) -> String {
        let mut mods = Map::new();
        for (id, c) in &self.chosen {
            let mut m = Map::new();
            if let Some(e) = c.enabled {
                m.insert("enabled".into(), Value::Bool(e));
            }
            if !c.values.is_empty() {
                let spec = id.spec();
                let vals: Map<String, Value> = c
                    .values
                    .iter()
                    .map(|(k, v)| {
                        let val = match spec.setting(k).map(|s| s.kind) {
                            Some(SettingKind::Switch) => Value::Bool(v == "true"),
                            _ => Value::String(v.clone()),
                        };
                        (k.to_string(), val)
                    })
                    .collect();
                m.insert("settings".into(), Value::Object(vals));
            }
            mods.insert(id.as_str().into(), Value::Object(m));
        }
        let mut o = json!({"version": SETTINGS_VERSION, "modules": mods});
        if let Some(order) = &self.order {
            o["order"] = order.iter().map(|m| Value::String(m.as_str().into())).collect();
        }
        o.to_string()
    }

    /// Every module, in the person's order; modules they never placed follow in registry order.
    pub fn order(&self) -> Vec<ModuleId> {
        let mut v = self.order.clone().unwrap_or_default();
        for id in ModuleId::ALL {
            if !v.contains(&id) {
                v.push(id);
            }
        }
        v
    }

    pub fn enabled(&self, id: ModuleId) -> bool {
        self.chosen.get(&id).and_then(|c| c.enabled).unwrap_or(id.spec().default_enabled)
    }

    pub fn set_enabled(&mut self, id: ModuleId, on: bool) {
        self.chosen.entry(id).or_default().enabled = Some(on);
    }

    /// A setting's value: the chosen one, else its default. None for a key the module hasn't.
    pub fn value(&self, id: ModuleId, key: &str) -> Option<String> {
        let set = id.spec().setting(key)?;
        Some(self.chosen.get(&id).and_then(|c| c.values.get(set.key)).cloned().unwrap_or_else(|| set.default.to_owned()))
    }

    /// Every setting of a module with its value, in the registry's order.
    pub fn values(&self, id: ModuleId) -> Vec<(&'static str, String)> {
        id.spec().settings.iter().map(|s| (s.key, self.value(id, s.key).unwrap_or_default())).collect()
    }

    /// Change a setting. False (and nothing changes) for an unknown key or a value it doesn't take.
    pub fn set_value(&mut self, id: ModuleId, key: &str, value: &str) -> bool {
        let Some(set) = id.spec().setting(key) else { return false };
        let Some(value) = set.normalize(value) else { return false };
        self.chosen.entry(id).or_default().values.insert(set.key, value);
        true
    }

    /// Move a module to `to` in the order (clamped to the end), as a drag in the Modules screen.
    pub fn move_module(&mut self, id: ModuleId, to: usize) {
        let mut v = self.order();
        v.retain(|m| *m != id);
        v.insert(to.min(v.len()), id);
        self.order = Some(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_stored_is_the_defaults() {
        for s in [None, Some(""), Some("   "), Some("null"), Some("[]"), Some("42"), Some("{not json"), Some("\"x\"")] {
            let h = HostSettings::from_json(s);
            assert_eq!(h, HostSettings::defaults(), "{s:?}");
            assert_eq!(h.order(), ModuleId::ALL.to_vec());
            assert!(ModuleId::ALL.iter().all(|m| h.enabled(*m) == m.spec().default_enabled));
            assert_eq!(h.value(ModuleId::Spaces, "space_tabs").as_deref(), Some("click"));
        }
        let huge = format!("{{\"modules\":{{\"spaces\":{{\"enabled\":false}}}},\"pad\":\"{}\"}}", "x".repeat(MAX_SETTINGS_JSON));
        assert!(HostSettings::from_json(Some(&huge)).enabled(ModuleId::Spaces), "an oversized blob is ignored");
    }

    #[test]
    fn round_trips_only_what_was_chosen() {
        let mut h = HostSettings::defaults();
        assert_eq!(h.to_json(), r#"{"version":1,"modules":{}}"#);
        h.set_enabled(ModuleId::WorkJira, false);
        assert!(h.set_value(ModuleId::Spaces, "space_tabs", "always"));
        assert!(h.set_value(ModuleId::Tabs, "split_panes", "false"));
        h.move_module(ModuleId::Agents, 0);
        let s = h.to_json();
        let back = HostSettings::from_json(Some(&s));
        assert_eq!(back, h);
        assert!(!back.enabled(ModuleId::WorkJira));
        assert_eq!(back.value(ModuleId::Spaces, "space_tabs").as_deref(), Some("always"));
        assert_eq!(back.value(ModuleId::Tabs, "split_panes").as_deref(), Some("false"));
        assert_eq!(back.order()[..2], [ModuleId::Agents, ModuleId::Spaces]);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["modules"]["tabs"]["settings"]["split_panes"], Value::Bool(false), "a switch is a JSON bool");
        assert!(v["modules"].get("files").is_none(), "untouched modules aren't stored");
    }

    #[test]
    fn bad_values_are_refused_and_dropped() {
        let mut h = HostSettings::defaults();
        assert!(!h.set_value(ModuleId::Spaces, "space_tabs", "sometimes"));
        assert!(!h.set_value(ModuleId::Spaces, "nope", "click"));
        assert!(!h.set_value(ModuleId::Tabs, "split_panes", "yes"));
        assert!(!h.set_value(ModuleId::Setup, "anything", "x"));
        assert_eq!(h, HostSettings::defaults());
        assert_eq!(h.value(ModuleId::Spaces, "nope"), None);
        // A stored blob from a tampered store or a newer app: unknown modules, keys and values go.
        let s = r#"{"version": 9, "order": ["company", "files", "files", 7, "agents"],
            "modules": {"company": {"enabled": true}, "files": {"enabled": "no", "settings": {"hidden": "true", "side_panel": false, "x": 1}},
                        "spaces": {"settings": {"space_tabs": "sometimes", "space_marks": "letter"}}, "agents": []}}"#;
        let h = HostSettings::from_json(Some(s));
        assert_eq!(h.order()[..3], [ModuleId::Files, ModuleId::Agents, ModuleId::Spaces], "known ids once each, the rest after");
        assert!(h.enabled(ModuleId::Files), "\"no\" isn't a bool: the default");
        assert_eq!(h.value(ModuleId::Files, "hidden").as_deref(), Some("false"), "a switch stored as a string is dropped");
        assert_eq!(h.value(ModuleId::Files, "side_panel").as_deref(), Some("false"));
        assert_eq!(h.value(ModuleId::Spaces, "space_tabs").as_deref(), Some("click"));
        assert_eq!(h.value(ModuleId::Spaces, "space_marks").as_deref(), Some("letter"));
        assert!(!h.to_json().contains("company"));
    }

    #[test]
    fn moving_modules() {
        let mut h = HostSettings::defaults();
        h.move_module(ModuleId::Setup, 0);
        assert_eq!(h.order()[0], ModuleId::Setup);
        h.move_module(ModuleId::Setup, 999);
        assert_eq!(*h.order().last().unwrap(), ModuleId::Setup);
        assert_eq!(h.order().len(), ModuleId::ALL.len());
        // An order saved before a module existed gets the new one at the end.
        let h = HostSettings::from_json(Some(r#"{"order": ["setup", "agents"]}"#));
        assert_eq!(h.order()[..3], [ModuleId::Setup, ModuleId::Agents, ModuleId::Spaces]);
        assert_eq!(h.order().len(), ModuleId::ALL.len());
    }
}
