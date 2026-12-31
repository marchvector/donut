//! The `herdr-app` hc doc: herdr-app's spaces, each with its tabs, each tab a row/column split
//! tree whose leaves are panes (`{"type": "block", "content": {"terminal": "t1"}}`).
//!
//! ```json
//! {"spaces": [{"id": "sp…", "name": "api", "folder": "/src/api", "tabs": [
//!   {"id": "tb…", "name": "server", "root": {"type": "row", "id": "…", "children": [
//!     {"type": "block", "id": "p…", "content": {"terminal": "t1"}},
//!     {"type": "column", "id": "…", "children": [ … ]}]}}]}]}
//! ```
//!
//! Anything on the host can write the doc, so it is untrusted: ids are checked, text is cleaned
//! (no controls, bidi overrides or zero-width tricks) and bounded, counts and depth are capped.
//! A bad entry is skipped and counted, never the whole doc: herdr-app writes this doc itself, so
//! one odd space shouldn't blank the phone. The phone never writes it (layout structure is
//! read-only from the phone).
//!
//! A doc read from another machine (`doc.get {on}`) names that machine's own ids; they are
//! prefixed `machine/` here, as herdr-app does, so ids stay unique across machines.

use serde_json::{Map, Value};

/// The hc doc herdr-app keeps its layout in.
pub const DOC_NAME: &str = "herdr-app";
/// Spaces kept from one doc.
pub const MAX_SPACES: usize = 200;
/// Tabs kept per space.
pub const MAX_TABS: usize = 64;
/// Panes kept per tab.
pub const MAX_PANES: usize = 32;
/// Split nesting kept (deeper subtrees are dropped).
pub const MAX_DEPTH: usize = 8;
/// Characters of a space, tab or pane name.
pub const MAX_NAME: usize = 120;
/// Bytes of a space folder.
pub const MAX_FOLDER: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    /// Side by side.
    Row,
    /// One above the other.
    Column,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pane {
    pub id: String,
    /// The hc terminal shown here (`t1`, or `machine/t1` for a remote space).
    pub terminal: Option<String>,
    /// A mod pane (no terminal): the mod's name.
    pub module: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Split { id: String, dir: Dir, children: Vec<Node> },
    Pane(Pane),
}

impl Node {
    /// The panes, in reading order (depth first, left to right / top to bottom).
    pub fn panes(&self) -> Vec<&Pane> {
        let mut out = Vec::new();
        fn walk<'a>(n: &'a Node, out: &mut Vec<&'a Pane>) {
            match n {
                Node::Pane(p) => out.push(p),
                Node::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
            }
        }
        walk(self, &mut out);
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: String,
    /// The name someone gave it; None: unnamed (shown by what runs in it, or its position).
    pub name: Option<String>,
    pub root: Node,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: Option<String>,
    /// Where its new terminals start (on its machine).
    pub folder: Option<String>,
    /// The hc machine it lives on; None for the host itself.
    pub machine: Option<String>,
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Doc {
    pub spaces: Vec<Space>,
    /// Entries dropped as unusable (bad ids, too deep, over a cap).
    pub skipped: usize,
}

/// herdr-app ids (`sp…`, `tb…`, `p…`): 1-80 of `A-Z a-z 0-9 _ - .`, not starting with `-` or `.`.
pub fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !s.starts_with(['-', '.'])
}

/// hc machine names (`lab-box` in `lab-box/t9`): 1-64 of `A-Z a-z 0-9 _ - .`, not starting with
/// `-` or `.`.
pub fn is_machine(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && is_id(s)
}

/// The machine of an id or address (`lab/t9` → `lab`); None on the host itself.
pub fn machine_of(id: &str) -> Option<&str> {
    id.rfind('/').map(|i| &id[..i])
}

/// An id or address without its machine (`lab/t9` → `t9`).
pub fn bare(id: &str) -> &str {
    id.rfind('/').map_or(id, |i| &id[i + 1..])
}

/// `id` on `machine` (`lab/id`), or as it is on the host itself.
pub fn on(machine: Option<&str>, id: &str) -> String {
    match machine {
        Some(m) => format!("{m}/{id}"),
        None => id.to_owned(),
    }
}

/// Host text made safe to show and trimmed; None when nothing is left.
pub fn text(v: Option<&Value>, max: usize) -> Option<String> {
    let s = donut_hc::shown(v?.as_str()?, max);
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// A folder as the doc gives it: absolute (or `~`-relative), printable, bounded.
fn folder(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    if s.len() > MAX_FOLDER || s.chars().any(|c| !donut_hc::printable(c)) || !(s.starts_with('/') || s.starts_with('~')) {
        return None;
    }
    Some(s.to_owned())
}

/// The doc in a `doc.get` result (`{"value": …, "version": n}`); Ok(None) when it was never
/// written (or deleted). `machine`: the machine it was read from.
pub fn from_get_result(result: &Value, machine: Option<&str>) -> Result<Option<Doc>, String> {
    match result.get("value") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => parse(v, machine).map(Some),
    }
}

