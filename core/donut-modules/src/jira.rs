//! The Jira module's data (#77), modelled on herdr-app's github mod (jira.js / jira-panel.js):
//! your open issues (Mine), the open sprint (Sprint, optionally only some projects) or everything
//! open (All), grouped by status; search by key, text or JQL. Everything comes from Atlassian's
//! `twg` CLI and its own saved login on the host, **read-only**.
//!
//! Every argv is built here and checked by [`is_read_argv`] (the mod's allow-list: only
//! `jira workitem query` and `jira workitem get`, only the flags they need). The argv goes to
//! [`TWG_COMMAND`] on stdin, one argument per line, and the host's login shell (twg finds its
//! login only there) execs twg with it as positional arguments, never joined into a string.
//! What twg answers is untrusted: issues are mapped to a small shape and every field cleaned.

use serde_json::Value;

use crate::work::{clean_line, parse_iso_ms, safe_url, Frame, Problem};

/// The one command the Jira module runs: read twg's argv from stdin (one per line, at most 32),
/// then exec twg in the login shell (bash/zsh/sh: `"$0" "$@"`; fish: `$argv`), falling back to
/// `~/.local/bin/twg`. The frame is [`crate::work`]'s.
///
/// The Jira login that Host setup writes (`~/.config/donut/jira.env`, see
/// [`crate::setup::JIRA_ENV_PATH`]) is loaded first. It is read as data, never sourced: only
/// `TWG_SITE`, `TWG_USER` and `TWG_TOKEN` lines are taken (at most 16 lines), and each value is
/// exported as it is.
pub const TWG_COMMAND: &str = r##"sh -c 'set --
n=0
while IFS= read -r a; do n=$((n+1)); [ "$n" -le 32 ] || break; set -- "$@" "$a"; done
PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export PATH LC_ALL=C NO_COLOR=1
f="$HOME/.config/donut/jira.env"
if [ -f "$f" ] && [ -r "$f" ]; then
  i=0
  while IFS= read -r l && [ "$i" -lt 16 ]; do
    i=$((i+1)); k=${l%%=*}; v=${l#*=}
    case "$k" in TWG_SITE|TWG_USER|TWG_TOKEN) [ "$k" != "$l" ] && export "$k=$v";; esac
  done < "$f"
fi
lsh="${SHELL:-/bin/sh}"
t=$(mktemp 2>/dev/null) || { printf "donut-work 1\nexit=125\nkeychain=\nerr=mktemp failed\n--\n"; exit 0; }
trap "rm -f \"\$t\"" EXIT
run() { case "$lsh" in *fish) "$lsh" -lc "exec \$argv" "$@";; *) "$lsh" -lc "exec \"\$0\" \"\$@\"" "$@";; esac; }
e=$(run twg "$@" </dev/null 2>&1 >"$t"); r=$?
if [ "$r" -eq 127 ] && [ -x "$HOME/.local/bin/twg" ]; then e=$(run "$HOME/.local/bin/twg" "$@" </dev/null 2>&1 >"$t"); r=$?; fi
echo "donut-work 1"
echo "exit=$r"
echo "keychain="
printf "err=%s\n" "$(printf "%s" "$e" | head -c 2048 | tr "\n\r" "  ")"
echo "--"
head -c 4194304 "$t"'"##;

/// Issues a list shows at most.
pub const MAX_ISSUES: usize = 100;
pub const FIELDS: &str = "summary,status,issuetype,priority,assignee,updated,parent";
const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Mine,
    Sprint,
    All,
}

/// `ABC-123`.
pub fn valid_key(k: &str) -> bool {
    let Some((p, n)) = k.split_once('-') else { return false };
    valid_project(p) && p.len() >= 2 && !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit())
}

