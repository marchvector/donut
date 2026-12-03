//! The layout spec model and the strict parser for the `donut.layouts` hc doc.
//!
//! A doc is untrusted (anything on the host can `doc.set` it), so parsing is strict: a size cap
//! before parsing, a nesting-depth cap after, unknown fields refused at every level, every string
//! bounded and free of control/bidi characters, and any bad spec refuses the whole doc.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

/// The doc format version this build understands.
pub const DOC_VERSION: u64 = 1;
/// Largest doc accepted, in bytes of JSON.
pub const MAX_DOC_BYTES: usize = 64 * 1024;
/// Deepest JSON nesting accepted (a full doc needs 5: doc → layouts → spec → filter → labels).
pub const MAX_DEPTH: usize = 6;
/// Most user layouts in one doc.
pub const MAX_LAYOUTS: usize = 32;
const MAX_LIST: usize = 16;
const MAX_NAME: usize = 64;
const MAX_DESCRIPTION: usize = 200;
const MAX_LABEL_KEY: usize = 64;
const MAX_LABEL_VALUE: usize = 256;
const MAX_PATH: usize = 1024;
pub const MAX_TAIL_LINES: u32 = 50;
pub const DEFAULT_TAIL_LINES: u32 = 5;

/// One layout: which terminals, how they are grouped and ordered, and what each card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutSpec {
    /// `[a-z0-9][a-z0-9._-]{0,47}`, unique across built-in and user layouts.
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub style: Style,
    pub filter: Filter,
    pub group_by: GroupBy,
    pub sort: Sort,
    pub card: Card,
    /// Screen lines a `tail` card shows (1..=50).
    pub tail_lines: u32,
    /// Show canonical groups with no items (status groups or board lanes).
    pub empty_groups: bool,
}

/// A rendering hint. Renderers that don't know a style draw it as a grouped list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    List,
    /// Groups as columns (Kanban).
    Board,
    /// Cards in a grid (Wall).
    Grid,
    /// One item at a time, biggest first (Focus).
    Focus,
}

/// What a card shows besides the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// Status dot, state, blocked kind and message.
    Status,
    /// The last `tail_lines` lines of the screen (the renderer reads them with `read_screen`).
    Tail,
    /// The latest transcript bubbles (the renderer reads them with `transcript`).
    Chat,
    /// Turn count, status age and state.
    Metrics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupBy {
    None,
    /// The status state: blocked, working, idle, done, error (then finished/lost terminals).
    Status,
    /// Kanban lanes: blocked, working, idle/done, error (see `board::Lane`).
    Lane,
    /// The value of one hc label; terminals without it fall in a "no <key>" group.
    Label(String),
    /// The hc machine: the address prefix (`lab-box/t9`), or this host.
    Machine,
    /// The herdr-teams team of the member sitting in the terminal (needs the org).
    Team,
    /// The git repository root containing the terminal's cwd (needs a cwd → repo map).
    Repo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Blocked first, then most recently changed (the dashboard's order).
    Status,
    Recent,
    Name,
    Address,
}

/// Every set condition must hold (AND). Unset conditions match everything.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter {
    /// Only agents (`true`) or only non-agents (`false`).
    pub agents: Option<bool>,
    /// Status states to keep; a terminal with no status counts as `idle`.
    pub status: Vec<String>,
    /// hc terminal states to keep; empty means `["live"]`.
    pub states: Vec<String>,
    /// Labels that must equal the given value.
    pub labels: BTreeMap<String, String>,
    /// Labels that must exist, with any value.
    pub has_labels: Vec<String>,
    /// The cwd must be this directory or below it.
    pub cwd_prefix: Option<String>,
    /// Only this machine; `local` is this host.
    pub machine: Option<String>,
}

/// Why a doc or spec was refused. `path` names the offending field (`layouts[2].group_by`).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{path}: {why}")]
pub struct SpecError {
    pub path: String,
    pub why: String,
}

fn err(path: impl Into<String>, why: impl Into<String>) -> SpecError {
    SpecError { path: path.into(), why: why.into() }
}