/// Parse the doc's value. Err only when it isn't a herdr-app doc at all.
pub fn parse(value: &Value, machine: Option<&str>) -> Result<Doc, String> {
    if machine.is_some_and(|m| !is_machine(m)) {
        return Err("bad machine name".into());
    }
    let spaces = value
        .as_object()
        .and_then(|o| o.get("spaces"))
        .and_then(Value::as_array)
        .ok_or("the herdr-app doc has no spaces list")?;
    let mut doc = Doc::default();
    let mut seen = std::collections::HashSet::new();
    for s in spaces {
        if doc.spaces.len() >= MAX_SPACES {
            doc.skipped += 1;
            continue;
        }
        match space(s, machine, &mut doc.skipped) {
            Some(sp) if seen.insert(sp.id.clone()) => doc.spaces.push(sp),
            _ => doc.skipped += 1,
        }
    }
    Ok(doc)
}

fn space(v: &Value, machine: Option<&str>, skipped: &mut usize) -> Option<Space> {
    let o = v.as_object()?;
    let id = o.get("id").and_then(Value::as_str).filter(|i| is_id(i))?;
    let mut tabs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in o.get("tabs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
        if tabs.len() >= MAX_TABS {
            *skipped += 1;
            continue;
        }
        match tab(t, machine, skipped) {
            Some(t) if seen.insert(t.id.clone()) => tabs.push(t),
            _ => *skipped += 1,
        }
    }
    Some(Space { id: on(machine, id), name: text(o.get("name"), MAX_NAME), folder: folder(o.get("folder")), machine: machine.map(str::to_owned), tabs })
}

fn tab(v: &Value, machine: Option<&str>, skipped: &mut usize) -> Option<Tab> {
    let o = v.as_object()?;
    let id = o.get("id").and_then(Value::as_str).filter(|i| is_id(i))?;
    let mut budget = MAX_PANES;
    let root = node(o.get("root")?, id, 0, &mut budget, machine, skipped)?;
    Some(Tab { id: on(machine, id), name: text(o.get("name"), MAX_NAME), root })
}

