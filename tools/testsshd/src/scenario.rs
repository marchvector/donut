//! Scenarios (issue #17): one JSON file describing everything the app reads from a host: the hc
//! terminal table and its event timeline, hc docs and templates, the SFTP sandbox's files, real
//! temp git repos, and the mosh shell. Schema: docs/TESTING.md. Built-ins live in
//! `tools/testsshd/scenarios/<name>.json`.
//!
//! Loading is strict: unknown keys, bad addresses, events for unknown terminals, paths that
//! escape the sandbox, and unknown generators are all refused with the JSON path of the problem.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Map, Value};

/// Where the built-in scenarios live.
pub const BUILTIN_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/scenarios");

/// The scenarios shipped with testsshd.
pub fn builtin_names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(BUILTIN_DIR)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The fixed time scenario timestamps are relative to when they say `{"$gen": "now_ms"}`.
fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

/// This Mac's UTC offset in minutes right now. The simulators and the emulator take the Mac's
/// time zone, and the apps sum spend by the device's local day (`donut_org::Window`), so a
/// generated spend.json must key its days the same way.
pub fn local_offset_min() -> i32 {
    let t = (now_ms() / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r only writes the tm it is given.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    (tm.tm_gmtoff / 60) as i32
}

/// `{"$gen": "spend"}`: `tokens` a day for each member, on yesterday, today and tomorrow as days
/// local to `offset_min` (so a 7-day view counts two of them, whatever the time of day).
pub fn gen_spend(members: &[(String, u64)], now: i64, offset_min: i32) -> Value {
    let mut out = Map::new();
    for (i, (id, n)) in members.iter().enumerate() {
        let days: Map<String, Value> = (-1..=1)
            .map(|d| (donut_org::day_key(now + d * donut_org::DAY_MS, offset_min), json!({"input": n, "output": 0, "cacheRead": 0, "cacheWrite": 0})))
            .collect();
        out.insert(id.clone(), json!({"session": format!("00000000-0000-4000-8000-{:012}", i + 1), "days": days}));
    }
    json!({"v": 1, "at": "2026-12-02T10:00:00.000Z", "members": out, "cursors": {}})
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err<T>(msg: impl Into<String>) -> Result<T, Error> {
    Err(Error(msg.into()))
}

// ------------------------------------------------------------------ schema

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    description: String,
    /// Wipe the sandbox before materialising (default true).
    #[serde(default = "yes")]
    fresh: bool,
    #[serde(default)]
    hc: Option<RawHc>,
    #[serde(default)]
    files: Vec<FileSpec>,
    #[serde(default)]
    repos: Vec<RepoSpec>,
    #[serde(default)]
    git: BTreeMap<String, String>,
    #[serde(default)]
    mosh: MoshSpec,
    /// Facts tests may check (free-form; see docs/TESTING.md).
    #[serde(default)]
    expect: Value,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHc {
    #[serde(default)]
    terminals: Vec<Value>,
    #[serde(default = "default_seq")]
    seq: u64,
    #[serde(default)]
    machines: Option<Value>,
    #[serde(default)]
    timeline: Vec<Value>,
    #[serde(default)]
    docs: BTreeMap<String, Value>,
    #[serde(default)]
    templates: Option<Value>,
    #[serde(default = "yes")]
    refuse_send_when_blocked: bool,
    /// `terminal.read` text starts with a `fake screen of <address>` line (default true; tests
    /// look for it). The store scenario turns it off so wall cards show only the screen.
    #[serde(default = "yes")]
    screen_header: bool,
    #[serde(default)]
    endless_line: Option<EndlessLine>,
    /// Protocol generations this hc speaks (default `[1]`): a `hello` asking for another is
    /// refused with `unsupported_generation` (or, without `refuse_generation`, answered with the
    /// newest one it has, like an hc that predates the parameter).
    #[serde(default = "gen_one")]
    generations: Vec<u64>,
    #[serde(default = "yes")]
    refuse_generation: bool,
    /// Extra fields merged into the `hello` result (what a newer hc adds).
    #[serde(default)]
    hello: Option<Value>,
}

fn gen_one() -> Vec<u64> {
    vec![1]
}

fn default_seq() -> u64 {
    100
}

/// After answering `after`, stream `bytes` bytes with no newline on that hc channel.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EndlessLine {
    pub after: String,
    pub bytes: u64,
}

/// A file in the SFTP sandbox: exactly one of `text`, `json`, `symlink`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    pub path: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub json: Option<Value>,
    #[serde(default)]
    pub symlink: Option<String>,
    /// Leave an existing file alone (the app may have edited it).
    #[serde(default)]
    pub keep: bool,
    /// Unix permissions as an octal string ("0750"), set on every start (text and json only).
    #[serde(default)]
    pub mode: Option<String>,
}