// ------------------------------------------------------------------ wire shape

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDoc {
    version: u64,
    #[serde(default)]
    layouts: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpec {
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    style: Option<String>,
    #[serde(default)]
    filter: Option<RawFilter>,
    #[serde(default)]
    group_by: Option<String>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    card: Option<String>,
    #[serde(default)]
    tail_lines: Option<u32>,
    #[serde(default)]
    empty_groups: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawFilter {
    #[serde(default)]
    agents: Option<bool>,
    #[serde(default)]
    status: Vec<String>,
    #[serde(default)]
    states: Vec<String>,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    has_labels: Vec<String>,
    #[serde(default)]
    cwd_prefix: Option<String>,
    #[serde(default)]
    machine: Option<String>,
}

// ------------------------------------------------------------------ parsing

/// Parse a `donut.layouts` doc from JSON text. The whole doc is refused if any part is bad.
pub fn parse_doc(text: &str) -> Result<Vec<LayoutSpec>, SpecError> {
    if text.len() > MAX_DOC_BYTES {
        return Err(err("$", format!("doc is {} bytes; the limit is {MAX_DOC_BYTES}", text.len())));
    }
    // serde_json refuses nesting past 128 on its own, so a hostile doc can't blow the stack.
    let v: Value = serde_json::from_str(text).map_err(|e| err("$", format!("not JSON: {e}")))?;
    parse_value(&v)
}

/// Parse a doc that arrived already decoded (hc `doc.get` returns `value` as JSON). A string
/// value is taken as JSON text.
pub fn parse_value(v: &Value) -> Result<Vec<LayoutSpec>, SpecError> {
    if let Value::String(s) = v {
        return parse_doc(s);
    }
    let size = serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX);
    if size > MAX_DOC_BYTES {
        return Err(err("$", format!("doc is {size} bytes; the limit is {MAX_DOC_BYTES}")));
    }
    if depth(v) > MAX_DEPTH {
        return Err(err("$", format!("nested deeper than {MAX_DEPTH}")));
    }
    let raw: RawDoc = serde_json::from_value(v.clone()).map_err(|e| err("$", e.to_string()))?;
    if raw.version != DOC_VERSION {
        return Err(err("version", format!("version {} is not supported (this app reads {DOC_VERSION})", raw.version)));
    }
    if raw.layouts.len() > MAX_LAYOUTS {
        return Err(err("layouts", format!("{} layouts; the limit is {MAX_LAYOUTS}", raw.layouts.len())));
    }
    let mut out: Vec<LayoutSpec> = Vec::with_capacity(raw.layouts.len());
    for (i, l) in raw.layouts.iter().enumerate() {
        let path = format!("layouts[{i}]");
        let spec = parse_spec(l, &path)?;
        if out.iter().any(|o| o.id == spec.id) {
            return Err(err(format!("{path}.id"), format!("duplicate id {:?}", spec.id)));
        }
        out.push(spec);
    }
    Ok(out)
}

/// Parse and validate one spec object.
pub fn parse_spec(v: &Value, path: &str) -> Result<LayoutSpec, SpecError> {
    if depth(v) > MAX_DEPTH {
        return Err(err(path, format!("nested deeper than {MAX_DEPTH}")));
    }
    let raw: RawSpec = serde_json::from_value(v.clone()).map_err(|e| err(path, e.to_string()))?;
    let p = |f: &str| format!("{path}.{f}");
    if !is_id(&raw.id) {
        return Err(err(p("id"), "must be 1-48 of a-z 0-9 . _ - starting with a letter or digit"));
    }
    let name = text(&raw.name, MAX_NAME, &p("name"))?;
    let description = raw.description.as_deref().map(|d| text(d, MAX_DESCRIPTION, &p("description"))).transpose()?;
    let style = match raw.style.as_deref().unwrap_or("list") {
        "list" => Style::List,
        "board" => Style::Board,
        "grid" => Style::Grid,
        "focus" => Style::Focus,
        o => return Err(err(p("style"), format!("unknown style {:?} (list, board, grid, focus)", clip(o)))),
    };
    let card = match raw.card.as_deref().unwrap_or("status") {
        "status" => Card::Status,
        "tail" => Card::Tail,
        "chat" => Card::Chat,
        "metrics" => Card::Metrics,
        o => return Err(err(p("card"), format!("unknown card {:?} (status, tail, chat, metrics)", clip(o)))),
    };
    let sort = match raw.sort.as_deref().unwrap_or("status") {
        "status" => Sort::Status,
        "recent" => Sort::Recent,
        "name" => Sort::Name,
        "address" => Sort::Address,
        o => return Err(err(p("sort"), format!("unknown sort {:?} (status, recent, name, address)", clip(o)))),
    };
    let group_by = parse_group_by(raw.group_by.as_deref().unwrap_or("none")).map_err(|why| err(p("group_by"), why))?;
    let tail_lines = match raw.tail_lines {
        None => DEFAULT_TAIL_LINES,
        Some(n) if (1..=MAX_TAIL_LINES).contains(&n) => n,
        Some(n) => return Err(err(p("tail_lines"), format!("{n} is outside 1..={MAX_TAIL_LINES}"))),
    };
    let filter = parse_filter(raw.filter.unwrap_or_default(), &p("filter"))?;
    Ok(LayoutSpec { id: raw.id, name, description, style, filter, group_by, sort, card, tail_lines, empty_groups: raw.empty_groups.unwrap_or(false) })
}

/// `none | status | lane | label:<key> | machine | team | repo`.
pub fn parse_group_by(s: &str) -> Result<GroupBy, String> {
    Ok(match s {
        "none" => GroupBy::None,
        "status" => GroupBy::Status,
        "lane" => GroupBy::Lane,
        "machine" => GroupBy::Machine,
        "team" => GroupBy::Team,
        "repo" => GroupBy::Repo,
        _ => match s.strip_prefix("label:") {
            Some(k) if is_label_key(k) => GroupBy::Label(k.to_owned()),
            Some(_) => return Err("label key must be 1-64 printable characters".into()),
            None => return Err(format!("unknown group_by {:?} (none, status, lane, label:<key>, machine, team, repo)", clip(s))),
        },
    })
}

fn parse_filter(f: RawFilter, path: &str) -> Result<Filter, SpecError> {
    let p = |k: &str| format!("{path}.{k}");
    let words = |list: Vec<String>, k: &str| -> Result<Vec<String>, SpecError> {
        if list.len() > MAX_LIST {
            return Err(err(p(k), format!("more than {MAX_LIST} entries")));
        }
        for w in &list {
            if !is_word(w) {
                return Err(err(p(k), format!("{:?} must be 1-24 of a-z _ -", clip(w))));
            }
        }
        Ok(list)
    };
    let status = words(f.status, "status")?;
    let states = words(f.states, "states")?;
    if f.labels.len() > MAX_LIST {
        return Err(err(p("labels"), format!("more than {MAX_LIST} entries")));
    }
    for (k, v) in &f.labels {
        if !is_label_key(k) {
            return Err(err(p("labels"), "label key must be 1-64 printable characters"));
        }
        if v.chars().count() > MAX_LABEL_VALUE || !v.chars().all(printable) {
            return Err(err(format!("{path}.labels.{}", clip(k)), "value must be at most 256 printable characters"));
        }
    }
    if f.has_labels.len() > MAX_LIST {
        return Err(err(p("has_labels"), format!("more than {MAX_LIST} entries")));
    }
    if !f.has_labels.iter().all(|k| is_label_key(k)) {
        return Err(err(p("has_labels"), "label key must be 1-64 printable characters"));
    }
    if let Some(c) = &f.cwd_prefix {
        if !c.starts_with('/') || c.len() > MAX_PATH || !c.chars().all(printable) {
            return Err(err(p("cwd_prefix"), "must be an absolute path of printable characters, at most 1024 bytes"));
        }
    }
    if let Some(m) = &f.machine {
        if m != "local" && !is_machine(m) {
            return Err(err(p("machine"), "must be `local` or a machine name (a-z A-Z 0-9 . _ -)"));
        }
    }
    Ok(Filter {
        agents: f.agents,
        status,
        states,
        labels: f.labels,
        has_labels: f.has_labels,
        cwd_prefix: f.cwd_prefix.map(|c| if c.len() > 1 { c.trim_end_matches('/').to_owned() } else { c }),
        machine: f.machine,
    })
}

// ------------------------------------------------------------------ checks

pub fn is_id(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
        && s.as_bytes()[0].is_ascii_alphanumeric()
}

fn is_word(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || matches!(b, b'_' | b'-'))
}

