//! Built-in layouts, written in the same JSON users write (so they go through the same parser).
//! Several are first cuts of later issues: their `style` asks for a dedicated renderer
//! (board #3, grid #4) and falls back to the grouped list until one exists. `focus` has one
//! (#7: one agent at a time, with quick replies; docs/LAYOUTS.md).

use std::sync::LazyLock;

use crate::spec::{parse_doc, LayoutSpec, SpecError};

const BUILTIN: &str = r#"{"version": 1, "layouts": [
  {"id": "agents", "name": "Agents", "description": "Every agent, grouped by status",
   "filter": {"agents": true}, "group_by": "status"},
  {"id": "kanban", "name": "Kanban", "description": "Status columns, blocked first",
   "style": "board", "filter": {"agents": true}, "group_by": "status", "empty_groups": true},
  {"id": "wall", "name": "Wall", "description": "The last lines of every agent's screen",
   "style": "grid", "filter": {"agents": true}, "card": "tail", "tail_lines": 6},
  {"id": "repo", "name": "By repo", "description": "Agents grouped by the git repository they work in",
   "filter": {"agents": true}, "group_by": "repo"},
  {"id": "fleet", "name": "Fleet", "description": "Every terminal on every machine",
   "group_by": "machine", "card": "metrics", "sort": "name"},
  {"id": "focus", "name": "Focus", "description": "Only what needs you, with the conversation",
   "style": "focus", "filter": {"status": ["blocked"]}, "card": "chat"},
  {"id": "teams", "name": "By team", "description": "Agents grouped by their herdr-teams team",
   "filter": {"agents": true}, "group_by": "team"}
]}"#;

static SPECS: LazyLock<Vec<LayoutSpec>> = LazyLock::new(|| parse_doc(BUILTIN).expect("built-in layouts parse"));

/// The built-in layouts, in picker order. `agents` is the default.
pub fn builtins() -> &'static [LayoutSpec] {
    &SPECS
}

pub fn is_builtin(id: &str) -> bool {
    SPECS.iter().any(|s| s.id == id)
}

/// Parse a user doc (hc `doc.get donut.layouts` → `value`). Null means no user layouts. User
/// layouts may not reuse a built-in id.
pub fn user_layouts(value: &serde_json::Value) -> Result<Vec<LayoutSpec>, SpecError> {
    if value.is_null() {
        return Ok(vec![]);
    }
    let specs = crate::spec::parse_value(value)?;
    if let Some((i, s)) = specs.iter().enumerate().find(|(_, s)| is_builtin(&s.id)) {
        return Err(SpecError { path: format!("layouts[{i}].id"), why: format!("{:?} is a built-in layout", s.id) });
    }
    Ok(specs)
}