/// A file spec's mode: octal digits only, permission bits only.
pub fn parse_mode(m: &str) -> Option<u32> {
    if m.is_empty() || m.len() > 5 || !m.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return None;
    }
    u32::from_str_radix(m, 8).ok().filter(|v| *v <= 0o7777)
}

/// A real git repository built in the sandbox with `git`.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RepoSpec {
    pub path: String,
    #[serde(default = "main_branch")]
    pub branch: String,
    pub commits: Vec<Commit>,
    /// Uncommitted changes left in the working tree: path → new text, or null to delete.
    #[serde(default)]
    pub worktree: BTreeMap<String, Option<String>>,
}

fn main_branch() -> String {
    "main".into()
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub message: String,
    /// path → text, or null to delete.
    pub files: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct MoshSpec {
    /// The `/bin/sh -c` script mosh-server runs (default: a banner, then `cat`).
    #[serde(default)]
    pub shell: Option<String>,
    /// On every resize, the shell prints an xterm resize request and this many bytes.
    #[serde(default)]
    pub resize_flood: Option<u64>,
}

pub const DEFAULT_MOSH_SHELL: &str = "printf 'donut mosh ok\\n'; stty -echo; cat";

// ------------------------------------------------------------------ loaded form

/// One timeline step, `at_ms` after the connection's first `events.subscribe`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub at_ms: u64,
    pub what: StepKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    /// An hc event. `drop`: applied and given a seq, but never sent (a missed-event gap).
    Event { terminal: String, kind: String, data: Value, drop: bool, screen: Option<String> },
    /// A heartbeat carrying the current seq (reveals a gap at the end of a timeline).
    Heartbeat,
    /// A line sent exactly as given (an hc notification this client has never heard of).
    Raw(Value),
    /// hc restarts (issue #22): every `hc connect` channel of the connection ends, and the new
    /// core numbers its events from `seq`. `renumber` gives terminals new addresses (a core whose
    /// state was wiped).
    Restart { seq: u64, renumber: BTreeMap<String, String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hc {
    /// Full hc terminal objects, in order.
    pub terminals: Vec<Value>,
    pub seq: u64,
    pub machines: Option<Value>,
    /// terminal.read text by address.
    pub screens: HashMap<String, String>,
    pub timeline: Vec<Step>,
    pub docs: BTreeMap<String, Value>,
    /// The `templates.list` result.
    pub templates: Value,
    pub refuse_send_when_blocked: bool,
    pub screen_header: bool,
    pub endless_line: Option<EndlessLine>,
    pub generations: Vec<u64>,
    pub refuse_generation: bool,
    /// Extra `hello` result fields.
    pub hello: Map<String, Value>,
}

/// What hc answers a `hello`.
#[derive(Debug, Clone, PartialEq)]
pub enum Hello {
    Ok(Value),
    /// The hc error kind (`unsupported_generation`).
    Refused(&'static str),
}

impl Hc {
    /// The answer to a `hello` asking for generation `asked` (None: the client named none).
    pub fn hello(&self, asked: Option<u64>) -> Hello {
        let newest = self.generations.iter().copied().max().unwrap_or(1);
        let generation = match asked {
            Some(g) if self.generations.contains(&g) => g,
            Some(_) if self.refuse_generation => return Hello::Refused("unsupported_generation"),
            _ => newest,
        };
        let mut r = json!({"generation": generation, "version": "fake", "framed": false});
        for (k, v) in &self.hello {
            r[k] = v.clone();
        }
        Hello::Ok(r)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub name: String,
    pub description: String,
    pub fresh: bool,
    /// None: no hc on this host (`hc connect` fails like a missing command).
    pub hc: Option<Hc>,
    pub files: Vec<FileSpec>,
    pub repos: Vec<RepoSpec>,
    /// Fake git roots: a dir prefix (outside the sandbox) → its branch.
    pub git: BTreeMap<String, String>,
    pub mosh: MoshSpec,
    /// What the scenario promises a client sees (counts, names); free-form, read by tests.
    pub expect: Value,
}

// ------------------------------------------------------------------ loading

/// Resolve `spec` (a built-in name, or a path to a .json file; `name#host` picks one host of a
/// multi-host scenario) and load it for a sandbox at `sandbox`.
pub fn load(spec: &str, sandbox: &Path) -> Result<Scenario, Error> {
    let (file, host) = match spec.split_once('#') {
        Some((f, h)) => (f, Some(h)),
        None => (spec, None),
    };
    let path = if file.ends_with(".json") || file.contains('/') {
        PathBuf::from(file)
    } else {
        Path::new(BUILTIN_DIR).join(format!("{file}.json"))
    };
    let text = std::fs::read_to_string(&path).map_err(|e| {
        Error(format!("scenario {file}: {e} (built-ins: {})", builtin_names().join(", ")))
    })?;
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or(file).to_owned();
    let name = match host {
        Some(h) => format!("{name}#{h}"),
        None => name,
    };
    load_str(&name, &text, path.parent().unwrap_or(Path::new(".")), host, sandbox)
}

/// Load scenario JSON `text`. `dir` resolves `$file` references; `host` picks one of `hosts`.
pub fn load_str(name: &str, text: &str, dir: &Path, host: Option<&str>, sandbox: &Path) -> Result<Scenario, Error> {
    let mut v: Value = serde_json::from_str(text).map_err(|e| Error(format!("{name}: not JSON: {e}")))?;
    let o = v.as_object_mut().ok_or_else(|| Error(format!("{name}: a scenario is a JSON object")))?;
    o.remove("$schema");
    o.remove("name");
    match (o.remove("hosts"), host) {
        (Some(Value::Object(hosts)), Some(h)) => {
            let Some(Value::Object(over)) = hosts.get(h) else {
                return err(format!("{name}: no host {h:?} (hosts: {})", hosts.keys().cloned().collect::<Vec<_>>().join(", ")));
            };
            for (k, val) in over {
                o.insert(k.clone(), val.clone());
            }
        }
        (Some(Value::Object(hosts)), None) => {
            return err(format!("{name}: a multi-host scenario; pick one host with #name ({})", hosts.keys().cloned().collect::<Vec<_>>().join(", ")))
        }
        (Some(_), _) => return err(format!("{name}.hosts: must be an object of host name → overrides")),
        (None, Some(h)) => return err(format!("{name}: has no hosts, so #{h} means nothing")),
        (None, None) => {}
    }
    let sandbox_str = sandbox.to_str().ok_or_else(|| Error("sandbox path isn't UTF-8".into()))?;
    expand(&mut v, dir, sandbox_str, name)?;
    let raw: Raw = serde_path_to_error::deserialize(v).map_err(|e| Error(format!("{name}.{}: {}", e.path(), e.inner())))?;
    build(name, raw)
}

/// Expand `{"$file": …}`, `{"$json_file": …}`, `{"$gen": …}` and `${SANDBOX}` in place.
fn expand(v: &mut Value, dir: &Path, sandbox: &str, at: &str) -> Result<(), Error> {
    match v {
        Value::String(s) if s.contains("${SANDBOX}") => *s = s.replace("${SANDBOX}", sandbox),
        Value::Array(a) => {
            for (i, x) in a.iter_mut().enumerate() {
                expand(x, dir, sandbox, &format!("{at}[{i}]"))?;
            }
        }
        Value::Object(o) if o.keys().any(|k| k.starts_with('$')) && o.keys().any(|k| k == "$file" || k == "$json_file" || k == "$gen") => {
            *v = directive(o, dir, sandbox, at)?;
        }
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                expand(x, dir, sandbox, &format!("{at}.{k}"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn rel_file(dir: &Path, p: &str, at: &str) -> Result<PathBuf, Error> {
    if Path::new(p).is_absolute() {
        return err(format!("{at}: $file paths are relative to the scenario, not absolute: {p}"));
    }
    Ok(dir.join(p))
}

fn directive(o: &Map<String, Value>, dir: &Path, sandbox: &str, at: &str) -> Result<Value, Error> {
    let only = |keys: &[&str]| -> Result<(), Error> {
        match o.keys().find(|k| !keys.contains(&k.as_str())) {
            Some(k) => err(format!("{at}: unknown key {k:?} next to a directive")),
            None => Ok(()),
        }
    };
    if let Some(p) = o.get("$file") {
        only(&["$file"])?;
        let p = p.as_str().ok_or_else(|| Error(format!("{at}.$file: a path string")))?;
        let f = rel_file(dir, p, at)?;
        return std::fs::read_to_string(&f).map(Value::String).map_err(|e| Error(format!("{at}.$file {p}: {e}")));
    }
    if let Some(p) = o.get("$json_file") {
        only(&["$json_file"])?;
        let p = p.as_str().ok_or_else(|| Error(format!("{at}.$json_file: a path string")))?;
        let f = rel_file(dir, p, at)?;
        let text = std::fs::read_to_string(&f).map_err(|e| Error(format!("{at}.$json_file {p}: {e}")))?;
        let mut v: Value = serde_json::from_str(&text).map_err(|e| Error(format!("{at}.$json_file {p}: {e}")))?;
        expand(&mut v, f.parent().unwrap_or(dir), sandbox, at)?;
        return Ok(v);
    }
    let gen = o.get("$gen").and_then(Value::as_str).ok_or_else(|| Error(format!("{at}.$gen: a generator name")))?;
    let num = |k: &str, max: u64| -> Result<u64, Error> {
        let n = o.get(k).and_then(Value::as_u64).ok_or_else(|| Error(format!("{at}: $gen {gen} needs a whole number {k}")))?;
        if n > max {
            return err(format!("{at}.{k}: {n} is over the cap {max}"));
        }
        Ok(n)
    };
    match gen {
        "repeat" => {
            only(&["$gen", "text", "times"])?;
            let t = o.get("text").and_then(Value::as_str).ok_or_else(|| Error(format!("{at}: $gen repeat needs text")))?;
            let times = num("times", 64 << 20)?;
            if t.len() as u64 * times > 64 << 20 {
                return err(format!("{at}: $gen repeat makes over 64 MiB"));
            }
            Ok(Value::String(t.repeat(times as usize)))
        }
        "now_ms" => {
            only(&["$gen", "offset_ms"])?;
            let off = o.get("offset_ms").map(|v| v.as_i64().ok_or_else(|| Error(format!("{at}.offset_ms: a number")))).transpose()?.unwrap_or(0);
            Ok(json!(now_ms() + off))
        }
        "spend" => {
            only(&["$gen", "members"])?;
            let members = o.get("members").and_then(Value::as_object).ok_or_else(|| Error(format!("{at}: $gen spend needs members {{id: tokens a day}}")))?;
            let members = members
                .iter()
                .map(|(id, n)| Ok((id.clone(), n.as_u64().ok_or_else(|| Error(format!("{at}.members.{id}: tokens a day, a whole number")))?)))
                .collect::<Result<Vec<_>, Error>>()?;
            Ok(gen_spend(&members, now_ms(), local_offset_min()))
        }
        "deep-org" => {
            only(&["$gen", "depth"])?;
            let depth = num("depth", 100_000)?;
            let mut teams = Map::new();
            let mut members = Map::new();
            for i in 0..depth {
                let parent = if i == 0 { Value::Null } else { json!(format!("deep-{}", i - 1)) };
                let lead = format!("m-deep-{i}");
                teams.insert(format!("deep-{i}"), json!({"parent": parent, "lead": lead, "deputy": null, "about": format!("Level {i}")}));
                members.insert(lead, json!({"kind": "agent", "name": format!("Deep {i}"), "team": format!("deep-{i}"), "state": "active"}));
            }
            Ok(json!({"version": 3, "teams": teams, "members": members,
                "companies": {"deep": {"name": "Deep Co", "root": "deep-0", "partners": []}}}))
        }
        "fleet" => {
            only(&["$gen", "terminals", "agents", "blocked"])?;
            let n = num("terminals", 10_000)?;
            let agents = num("agents", n)?;
            let blocked = num("blocked", agents)?;
            Ok(Value::Array((1..=n).map(|i| fleet_terminal(i, agents, blocked)).collect()))
        }
        "churn" => {
            only(&["$gen", "agents", "events", "start_ms", "every_ms"])?;
            let agents = num("agents", 10_000)?.max(1);
            let events = num("events", 100_000)?;
            let (start, every) = (num("start_ms", 3_600_000)?, num("every_ms", 60_000)?);
            Ok(Value::Array((0..events).map(|k| churn_step(k, agents, start + k * every)).collect()))
        }
        _ => err(format!("{at}: unknown generator {gen:?} (repeat, now_ms, spend, deep-org, fleet, churn)")),
    }
}

/// Terminal `i` (1-based, address `t<i>`) of a generated fleet: the first `agents` are Claude
/// agents (the first `blocked` of them blocked on a question), the rest plain shells.
fn fleet_terminal(i: u64, agents: u64, blocked: u64) -> Value {
    let cwd = format!("/home/fake/proj-{:02}", i % 25);
    if i > agents {
        return json!({"address": format!("t{i}"), "cwd": cwd, "screen_text": format!("shell {i}\n$ ")});
    }
    let status = if i <= blocked {
        json!({"state": "blocked", "app": "claude", "kind": "question", "msg": format!("Question {i}")})
    } else {
        let state = ["working", "idle", "done"][(i % 3) as usize];
        json!({"state": state, "app": "claude"})
    };
    json!({"address": format!("t{i}"), "name": format!("agent-{i:04}"), "agent": true, "cwd": cwd, "status": status,
           "status_ms": 1763800000000u64 + i * 1000, "turn": i % 17, "labels": {"fleet.index": i.to_string()},
           "screen_text": format!("agent {i} at work\n> ")})
}

/// Step `k` of a churn timeline: agents cycle working, idle, blocked on a question, …
fn churn_step(k: u64, agents: u64, at_ms: u64) -> Value {
    let t = format!("t{}", 1 + (k * 7) % agents);
    match k % 3 {
        0 => json!({"at_ms": at_ms, "terminal": t, "status": "working"}),
        1 => json!({"at_ms": at_ms, "terminal": t, "status": "idle"}),
        _ => json!({"at_ms": at_ms, "terminal": t, "status": "blocked", "kind": "question", "msg": format!("churn {k}")}),
    }
}

/// A sandbox-relative path: not absolute, no `..`, not empty.
fn check_rel(p: &str, at: &str) -> Result<(), Error> {
    let path = Path::new(p);
    if p.is_empty() || path.is_absolute() || path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return err(format!("{at}: {p:?} must be a relative path inside the sandbox (no .., not absolute)"));
    }
    Ok(())
}

/// Fill in what hc always sends, and expand the shorthands (`status: "working"`, `agent: true`,
/// `screen_text`). Returns the terminal and its screen text.
fn normalize_terminal(t: &Value, at: &str) -> Result<(Value, Option<String>), Error> {
    let mut o = t.as_object().cloned().ok_or_else(|| Error(format!("{at}: a terminal is an object")))?;
    let addr = o.get("address").and_then(Value::as_str).ok_or_else(|| Error(format!("{at}.address: required")))?.to_owned();
    if !donut_hc::is_address(&addr) {
        return err(format!("{at}.address: {addr:?} isn't an hc address"));
    }
    let screen = match o.remove("screen_text") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(_) => return err(format!("{at}.screen_text: a string")),
    };
    let agent = match o.remove("agent") {
        None => false,
        Some(Value::Bool(b)) => b,
        Some(_) => return err(format!("{at}.agent: true or false")),
    };
    if let Some(Value::String(state)) = o.get("status") {
        let state = state.clone();
        o.insert("status".into(), json!({"state": state, "app": "claude"}));
    }
    if let Some(s) = o.get("status") {
        if !s.is_null() && s.get("state").and_then(Value::as_str).is_none() {
            return err(format!("{at}.status: a state word or an object with a state"));
        }
    }
    let cwd = o.get("cwd").cloned().unwrap_or(json!("/home/fake"));
    if agent && !o.contains_key("foreground") {
        o.insert("foreground".into(), json!({"pid": 4000, "name": "2.1.330", "argv": ["claude"], "cwd": cwd}));
    }
    let defaults = [
        ("name", Value::Null),
        ("labels", json!({})),
        ("argv", json!(["zsh"])),
        ("cwd", cwd),
        ("state", json!("live")),
        ("created_ms", json!(1763800000000u64)),
        ("screen", json!("exact")),
        ("cols", json!(120)),
        ("rows", json!(40)),
        ("pid", json!(1000)),
        ("status", Value::Null),
        ("turn", json!(0)),
    ];
    for (k, v) in defaults {
        o.entry(k).or_insert(v);
    }
    if !o["labels"].is_object() || o["labels"].as_object().unwrap().values().any(|v| !v.is_string()) {
        return err(format!("{at}.labels: an object of strings"));
    }
    Ok((Value::Object(o), screen))
}

const EVENT_KINDS: &[&str] = &["status", "turn", "title", "labels", "finished", "lost", "restarted", "size", "keep", "created", "removed", "doc"];

fn parse_step(v: &Value, at: &str, known: &mut Vec<String>) -> Result<Step, Error> {
    let o = v.as_object().ok_or_else(|| Error(format!("{at}: a timeline step is an object")))?;
    const KEYS: &[&str] =
        &["at_ms", "terminal", "type", "data", "drop", "status", "kind", "msg", "screen_text", "heartbeat", "note", "future", "raw", "hc_restart"];
    if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return err(format!("{at}: unknown key {k:?}"));
    }
    let at_ms = o.get("at_ms").and_then(Value::as_u64).ok_or_else(|| Error(format!("{at}.at_ms: required, milliseconds after subscribe")))?;
    if o.get("heartbeat").and_then(Value::as_bool) == Some(true) {
        return Ok(Step { at_ms, what: StepKind::Heartbeat });
    }
    if let Some(r) = o.get("raw") {
        if !r.is_object() {
            return err(format!("{at}.raw: a JSON object (sent as one line)"));
        }
        return Ok(Step { at_ms, what: StepKind::Raw(r.clone()) });
    }
    if let Some(r) = o.get("hc_restart") {
        let r = r.as_object().ok_or_else(|| Error(format!("{at}.hc_restart: an object {{seq, renumber}}")))?;
        if let Some(k) = r.keys().find(|k| !["seq", "renumber"].contains(&k.as_str())) {
            return err(format!("{at}.hc_restart: unknown key {k:?}"));
        }
        let seq = r.get("seq").map(|s| s.as_u64().ok_or_else(|| Error(format!("{at}.hc_restart.seq: a whole number")))).transpose()?.unwrap_or(1);
        let mut renumber = BTreeMap::new();
        for (old, new) in r.get("renumber").and_then(Value::as_object).into_iter().flatten() {
            let new = new.as_str().filter(|n| donut_hc::is_address(n)).ok_or_else(|| Error(format!("{at}.hc_restart.renumber.{old}: an hc address")))?;
            if !known.iter().any(|k| k == old) {
                return err(format!("{at}.hc_restart.renumber: {old:?} isn't a terminal of this scenario (yet)"));
            }
            renumber.insert(old.clone(), new.to_owned());
        }
        known.extend(renumber.values().cloned());
        return Ok(Step { at_ms, what: StepKind::Restart { seq, renumber } });
    }
    let screen = match o.get("screen_text") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return err(format!("{at}.screen_text: a string")),
    };
    let drop = o.get("drop").and_then(Value::as_bool).unwrap_or(false);
    let (kind, data) = if let Some(state) = o.get("status") {
        let state = state.as_str().ok_or_else(|| Error(format!("{at}.status: a state word")))?;
        let mut st = json!({"state": state, "app": "claude"});
        for k in ["kind", "msg"] {
            if let Some(x) = o.get(k) {
                st[k] = x.clone();
            }
        }
        ("status".to_owned(), json!({"status": st}))
    } else {
        let kind = o.get("type").and_then(Value::as_str).ok_or_else(|| Error(format!("{at}: needs type (or the status shorthand, or heartbeat)")))?;
        // `future: true` marks a type deliberately unknown to today's hc (a newer hc's event).
        if !EVENT_KINDS.contains(&kind) && o.get("future").and_then(Value::as_bool) != Some(true) {
            return err(format!("{at}.type: unknown event type {kind:?} (mark a deliberate one \"future\": true)"));
        }
        (kind.to_owned(), o.get("data").cloned().unwrap_or(Value::Null))
    };
    let (terminal, data) = if kind == "created" {
        let (t, _) = normalize_terminal(&data, &format!("{at}.data"))?;
        let a = t["address"].as_str().unwrap().to_owned();
        if known.contains(&a) {
            return err(format!("{at}: created {a} twice"));
        }
        known.push(a.clone());
        (a, t)
    } else {
        let t = o.get("terminal").and_then(Value::as_str).ok_or_else(|| Error(format!("{at}.terminal: required")))?;
        if !known.iter().any(|k| k == t) {
            return err(format!("{at}.terminal: {t:?} isn't a terminal of this scenario (yet)"));
        }
        (t.to_owned(), data)
    };
    Ok(Step { at_ms, what: StepKind::Event { terminal, kind, data, drop, screen } })
}

fn build(name: &str, raw: Raw) -> Result<Scenario, Error> {
    let hc = match raw.hc {
        None => None,
        Some(h) => {
            let mut terminals = Vec::new();
            let mut screens = HashMap::new();
            let mut known: Vec<String> = Vec::new();
            for (i, t) in h.terminals.iter().enumerate() {
                let (t, screen) = normalize_terminal(t, &format!("{name}.hc.terminals[{i}]"))?;
                let a = t["address"].as_str().unwrap().to_owned();
                if known.contains(&a) {
                    return err(format!("{name}.hc.terminals[{i}].address: {a} appears twice"));
                }
                known.push(a.clone());
                if let Some(s) = screen {
                    screens.insert(a, s);
                }
                terminals.push(t);
            }
            let mut timeline = Vec::new();
            let mut last = 0;
            for (i, s) in h.timeline.iter().enumerate() {
                let at = format!("{name}.hc.timeline[{i}]");
                let step = parse_step(s, &at, &mut known)?;
                if step.at_ms < last {
                    return err(format!("{at}.at_ms: {} is before the step above ({last})", step.at_ms));
                }
                last = step.at_ms;
                timeline.push(step);
            }
            let templates = match h.templates {
                Some(t) => {
                    if !t.get("templates").is_some_and(Value::is_array) {
                        return err(format!("{name}.hc.templates: a templates.list result {{\"templates\": [...]}}"));
                    }
                    t
                }
                None => json!({"templates": []}),
            };
            if h.generations.is_empty() {
                return err(format!("{name}.hc.generations: at least one generation"));
            }
            let hello = match h.hello {
                None => Map::new(),
                Some(Value::Object(m)) => m,
                Some(_) => return err(format!("{name}.hc.hello: an object of extra hello result fields")),
            };
            for k in h.docs.keys() {
                if k.is_empty() || k.len() > 128 {
                    return err(format!("{name}.hc.docs: bad doc name {k:?}"));
                }
            }
            Some(Hc {
                terminals,
                seq: h.seq,
                machines: h.machines,
                screens,
                timeline,
                docs: h.docs,
                templates,
                refuse_send_when_blocked: h.refuse_send_when_blocked,
                screen_header: h.screen_header,
                endless_line: h.endless_line,
                generations: h.generations,
                refuse_generation: h.refuse_generation,
                hello,
            })
        }
    };
    for (i, f) in raw.files.iter().enumerate() {
        let at = format!("{name}.files[{i}]");
        check_rel(&f.path, &format!("{at}.path"))?;
        let n = [f.text.is_some(), f.json.is_some(), f.symlink.is_some()].iter().filter(|b| **b).count();
        if n != 1 {
            return err(format!("{at}: give exactly one of text, json, symlink"));
        }
        if let Some(m) = &f.mode {
            if f.symlink.is_some() {
                return err(format!("{at}.mode: a symlink has no mode of its own"));
            }
            if parse_mode(m).is_none() {
                return err(format!("{at}.mode: {m:?} isn't an octal mode such as \"0750\""));
            }
        }
    }
    for (i, r) in raw.repos.iter().enumerate() {
        let at = format!("{name}.repos[{i}]");
        check_rel(&r.path, &format!("{at}.path"))?;
        if r.commits.is_empty() {
            return err(format!("{at}.commits: at least one commit"));
        }
        if !r.branch.chars().all(|c| c.is_ascii_alphanumeric() || "-_/.".contains(c)) || r.branch.starts_with(['-', '/']) {
            return err(format!("{at}.branch: {:?} isn't a plain branch name", r.branch));
        }
        for (j, c) in r.commits.iter().enumerate() {
            for p in c.files.keys() {
                check_rel(p, &format!("{at}.commits[{j}].files"))?;
            }
        }
        for p in r.worktree.keys() {
            check_rel(p, &format!("{at}.worktree"))?;
        }
    }
    for k in raw.git.keys() {
        if !k.starts_with('/') {
            return err(format!("{name}.git: {k:?} must be an absolute dir"));
        }
    }
    Ok(Scenario { name: name.to_owned(), description: raw.description, fresh: raw.fresh, hc, files: raw.files, repos: raw.repos, git: raw.git, mosh: raw.mosh, expect: raw.expect })
}

// ------------------------------------------------------------------ materialise

/// Marks a directory testsshd made, so a fresh start only ever wipes its own sandboxes.
pub const MARKER: &str = ".donut-testsshd-sandbox";

impl Scenario {
    /// Write the scenario's files and repos into `root` (wiping it first when `fresh` and it is
    /// a sandbox testsshd made).
    pub fn materialise(&self, root: &Path) -> Result<(), Error> {
        let io = |what: &str, e: std::io::Error| Error(format!("{}: {what}: {e}", self.name));
        if self.fresh && root.exists() {
            let empty = std::fs::read_dir(root).map(|mut d| d.next().is_none()).unwrap_or(false);
            if !root.join(MARKER).exists() && !empty {
                return err(format!("{}: refusing to wipe {} (not a testsshd sandbox: no {MARKER})", self.name, root.display()));
            }
            std::fs::remove_dir_all(root).map_err(|e| io("wipe sandbox", e))?;
        }
        std::fs::create_dir_all(root).map_err(|e| io("sandbox", e))?;
        std::fs::write(root.join(MARKER), format!("scenario {}\n", self.name)).map_err(|e| io("marker", e))?;
        for f in &self.files {
            let p = root.join(&f.path);
            if f.keep && (p.exists() || p.symlink_metadata().is_ok()) {
                continue;
            }
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).map_err(|e| io(&f.path, e))?;
            }
            if p.symlink_metadata().is_ok() {
                std::fs::remove_file(&p).map_err(|e| io(&f.path, e))?;
            }
            if let Some(t) = &f.text {
                std::fs::write(&p, t).map_err(|e| io(&f.path, e))?;
            } else if let Some(j) = &f.json {
                std::fs::write(&p, serde_json::to_string_pretty(j).unwrap()).map_err(|e| io(&f.path, e))?;
            } else if let Some(target) = &f.symlink {
                std::os::unix::fs::symlink(target, &p).map_err(|e| io(&f.path, e))?;
            }
            if let Some(mode) = f.mode.as_deref().and_then(parse_mode) {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).map_err(|e| io(&f.path, e))?;
            }
        }
        for r in &self.repos {
            make_repo(&root.join(&r.path), r).map_err(|e| Error(format!("{}: repo {}: {e}", self.name, r.path)))?;
        }
        Ok(())
    }

    /// Every working-tree file of the scenario's repos, as absolute paths (the files the app
    /// may ask a diff of).
    pub fn repo_files(&self, root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for r in &self.repos {
            walk(&root.join(&r.path), &mut out);
        }
        out
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name() == ".git" {
            continue;
        }
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// git with no user/system config (no hooks, signing or templates of the machine's).
fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Donut Test")
        .env("GIT_AUTHOR_EMAIL", "test@donut.invalid")
        .env("GIT_COMMITTER_NAME", "Donut Test")
        .env("GIT_COMMITTER_EMAIL", "test@donut.invalid")
        .env("GIT_AUTHOR_DATE", "2026-12-01T10:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-12-01T10:00:00Z")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr)));
    }
    Ok(())
}

fn apply_files(dir: &Path, files: &BTreeMap<String, Option<String>>) -> Result<(), String> {
    for (p, text) in files {
        let f = dir.join(p);
        match text {
            Some(t) => {
                if let Some(d) = f.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                std::fs::write(&f, t).map_err(|e| e.to_string())?;
            }
            None => {
                let _ = std::fs::remove_file(&f);
            }
        }
    }
    Ok(())
}

fn make_repo(dir: &Path, r: &RepoSpec) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    git(dir, &["init", "-q", "-b", &r.branch])?;
    for c in &r.commits {
        apply_files(dir, &c.files)?;
        git(dir, &["add", "-A"])?;
        git(dir, &["commit", "-q", "--allow-empty", "--no-verify", "-m", &c.message])?;
    }
    apply_files(dir, &r.worktree)
}