/// A project key: `ABC`, `AB_2`.
pub fn valid_project(p: &str) -> bool {
    let b = p.as_bytes();
    !b.is_empty() && b.len() <= 20 && b[0].is_ascii_uppercase() && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// A twg profile name: plain, at most 64.
pub fn valid_profile(p: &str) -> bool {
    let b = p.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

fn scope(view: View, projects: &[String]) -> String {
    match view {
        View::Mine => "assignee = currentUser() AND statusCategory != Done".into(),
        View::All => "statusCategory != Done".into(),
        View::Sprint => {
            let keys: Vec<&str> = projects.iter().map(|k| k.trim()).filter(|k| valid_project(k)).take(32).collect();
            if keys.is_empty() {
                "sprint in openSprints()".into()
            } else {
                format!("project in ({}) AND sprint in openSprints()", keys.join(", "))
            }
        }
    }
}

fn words(s: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices() {
        let w = c.is_alphanumeric() || c == '_';
        match (w, start) {
            (true, None) => start = Some(i),
            (false, Some(st)) => {
                out.push((st, &s[st..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(st) = start {
        out.push((st, &s[st..]));
    }
    out
}

/// Where `order by` starts (as words), if it does.
fn order_by(s: &str) -> Option<usize> {
    let w = words(s);
    w.windows(2).find(|p| p[0].1.eq_ignore_ascii_case("order") && p[1].1.eq_ignore_ascii_case("by")).map(|p| p[0].0)
}

/// Text that reads as JQL rather than words to look for (the mod's test).
pub fn is_jql(q: &str) -> bool {
    q.contains('=') || q.contains('~') || order_by(q).is_some() || words(q).iter().any(|(i, w)| ["in", "is", "was"].iter().any(|k| w.eq_ignore_ascii_case(k)) && q[*i..].contains('('))
}

const DEFAULT_ORDER: &str = "ORDER BY priority DESC, updated DESC";

/// The JQL for a view and the search box: its scope, and the search as JQL in brackets or as
/// `text ~ "…"` (quotes and backslashes escaped).
pub fn jql(view: View, projects: &[String], query: &str) -> String {
    let scope = scope(view, projects);
    let q = clean_line(query, 1000);
    if q.is_empty() {
        return format!("{scope} {DEFAULT_ORDER}");
    }
    let (body, order) = match order_by(&q) {
        Some(i) => (q[..i].trim(), Some(q[i..].trim())),
        None => (q.as_str(), None),
    };
    let order = order.unwrap_or(DEFAULT_ORDER);
    if body.is_empty() {
        return format!("{scope} {order}");
    }
    let filter = if is_jql(&q) {
        format!("({body})")
    } else {
        let mut esc = String::new();
        for c in body.chars() {
            if c == '"' || c == '\\' {
                esc.push('\\');
            }
            esc.push(c);
        }
        format!("text ~ \"{esc}\"")
    };
    format!("{scope} AND {filter} {order}")
}

fn globals(select: &str, profile: Option<&str>) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(p) = profile.filter(|p| valid_profile(p)) {
        v.extend(["-p".into(), p.to_owned()]);
    }
    v.extend(["-o", "json", "--output-summary", "none", "--select", select].map(String::from));
    v
}

/// `twg … jira workitem query` for a JQL, a page size (1–100) and a cursor.
pub fn query_argv(jql: &str, limit: usize, after: Option<&str>, profile: Option<&str>) -> Vec<String> {
    let mut v = globals("data,pageInfo", profile);
    v.extend(["jira", "workitem", "query", "--jql"].map(String::from));
    v.push(clean_line(jql, 2000));
    v.extend(["--fields".into(), FIELDS.into(), "-n".into(), limit.clamp(1, 100).to_string()]);
    if let Some(a) = after {
        v.extend(["--after".into(), a.to_owned()]);
    }
    v
}

/// `twg … jira workitem get KEY`. None for something that isn't a key.
pub fn get_argv(key: &str, profile: Option<&str>) -> Option<Vec<String>> {
    let k = key.trim().to_ascii_uppercase();
    if !valid_key(&k) {
        return None;
    }
    let mut v = globals("data", profile);
    v.extend(["jira", "workitem", "get"].map(String::from));
    v.extend([k, "--fields".into(), FIELDS.into()]);
    Some(v)
}

/// Is this argv a twg read? Globals first (each once; `-o json` and `--output-summary none`
/// required), then `jira <resource> <verb>` from the allow-list, then only that verb's flags and
/// positionals. The mod's `isTwgReadArgv`.
pub fn is_read_argv(argv: &[String]) -> bool {
    let mut i = 0;
    let mut seen: Vec<&str> = Vec::new();
    while i < argv.len() && argv[i] != "jira" {
        let f = argv[i].as_str();
        let Some(v) = argv.get(i + 1) else { return false };
        if seen.contains(&f) {
            return false;
        }
        seen.push(f);
        let ok = match f {
            "-p" => valid_profile(v),
            "-o" => v == "json",
            "--output-summary" => v == "none",
            "--select" => !v.is_empty() && v.len() <= 400 && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'@' | b',')),
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 2;
    }
    if !seen.contains(&"-o") || !seen.contains(&"--output-summary") {
        return false;
    }
    let rest = &argv[i..];
    let (flags, max_pos): (&[&str], usize) = match (rest.first().map(String::as_str), rest.get(1).map(String::as_str), rest.get(2).map(String::as_str)) {
        (Some("jira"), Some("workitem"), Some("query")) => (&["--jql", "--fields", "-n", "--after"], 0),
        (Some("jira"), Some("workitem"), Some("get")) => (&["--fields"], 20),
        _ => return false,
    };
    let get = rest[2] == "get";
    let mut pos = 0;
    let mut k = 3;
    while k < rest.len() {
        let a = rest[k].as_str();
        if a.starts_with('-') {
            if !flags.contains(&a) {
                return false;
            }
            let Some(v) = rest.get(k + 1) else { return false };
            if v.starts_with('-') {
                return false;
            }
            if a == "-n" && !(1..=3).contains(&v.len()) || a == "-n" && !v.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            if a == "--fields" && !(1..=400).contains(&v.len()) || a == "--fields" && !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b',') {
                return false;
            }
            k += 2;
        } else {
            pos += 1;
            if pos > max_pos || (get && !valid_key(a)) {
                return false;
            }
            k += 1;
        }
    }
    true
}

/// [`TWG_COMMAND`]'s stdin for an argv: one argument per line. None (nothing runs) for an argv
/// that isn't a read, or an argument that can't be one line.
pub fn stdin_for(argv: &[String]) -> Option<Vec<u8>> {
    if !is_read_argv(argv) || argv.len() > MAX_ARGS {
        return None;
    }
    let mut out = Vec::new();
    for a in argv {
        if a.len() > MAX_ARG || a.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
            return None;
        }
        out.extend_from_slice(a.as_bytes());
        out.push(b'\n');
    }
    Some(out)
}

// ---------------------------------------------------------------- the answer

/// A status's colour family, from Jira's category and its name (blocked, review, QA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Todo,
    Progress,
    Review,
    Blocked,
    Done,
}

pub fn tone(category: &str, name: &str) -> Tone {
    let n = name.to_ascii_lowercase();
    if n.contains("blocked") {
        Tone::Blocked
    } else if n.contains("review") || n.contains("qa") {
        Tone::Review
    } else if category == "done" {
        Tone::Done
    } else if category == "indeterminate" {
        Tone::Progress
    } else {
        Tone::Todo
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Highest,
    High,
    Medium,
    Low,
    Other,
}

pub fn priority(name: &str) -> Priority {
    let n = name.to_ascii_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| n.contains(w));
    if has(&["p1", "highest", "critical", "blocker"]) {
        Priority::Highest
    } else if has(&["p2", "high"]) {
        Priority::High
    } else if has(&["p3", "medium"]) {
        Priority::Medium
    } else if has(&["p4", "low"]) {
        Priority::Low
    } else {
        Priority::Other
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub key: String,
    pub url: Option<String>,
    pub summary: String,
    pub status: String,
    /// new, indeterminate, done (Jira's status category).
    pub category: String,
    pub tone: Tone,
    pub issue_type: String,
    pub subtask: bool,
    pub priority: String,
    pub priority_level: Priority,
    pub assignee: Option<String>,
    pub updated_ms: Option<u64>,
    pub parent_key: Option<String>,
    pub parent_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub issues: Vec<Issue>,
    pub next: Option<String>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The JSON document in twg's stdout: a login shell may print lines of its own first.
fn json_of(out: &[u8]) -> Option<Value> {
    let t = String::from_utf8_lossy(out);
    let at = if t.starts_with('{') { 0 } else { t.find("\n{")? + 1 };
    serde_json::from_str(t[at..].trim_end()).ok()
}

fn version_below(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split(['.', '+', '-']).take(3).map(|n| n.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(3).collect() };
    parts(a) < parts(b)
}

/// twg's answer: its `data` and `pageInfo`, or why not (not installed, signed out, too old, an error).
pub fn parse(f: &Frame) -> Result<(Value, Option<Value>), Problem> {
    let d = json_of(&f.stdout);
    let Some(d) = d.filter(Value::is_object) else {
        if f.exit == 127 || f.err.contains("command not found") || f.err.contains("No such file") {
            return Err(Problem::Missing);
        }
        let m = if f.cut { "Jira's answer was too big.".into() } else if f.err.is_empty() { "twg didn't answer.".to_string() } else { clean_line(&f.err, 200) };
        return Err(Problem::Failed(m));
    };
    if let Some(p) = d.get("runtime_advisories").and_then(|r| r.get("updatePolicy")).filter(|p| p.is_object()) {
        let (min, cur, mode) = (s(p, "minimumVersion"), s(p, "currentVersion"), s(p, "mode"));
        if !min.is_empty() && !mode.is_empty() && mode != "none" && version_below(cur, min) {
            return Err(Problem::Upgrade);
        }
    }
    let err = d.get("error").filter(|e| e.is_object());
    if d.get("ok") != Some(&Value::Bool(false)) && err.is_none() {
        if let Some(data) = d.get("data") {
            return Ok((data.clone(), d.get("pageInfo").filter(|p| p.is_object()).cloned()));
        }
    }
    let e = err.cloned().unwrap_or(Value::Null);
    if s(&e, "code").starts_with("AUTH") || e.get("statusCode").and_then(Value::as_u64) == Some(401) {
        return Err(Problem::LoggedOut);
    }
    let m = [s(&e, "summary"), s(&e, "message")].into_iter().find(|m| !m.is_empty()).map(|m| clean_line(m, 200)).unwrap_or_else(|| "Jira refused the request.".into());
    Err(Problem::Failed(m))
}

fn name(v: Option<&Value>) -> String {
    v.filter(|o| o.is_object()).map(|o| clean_line(if s(o, "name").is_empty() { s(o, "displayName") } else { s(o, "name") }, 80)).unwrap_or_default()
}

/// One work item. None for anything without a valid key.
pub fn issue_of(item: &Value) -> Option<Issue> {
    let key = s(item, "key").to_ascii_uppercase();
    if !valid_key(&key) {
        return None;
    }
    let f = item.get("fields").filter(|f| f.is_object()).unwrap_or(item);
    let status = f.get("status").filter(|v| v.is_object());
    let status_name = name(status);
    let category = status.and_then(|s| s.get("statusCategory")).map(|c| clean_line(s(c, "key"), 20)).unwrap_or_default();
    let ty = f.get("issuetype").or_else(|| f.get("issueType")).filter(|v| v.is_object());
    let prio = name(f.get("priority"));
    let parent = f.get("parent").filter(|p| p.is_object() && valid_key(s(p, "key")));
    let assignee = f.get("assignee").filter(|a| a.is_object()).map(|a| clean_line(s(a, "displayName"), 80)).filter(|a| !a.is_empty());
    Some(Issue {
        url: safe_url(s(item, "url")),
        summary: clean_line(s(f, "summary"), 300),
        tone: tone(&category, &status_name),
        status: status_name,
        category,
        issue_type: name(ty),
        subtask: ty.and_then(|t| t.get("subtask")).and_then(Value::as_bool).unwrap_or(false),
        priority_level: priority(&prio),
        priority: prio,
        assignee,
        updated_ms: parse_iso_ms(s(f, "updated")),
        parent_key: parent.map(|p| s(p, "key").to_owned()),
        parent_summary: parent.map(|p| clean_line(p.get("fields").map(|f| s(f, "summary")).filter(|x| !x.is_empty()).unwrap_or(s(p, "summary")), 200)),
        key,
    })
}

/// The work items in twg's `data`: `{issues: […]}`, `{items: [{data: …}]}`, a list, or one item.
pub fn issues_of(data: &Value) -> Vec<Issue> {
    let list: Vec<Value> = if let Some(a) = data.get("issues").and_then(Value::as_array) {
        a.clone()
    } else if let Some(a) = data.get("items").and_then(Value::as_array) {
        a.iter().map(|x| x.get("data").filter(|d| d.is_object()).unwrap_or(x).clone()).collect()
    } else if let Some(a) = data.as_array() {
        a.clone()
    } else {
        vec![data.clone()]
    };
    let mut out: Vec<Issue> = list.iter().take(MAX_ISSUES).filter_map(issue_of).collect();
    dedupe(&mut out);
    out
}

/// Keep the first of each key: the apps key their rows by it (a repeated key crashes Compose's
/// LazyColumn), and pages can overlap when issues move while being paged.
pub fn dedupe(issues: &mut Vec<Issue>) {
    let mut seen = std::collections::HashSet::new();
    issues.retain(|i| seen.insert(i.key.clone()));
}

/// Most pages one list fetches (a host that always says "more" can't keep it running).
pub const MAX_PAGES: usize = 10;

/// The next page's cursor, when there is one and it looks like a cursor.
pub fn next_cursor(page: Option<&Value>) -> Option<String> {
    let p = page?;
    if p.get("hasNextPage").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let c = p.get("nextCursor").and_then(Value::as_str).or_else(|| p.get("endCursor").and_then(Value::as_str))?;
    let ok = !c.is_empty()
        && c.len() <= 2000
        && !c.starts_with('-')
        && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-'));
    ok.then(|| c.to_owned())
}

/// One page of a query or get.
pub fn parse_page(f: &Frame) -> Result<Page, Problem> {
    let (data, page) = parse(f)?;
    Ok(Page { issues: issues_of(&data), next: next_cursor(page.as_ref()) })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub category: String,
    pub tone: Tone,
    pub issues: Vec<Issue>,
}

const ORDER: &[&str] = &["to do", "selected for development", "in progress", "blocked", "in review", "review", "ready for qa", "qa", "done"];

fn rank(name: &str, cat: &str) -> f32 {
    match ORDER.iter().position(|o| name.eq_ignore_ascii_case(o)) {
        Some(i) => i as f32,
        None => match cat {
            "new" => 0.5,
            "indeterminate" => 3.5,
            "done" => 20.0,
            _ => 10.0,
        },
    }
}

/// Issues by status, in working order (unknown statuses slot in by category), list order kept
/// within a status.
pub fn groups(issues: &[Issue]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for i in issues {
        let name = if i.status.is_empty() { "Unknown".to_owned() } else { i.status.clone() };
        match out.iter_mut().find(|g| g.name == name) {
            Some(g) => g.issues.push(i.clone()),
            None => out.push(Group { tone: i.tone, category: i.category.clone(), issues: vec![i.clone()], name }),
        }
    }
    out.sort_by(|a, b| rank(&a.name, &a.category).total_cmp(&rank(&b.name, &b.category)).then_with(|| a.name.cmp(&b.name)));
    out
}

/// What an agent gets for an issue: key, type, status, priority, summary and link.
pub fn issue_line(i: &Issue) -> String {
    let what = [i.issue_type.as_str(), i.status.as_str(), i.priority.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
    let url = i.url.as_ref().map(|u| format!(" - {u}")).unwrap_or_default();
    format!("Jira {} ({what}): {}{url}", i.key, i.summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::{parse_frame, FRAME_HEADER};

    fn frame(exit: i32, err: &str, out: &str) -> Frame {
        parse_frame(format!("{FRAME_HEADER}\nexit={exit}\nkeychain=\nerr={err}\n--\n{out}").as_bytes(), false).unwrap()
    }

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_repeated_key_is_kept_once() {
        let data: Value = serde_json::from_str(r#"{"issues":[{"key":"ROCK-1","fields":{"summary":"first"}},{"key":"rock-1","fields":{"summary":"again"}},{"key":"ROCK-2"}]}"#).unwrap();
        let got = issues_of(&data);
        assert_eq!(got.iter().map(|i| (i.key.as_str(), i.summary.as_str())).collect::<Vec<_>>(), [("ROCK-1", "first"), ("ROCK-2", "")]);
    }

    #[test]
    fn jql_follows_the_mod() {
        assert_eq!(jql(View::Mine, &[], ""), "assignee = currentUser() AND statusCategory != Done ORDER BY priority DESC, updated DESC");
        assert_eq!(jql(View::Sprint, &v(&["ROCK", "bad key", "FUEL"]), ""), "project in (ROCK, FUEL) AND sprint in openSprints() ORDER BY priority DESC, updated DESC");
        assert_eq!(jql(View::Sprint, &[], ""), "sprint in openSprints() ORDER BY priority DESC, updated DESC");
        assert_eq!(jql(View::All, &[], "login \"broken\\"), "statusCategory != Done AND text ~ \"login \\\"broken\\\\\" ORDER BY priority DESC, updated DESC");
        assert_eq!(jql(View::All, &[], "priority = High order by created"), "statusCategory != Done AND (priority = High) order by created");
        assert_eq!(jql(View::Mine, &[], "status in (Done)"), "assignee = currentUser() AND statusCategory != Done AND (status in (Done)) ORDER BY priority DESC, updated DESC");
        assert!(!is_jql("investigate the login page") && is_jql("labels ~ ui") && !is_jql("this (thing)"));
        assert!(!jql(View::Mine, &[], "a\nb").contains('\n'));
    }

    #[test]
    fn only_reads_pass_the_allow_list() {
        let q = query_argv("project = ROCK", 50, Some("abc="), None);
        assert!(is_read_argv(&q), "{q:?}");
        assert_eq!(&q[..6], v(&["-o", "json", "--output-summary", "none", "--select", "data,pageInfo"]).as_slice());
        let g = get_argv(" rock-12 ", Some("work")).unwrap();
        assert!(is_read_argv(&g));
        assert_eq!(g, v(&["-p", "work", "-o", "json", "--output-summary", "none", "--select", "data", "jira", "workitem", "get", "ROCK-12", "--fields", FIELDS]));
        assert_eq!(get_argv("rock 12", None), None);
        assert_eq!(query_argv("x", 1000, None, Some("bad profile!"))[..2], v(&["-o", "json"])[..], "a bad profile is left out");
        for bad in [
            v(&["jira", "workitem", "query"]),
            v(&["-o", "json", "jira", "workitem", "query"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "create", "--summary", "x"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "delete", "ROCK-1"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "transition", "ROCK-1", "--fields", "Done"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "query", "--jql", "x", "--delete", "y"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "query", "extra"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "get", "not-a-key"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "query", "-n", "1000"]),
            v(&["-o", "json", "--output-summary", "none", "jira", "workitem", "query", "--jql", "-x"]),
            v(&["-o", "json", "-o", "json", "--output-summary", "none", "jira", "workitem", "query"]),
            v(&["-o", "yaml", "--output-summary", "none", "jira", "workitem", "query"]),
            v(&["--token", "x", "-o", "json", "--output-summary", "none", "jira", "workitem", "query"]),
            v(&["-o", "json", "--output-summary", "none", "confluence", "page", "get"]),
        ] {
            assert!(!is_read_argv(&bad), "{bad:?}");
            assert_eq!(stdin_for(&bad), None);
        }
        assert_eq!(stdin_for(&g).unwrap(), format!("{}\n", g.join("\n")).into_bytes());
        let mut nl = q.clone();
        nl[10] = "a\nb".into();
        assert_eq!(stdin_for(&nl), None, "an argument that isn't one line never runs");
    }

    #[test]
    fn the_command_is_one_single_quoted_sh_script() {
        let script = TWG_COMMAND.strip_prefix("sh -c '").and_then(|s| s.strip_suffix('\'')).expect("sh -c '…'");
        assert!(!script.contains('\''));
        let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", script]).status().unwrap();
        assert!(ok.success(), "sh -n refuses the twg script");
    }

    /// The real script under sh, its login shell sh too, with a fake twg that echoes its argv:
    /// every argument arrives whole (quotes, `$(…)`, spaces), and nothing is run from it.
    #[test]
    fn the_script_runs_under_sh() {
        let argv = query_argv("summary ~ \"it's $(touch pwned)\" AND x = `id` ; rm -rf ~", 7, Some("YWJj"), None);
        let stdin = stdin_for(&argv).unwrap();
        let fake = r#"for a in "$@"; do printf '%s\n' "$a"; done"#;
        let (f, home) = crate::work::run_script_for_test(TWG_COMMAND, &[("twg", fake)], &stdin);
        let pwned = home.join("pwned").exists() || std::path::Path::new("pwned").exists();
        let _ = std::fs::remove_dir_all(&home);
        assert!(!pwned);
        assert_eq!(f.exit, 0, "{}", f.err);
        let lines: Vec<String> = String::from_utf8_lossy(&f.stdout).lines().map(String::from).collect();
        assert!(lines.ends_with(&argv), "twg got {lines:?}");
        // Missing, unless this machine has a real twg where a scratch login shell finds it.
        if !["/opt/homebrew/bin/twg", "/usr/local/bin/twg", "/usr/bin/twg"].iter().any(|p| std::path::Path::new(p).exists()) {
            let (f, home) = crate::work::run_script_for_test(TWG_COMMAND, &[], &stdin);
            let _ = std::fs::remove_dir_all(&home);
            assert_eq!(parse_page(&f), Err(Problem::Missing));
        }
    }

    /// Host setup's Jira login file reaches twg as its environment: only the three TWG_ keys,
    /// read as data (a line that would run something when sourced runs nothing).
    #[test]
    fn the_script_loads_the_jira_login_file() {
        let argv = query_argv("", 1, None, None);
        let stdin = stdin_for(&argv).unwrap();
        let fake = r#"printf 'site=%s\nuser=%s\ntoken=%s\nother=%s\n' "$TWG_SITE" "$TWG_USER" "$TWG_TOKEN" "$PWNED""#;
        let env = "TWG_SITE=example.atlassian.net\nTWG_USER=a@example.com\nTWG_TOKEN=abc=def+/.1\nPWNED=yes\n$(touch pwned)\nTWG_SITE\n";
        let (f, home) = crate::work::run_script_for_test(TWG_COMMAND, &[("twg", fake), ("~/.config/donut/jira.env", env)], &stdin);
        let pwned = home.join("pwned").exists();
        let _ = std::fs::remove_dir_all(&home);
        assert!(!pwned, "the file is never sourced");
        assert_eq!(f.exit, 0, "{}", f.err);
        let out = String::from_utf8_lossy(&f.stdout);
        assert_eq!(out, "site=example.atlassian.net\nuser=a@example.com\ntoken=abc=def+/.1\nother=\n");
        // No file: twg runs with its own saved login.
        let fake = r#"printf 'site=%s\n' "$TWG_SITE""#;
        let (f, home) = crate::work::run_script_for_test(TWG_COMMAND, &[("twg", fake)], &stdin);
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(String::from_utf8_lossy(&f.stdout), "site=\n");
    }

    const PAGE: &str = r#"motd from the login shell
{"ok":true,"data":{"items":[
  {"data":{"key":"ROCK-12","url":"https://acme.example.net/browse/ROCK-12","fields":{"summary":"Fix the \u001b[2Jlaunch\u202e","status":{"name":"In Progress","statusCategory":{"key":"indeterminate"}},
    "issuetype":{"name":"Bug","subtask":false},"priority":{"name":"High"},"assignee":{"displayName":"Ada"},"updated":"2026-12-30T11:00:00.000+0000",
    "parent":{"key":"ROCK-1","fields":{"summary":"Launch"}}}}},
  {"key":"ROCK-13","url":"javascript:x","fields":{"summary":"Review it","status":{"name":"Code Review","statusCategory":{"key":"indeterminate"}}}},
  {"key":"rock-14","fields":{"summary":"lower","status":{"name":"To Do","statusCategory":{"key":"new"}}}},
  {"key":"$(x)","fields":{}}
]},"pageInfo":{"hasNextPage":true,"endCursor":"c2Vjb25k"}}"#;

    #[test]
    fn pages_parse_strictly() {
        let p = parse_page(&frame(0, "", PAGE)).unwrap();
        assert_eq!(p.next.as_deref(), Some("c2Vjb25k"));
        assert_eq!(p.issues.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["ROCK-12", "ROCK-13", "ROCK-14"]);
        let i = &p.issues[0];
        assert_eq!((i.summary.as_str(), i.status.as_str(), i.tone, i.priority_level), ("Fix the launch", "In Progress", Tone::Progress, Priority::High));
        assert_eq!((i.parent_key.as_deref(), i.parent_summary.as_deref(), i.assignee.as_deref()), (Some("ROCK-1"), Some("Launch"), Some("Ada")));
        assert_eq!(i.updated_ms, Some(1_798_628_400_000));
        assert_eq!(issue_line(i), "Jira ROCK-12 (Bug, In Progress, High): Fix the launch - https://acme.example.net/browse/ROCK-12");
        assert_eq!((p.issues[1].url.clone(), p.issues[1].tone), (None, Tone::Review));
        let g = groups(&p.issues);
        assert_eq!(g.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["To Do", "In Progress", "Code Review"]);
        assert_eq!(next_cursor(Some(&serde_json::json!({"hasNextPage": true, "endCursor": "-rf"}))), None);
        assert_eq!(next_cursor(Some(&serde_json::json!({"hasNextPage": false, "endCursor": "abc"}))), None);
    }

    #[test]
    fn problems_are_told_apart() {
        assert_eq!(parse_page(&frame(127, "sh: twg: command not found", "")), Err(Problem::Missing));
        assert_eq!(parse_page(&frame(1, "", r#"{"ok":false,"error":{"code":"AUTH_REQUIRED","summary":"Sign in"}}"#)), Err(Problem::LoggedOut));
        assert_eq!(parse_page(&frame(1, "", r#"{"ok":false,"error":{"statusCode":401}}"#)), Err(Problem::LoggedOut));
        assert_eq!(
            parse_page(&frame(0, "", r#"{"ok":true,"data":[],"runtime_advisories":{"updatePolicy":{"minimumVersion":"2.1.0","currentVersion":"2.0.9","mode":"block"}}}"#)),
            Err(Problem::Upgrade)
        );
        assert_eq!(
            parse_page(&frame(1, "", r#"{"ok":false,"error":{"code":"JQL","summary":"Field \u202e'x' does not exist"}}"#)),
            Err(Problem::Failed("Field 'x' does not exist".into()))
        );
        assert_eq!(parse_page(&frame(1, "boom", "")), Err(Problem::Failed("boom".into())));
        assert_eq!(parse_page(&frame(0, "", r#"{"ok":true,"data":[]}"#)).unwrap().issues, []);
        assert!(version_below("2.0.9", "2.1") && !version_below("2.1.0", "2.1.0") && !version_below("10.0.0", "9.9.9"));
    }
}