fn is_label_key(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_LABEL_KEY && s.chars().all(|c| printable(c) && !c.is_whitespace())
}

pub(crate) fn is_machine(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !s.starts_with(['-', '.'])
}

/// Visible text: no C0/C1 controls, no bidi overrides or zero-width tricks.
pub fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// A required human string: trimmed, non-empty, bounded, printable.
fn text(s: &str, max: usize, path: &str) -> Result<String, SpecError> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > max || !t.chars().all(printable) {
        return Err(err(path, format!("must be 1-{max} printable characters")));
    }
    Ok(t.to_owned())
}

/// Echo at most a little of a bad value back in an error.
fn clip(s: &str) -> String {
    s.chars().filter(|&c| printable(c)).take(32).collect()
}

/// JSON nesting depth: scalars are 0, `{}`/`[]` are 1. Iterative, so hostile input can't recurse.
pub fn depth(v: &Value) -> usize {
    let mut max = 0;
    let mut stack = vec![(v, 0usize)];
    while let Some((v, d)) = stack.pop() {
        match v {
            Value::Array(a) => {
                max = max.max(d + 1);
                stack.extend(a.iter().map(|x| (x, d + 1)));
            }
            Value::Object(o) => {
                max = max.max(d + 1);
                stack.extend(o.values().map(|x| (x, d + 1)));
            }
            _ => {}
        }
    }
    max
}

impl GroupBy {
    /// The wire form (`label:<key>` etc.).
    pub fn as_wire(&self) -> String {
        match self {
            GroupBy::None => "none".into(),
            GroupBy::Status => "status".into(),
            GroupBy::Lane => "lane".into(),
            GroupBy::Label(k) => format!("label:{k}"),
            GroupBy::Machine => "machine".into(),
            GroupBy::Team => "team".into(),
            GroupBy::Repo => "repo".into(),
        }
    }
}