/// A node; one without an id of its own gets `fallback` (its position under its parent).
fn node(v: &Value, fallback: &str, depth: usize, budget: &mut usize, machine: Option<&str>, skipped: &mut usize) -> Option<Node> {
    let o: &Map<String, Value> = v.as_object()?;
    let own = match o.get("id") {
        None => fallback,
        Some(i) => i.as_str().filter(|i| is_id(i))?,
    };
    let id = on(machine, own);
    let dir = match o.get("type").and_then(Value::as_str) {
        Some("row") => Some(Dir::Row),
        Some("column") => Some(Dir::Column),
        _ => None,
    };
    if let Some(dir) = dir {
        if depth >= MAX_DEPTH {
            *skipped += 1;
            return None;
        }
        let mut children = Vec::new();
        for (i, c) in o.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().enumerate() {
            match node(c, &format!("{own}.{i}"), depth + 1, budget, machine, skipped) {
                Some(n) => children.push(n),
                None => *skipped += 1,
            }
        }
        return match children.len() {
            0 => None,
            _ => Some(Node::Split { id, dir, children }),
        };
    }
    // `{"content": {"terminal": …}}`, or the terminal on the leaf itself.
    let content = match o.get("content") {
        Some(c) => c.as_object()?,
        None if o.contains_key("terminal") => o,
        None => return None,
    };
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    // A terminal id on its own machine: bare (`t1`), never a path or another machine's.
    let terminal = content
        .get("terminal")
        .and_then(Value::as_str)
        .filter(|t| donut_hc::is_address(t) && !t.contains('/'))
        .map(|t| on(machine, t));
    let module = if terminal.is_none() { text(content.get("mod"), MAX_NAME).or_else(|| Some("pane".into())) } else { None };
    Some(Node::Pane(Pane { id, terminal, module }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(id: &str, t: &str) -> Value {
        json!({"type": "block", "id": id, "content": {"terminal": t}})
    }

    #[test]
    fn parses_the_live_shape() {
        let v = json!({"spaces": [{"id": "sp1", "name": "api", "folder": "/src/api", "tabs": [
            {"id": "tb1", "name": "server", "root": {"type": "row", "id": "tb1", "children": [
                leaf("p1", "t1"),
                {"type": "column", "id": "c1", "children": [leaf("p2", "t2"), {"type": "block", "id": "p3", "content": {"mod": "files"}}]}
            ]}}]}]});
        let d = parse(&v, None).unwrap();
        assert_eq!(d.skipped, 0);
        let s = &d.spaces[0];
        assert_eq!((s.id.as_str(), s.name.as_deref(), s.folder.as_deref()), ("sp1", Some("api"), Some("/src/api")));
        let panes = s.tabs[0].root.panes();
        assert_eq!(panes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p1", "p2", "p3"]);
        assert_eq!(panes[1].terminal.as_deref(), Some("t2"));
        assert_eq!((panes[2].terminal.as_deref(), panes[2].module.as_deref()), (None, Some("files")));
    }

    #[test]
    fn remote_docs_get_the_machine_prefix() {
        let v = json!({"spaces": [{"id": "sp9", "tabs": [{"id": "tb9", "root": leaf("p9", "t4")}]}]});
        let d = parse(&v, Some("lab")).unwrap();
        let s = &d.spaces[0];
        assert_eq!((s.id.as_str(), s.machine.as_deref(), s.tabs[0].id.as_str()), ("lab/sp9", Some("lab"), "lab/tb9"));
        assert_eq!(s.tabs[0].root.panes()[0].terminal.as_deref(), Some("lab/t4"));
        assert!(parse(&v, Some("../x")).is_err());
        assert_eq!((machine_of("lab/t4"), bare("lab/t4"), machine_of("t4")), (Some("lab"), "t4", None));
    }

    #[test]
    fn hostile_entries_are_skipped_not_fatal() {
        let deep = (0..20).fold(leaf("pz", "t9"), |acc, i| json!({"type": "row", "id": format!("r{i}"), "children": [acc]}));
        let v = json!({"spaces": [
            {"id": "sp1", "name": "ok\u{202e}evil\u{1b}[2J", "folder": "relative/path", "tabs": [
                {"id": "tb1", "root": {"type": "row", "id": "r", "children": [
                    leaf("p1", "t1; rm -rf ~"), leaf("p2", "other/t2"), leaf("p../x", "t3"), leaf("p4", "t4")]}},
                {"id": "tb1", "root": leaf("p5", "t5")},
                {"id": "tb2", "root": deep}]},
            {"id": "../etc", "tabs": []},
            {"id": "sp1", "tabs": []},
            "not an object"]});
        let d = parse(&v, None).unwrap();
        assert_eq!(d.spaces.len(), 1);
        let s = &d.spaces[0];
        assert_eq!(s.name.as_deref(), Some("okevil[2J"), "bidi override and escape stripped");
        assert_eq!(s.folder, None, "a relative folder is not trusted");
        assert_eq!(s.tabs.len(), 1, "duplicate tab id and a too-deep tree dropped");
        let panes = s.tabs[0].root.panes();
        assert_eq!(panes.iter().map(|p| p.terminal.as_deref()).collect::<Vec<_>>(), [None, None, Some("t4")], "bad addresses are not terminals");
        assert!(d.skipped >= 5, "{}", d.skipped);
        assert!(parse(&json!({"nope": 1}), None).is_err());
        assert!(parse(&json!([1, 2]), None).is_err());
    }

    #[test]
    fn a_bare_terminal_leaf_reads_too() {
        let d = parse(&json!({"spaces": [{"id": "s", "tabs": [{"id": "tb1", "root": {"terminal": "t1"}},
            {"id": "tb2", "root": {"type": "column", "children": [{"terminal": "t2"}, {"terminal": "t3"}]}}]}]}), None).unwrap();
        let t = &d.spaces[0].tabs;
        assert_eq!(t[0].root.panes()[0].id, "tb1");
        assert_eq!(t[1].root.panes().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["tb2.0", "tb2.1"]);
    }

    #[test]
    fn caps_hold() {
        let many: Vec<Value> = (0..MAX_SPACES + 5).map(|i| json!({"id": format!("sp{i}"), "tabs": []})).collect();
        let d = parse(&json!({"spaces": many}), None).unwrap();
        assert_eq!((d.spaces.len(), d.skipped), (MAX_SPACES, 5));
        let leaves: Vec<Value> = (0..MAX_PANES + 3).map(|i| leaf(&format!("p{i}"), &format!("t{i}"))).collect();
        let d = parse(&json!({"spaces": [{"id": "s", "tabs": [{"id": "t", "root": {"type": "row", "id": "r", "children": leaves}}]}]}), None).unwrap();
        assert_eq!(d.spaces[0].tabs[0].root.panes().len(), MAX_PANES);
        let long = "x".repeat(MAX_NAME * 3);
        let d = parse(&json!({"spaces": [{"id": "s", "name": long, "tabs": []}]}), None).unwrap();
        assert_eq!(d.spaces[0].name.as_ref().unwrap().chars().count(), MAX_NAME);
    }

    #[test]
    fn get_result_shapes() {
        assert_eq!(from_get_result(&json!({"value": null, "version": 0}), None), Ok(None));
        assert!(from_get_result(&json!({"value": {"spaces": []}, "version": 3}), None).unwrap().unwrap().spaces.is_empty());
        assert!(from_get_result(&json!({"value": "x", "version": 3}), None).is_err());
    }
}
