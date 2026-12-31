//! The GitHub module's data (#76), modelled on herdr-app's github mod (gh.js / main.js): pull
//! requests and issues that involve you (Mine) or sit in your watched repos (Watched), a search,
//! and one PR's details. Everything comes from the host's own `gh` login through
//! `gh api graphql --input -`; the token never leaves the host.
//!
//! [`GH_COMMAND`] is fixed. The request (query and variables, built here with serde_json) goes on
//! stdin; repo names and search text are never put in a command line. The answer is parsed
//! strictly: unknown shapes are dropped, every string is cleaned and capped, links must be https.

use serde_json::{json, Value};

use crate::work::{clean_line, clean_text, names_locked_keychain, parse_iso_ms, safe_url, Frame, Problem};

/// The one command the GitHub module runs on a host: `gh api graphql --input -` reading the request
/// from stdin, in the frame of [`crate::work`]. gh is looked up on hc's usual PATH first and the
/// login shell's PATH only when it isn't there. When gh fails on macOS the keychain is checked:
/// over SSH a locked login keychain makes gh look signed out.
pub const GH_COMMAND: &str = r##"sh -c 'PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
if ! command -v gh >/dev/null 2>&1; then
  lp=$("${SHELL:-/bin/sh}" -lc "printf %s \"\$PATH\"" </dev/null 2>/dev/null | tr -d "\n" | head -c 4096)
  case "$lp" in /*) PATH="$PATH:$lp";; esac
fi
export PATH LC_ALL=C NO_COLOR=1 GH_PROMPT_DISABLED=1 GH_NO_UPDATE_NOTIFIER=1 GH_PAGER=cat
t=$(mktemp 2>/dev/null) || { printf "donut-work 1\nexit=125\nkeychain=\nerr=mktemp failed\n--\n"; exit 0; }
trap "rm -f \"\$t\"" EXIT
if command -v gh >/dev/null 2>&1; then e=$(gh api graphql --input - 2>&1 >"$t"); r=$?; else e="gh: command not found"; r=127; fi
kc=
if [ "$r" -ne 0 ] && [ "$(uname -s 2>/dev/null)" = Darwin ] && command -v security >/dev/null 2>&1; then
  if security show-keychain-info </dev/null >/dev/null 2>&1; then kc=unlocked; else kc=locked; fi
fi
echo "donut-work 1"
echo "exit=$r"
echo "keychain=$kc"
printf "err=%s\n" "$(printf "%s" "$e" | head -c 2048 | tr "\n\r" "  ")"
echo "--"
head -c 4194304 "$t"'"##;

/// GitHub's search answers at most this many.
pub const PAGE: u32 = 60;
const MAX_REPOS: usize = 64;
const MAX_QUERY: usize = 256;
const MAX_BODY: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Open, involving you (`involves:@me`).
    Mine,
    /// Open, in the watched repos.
    Watched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pr,
    Issue,
}

/// A repo name as `owner/name`: GitHub's own characters only, no `.` / `..` parts.
pub fn valid_repo(s: &str) -> bool {
    let Some((o, n)) = s.split_once('/') else { return false };
    let part = |p: &str| {
        !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    };
    part(o) && part(n)
}

/// The watched repos from the setting: valid names only, each once, at most 64.
pub fn repos(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in list.iter().map(|r| r.trim()) {
        if valid_repo(r) && !out.iter().any(|o| o.eq_ignore_ascii_case(r)) && out.len() < MAX_REPOS {
            out.push(r.to_owned());
        }
    }
    out
}

/// The search box's text as GitHub search words: one line, hidden characters gone, at most 256
/// bytes. Search qualifiers in it are the person's own (it only ever reads their GitHub).
fn query_text(q: &str) -> String {
    clean_line(q, MAX_QUERY)
}

/// What a search box entry opens directly: `owner/repo#123`, `repo#123` (a watched repo's name)
/// or `#123` (with one watched repo).
pub fn parse_ref(query: &str, watched: &[String]) -> Option<(String, u32)> {
    let q = query.trim();
    let (name, num) = q.rsplit_once('#')?;
    let number: u32 = num.parse().ok().filter(|n| *n > 0 && num.len() <= 9 && num.bytes().all(|b| b.is_ascii_digit()))?;
    let watched = repos(watched);
    let repo = if name.is_empty() {
        (watched.len() == 1).then(|| watched[0].clone())?
    } else if name.contains('/') {
        valid_repo(name).then(|| name.to_owned())?
    } else {
        watched.iter().find(|r| r.split('/').nth(1).is_some_and(|n| n.eq_ignore_ascii_case(name))).cloned()?
    };
    Some((repo, number))
}

/// The GitHub search string for a view, as the mod builds it. A query that names a repo
/// (`owner/repo`, or a watched repo's name) lists that repo's open ones; any other text searches
/// the watched repos. Err(NoRepos) for Watched with nothing watched.
pub fn search_string(view: View, kind: Kind, query: &str, watched: &[String]) -> Result<(String, Option<String>), Problem> {
    let k = match kind {
        Kind::Pr => "is:pr",
        Kind::Issue => "is:issue",
    };
    let watched = repos(watched);
    let scope = watched.iter().map(|r| format!("repo:{r}")).collect::<Vec<_>>().join(" ");
    let q = query_text(query);
    if !q.is_empty() {
        let named = if q.contains('/') && !q.contains(' ') {
            valid_repo(&q).then(|| q.clone())
        } else {
            watched.iter().find(|r| r.split('/').nth(1).is_some_and(|n| n.eq_ignore_ascii_case(&q))).cloned()
        };
        if let Some(repo) = named {
            return Ok((format!("{k} is:open repo:{repo} -author:app/dependabot sort:updated-desc"), Some(repo)));
        }
        return Ok((format!("{k} {q} {scope} sort:updated-desc").split_whitespace().collect::<Vec<_>>().join(" "), None));
    }
    match view {
        View::Mine => Ok((format!("{k} is:open involves:@me sort:updated-desc"), None)),
        View::Watched if watched.is_empty() => Err(Problem::NoRepos),
        View::Watched => Ok((format!("{k} is:open -author:app/dependabot {scope} sort:updated-desc"), None)),
    }
}

const LIST_FIELDS: &str = "number title url isDraft state updatedAt reviewDecision author{login} repository{nameWithOwner} \
headRefName baseRefName additions deletions commits(last:1){nodes{commit{statusCheckRollup{state}}}}";
const ISSUE_FIELDS: &str = "number title url state stateReason updatedAt author{login} repository{nameWithOwner} \
labels(first:6){nodes{name color}} assignees(first:3){nodes{login}} comments{totalCount}";

/// The request body (stdin for [`GH_COMMAND`]) for a search.
pub fn search_request(kind: Kind, search: &str) -> String {
    let fields = match kind {
        Kind::Pr => format!("... on PullRequest{{{LIST_FIELDS}}}"),
        Kind::Issue => format!("... on Issue{{{ISSUE_FIELDS}}}"),
    };
    let query = format!("query($q:String!){{search(query:$q,type:ISSUE,first:{PAGE}){{issueCount nodes{{{fields}}}}}}}");
    json!({"query": query, "variables": {"q": search}}).to_string()
}

/// The request body for one PR's details. None for a bad repo or number.
pub fn pr_request(repo: &str, number: u32) -> Option<String> {
    if !valid_repo(repo) || number == 0 {
        return None;
    }
    let (o, n) = repo.split_once('/')?;
    let query = format!(
        "query($o:String!,$n:String!,$num:Int!){{repository(owner:$o,name:$n){{pullRequest(number:$num){{\
{LIST_FIELDS} merged body createdAt changedFiles comments{{totalCount}} labels(first:10){{nodes{{name color}}}} \
reviewRequests(first:10){{nodes{{requestedReviewer{{... on User{{login}} ... on Team{{name}}}}}}}} \
latestReviews(first:10){{nodes{{author{{login}} state submittedAt}}}} \
checkCommit: commits(last:1){{nodes{{commit{{statusCheckRollup{{state contexts(first:40){{nodes{{\
... on CheckRun{{name conclusion status detailsUrl}} ... on StatusContext{{context state targetUrl}}}}}}}}}}}}}}}}}}}}"
    );
    Some(json!({"query": query, "variables": {"o": o, "n": n, "num": number}}).to_string())
}

// ---------------------------------------------------------------- the answer

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub repo: String,
    pub number: u32,
    pub title: String,
    pub url: Option<String>,
    pub state: PrState,
    pub review: Option<Review>,
    pub checks: Option<Checks>,
    pub branch: String,
    pub base: String,
    pub additions: u32,
    pub deletions: u32,
    pub author: String,
    pub updated_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
    NotPlanned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// Six hex digits, or None when GitHub's wasn't one.
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub repo: String,
    pub number: u32,
    pub title: String,
    pub url: Option<String>,
    pub state: IssueState,
    pub author: String,
    pub assignees: Vec<String>,
    pub labels: Vec<Label>,
    pub comments: u32,
    pub updated_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Success,
    Failure,
    Pending,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewBy {
    pub author: String,
    /// APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED, PENDING.
    pub state: String,
    pub submitted_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrDetail {
    pub pr: Pr,
    pub body: String,
    pub created_ms: Option<u64>,
    pub changed_files: u32,
    pub comments: u32,
    pub labels: Vec<Label>,
    pub requested: Vec<String>,
    pub reviews: Vec<ReviewBy>,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found<T> {
    pub total: u32,
    pub items: Vec<T>,
}

/// gh's problem, when the run failed: not installed, signed out, a locked keychain, or its error.
pub fn problem(f: &Frame) -> Option<Problem> {
    if f.exit == 0 {
        return None;
    }
    if f.exit == 127 || f.err.contains("command not found") {
        return Some(Problem::Missing);
    }
    let e = f.err.to_ascii_lowercase();
    let auth = e.contains("gh auth login") || e.contains("not logged in") || e.contains("http 401") || e.contains("bad credentials") || f.exit == 4;
    // A locked keychain is the cause only when gh failed to authenticate: over SSH the login
    // keychain is often locked while gh works from its own hosts.yml token, and then a GraphQL
    // error must show as itself.
    if names_locked_keychain(&f.err) || (auth && f.keychain_locked == Some(true)) {
        return Some(Problem::KeychainLocked);
    }
    auth.then_some(Problem::LoggedOut)
}

/// The `data` object of gh's answer, or the problem.
fn data(f: &Frame) -> Result<Value, Problem> {
    let body: Option<Value> = serde_json::from_slice(&f.stdout).ok();
    if let Some(p) = problem(f) {
        // A GraphQL error with exit 1 still carries a body; setup problems win over it.
        return Err(p);
    }
    let body = body.ok_or_else(|| {
        Problem::Failed(if f.cut {
            "GitHub's answer was too big.".into()
        } else if !f.err.is_empty() {
            clean_line(&f.err, 200)
        } else {
            "gh didn't answer.".into()
        })
    })?;
    match body.get("data") {
        Some(d @ Value::Object(_)) if f.exit == 0 || body.get("errors").is_none() => Ok(d.clone()),
        _ => {
            let msgs: Vec<String> = body
                .get("errors")
                .and_then(Value::as_array)
                .map(|a| a.iter().take(3).filter_map(|e| e.get("message").and_then(Value::as_str)).map(|m| clean_line(m, 200)).collect())
                .unwrap_or_default();
            let m = if msgs.is_empty() { clean_line(&f.err, 200) } else { msgs.join(" ") };
            Err(Problem::Failed(if m.is_empty() { "GitHub refused the request.".into() } else { m }))
        }
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn n(v: &Value, k: &str) -> u32 {
    v.get(k).and_then(Value::as_u64).map(|x| x.min(u32::MAX as u64) as u32).unwrap_or(0)
}

fn login(v: &Value) -> String {
    v.get("author").map(|a| clean_line(s(a, "login"), 60)).filter(|l| !l.is_empty()).unwrap_or_else(|| "unknown".into())
}

fn repo_of(v: &Value) -> Option<String> {
    let r = v.get("repository").map(|r| s(r, "nameWithOwner"))?;
    valid_repo(r).then(|| r.to_owned())
}

fn labels(v: &Value, max: usize) -> Vec<Label> {
    let nodes = v.get("labels").and_then(|l| l.get("nodes")).and_then(Value::as_array);
    nodes
        .map(|a| {
            a.iter()
                .take(max)
                .filter_map(|l| {
                    let name = clean_line(s(l, "name"), 50);
                    let c = s(l, "color");
                    let color = (c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit())).then(|| c.to_ascii_lowercase());
                    (!name.is_empty()).then_some(Label { name, color })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn rollup(v: &Value, key: &str) -> Option<Checks> {
    let st = v.get(key)?.get("nodes")?.get(0)?.get("commit")?.get("statusCheckRollup")?.get("state")?.as_str()?;
    Some(match st {
        "SUCCESS" => Checks::Passing,
        "FAILURE" | "ERROR" => Checks::Failing,
        _ => Checks::Pending,
    })
}

/// One PR node from a search or a PR query. None for anything that isn't one.
pub fn pr_of(v: &Value) -> Option<Pr> {
    let number = v.get("number").and_then(Value::as_u64).filter(|n| *n > 0 && *n <= u32::MAX as u64)? as u32;
    let repo = repo_of(v)?;
    let merged = v.get("merged").and_then(Value::as_bool).unwrap_or(false);
    let state = match (s(v, "state"), merged, v.get("isDraft").and_then(Value::as_bool).unwrap_or(false)) {
        ("MERGED", _, _) | (_, true, _) => PrState::Merged,
        ("CLOSED", _, _) => PrState::Closed,
        ("OPEN", _, true) => PrState::Draft,
        ("OPEN", _, false) => PrState::Open,
        _ => return None,
    };
    let review = match s(v, "reviewDecision") {
        "APPROVED" => Some(Review::Approved),
        "CHANGES_REQUESTED" => Some(Review::ChangesRequested),
        "REVIEW_REQUIRED" => Some(Review::Required),
        _ => None,
    };
    Some(Pr {
        repo,
        number,
        title: clean_line(s(v, "title"), 300),
        url: safe_url(s(v, "url")),
        state,
        review,
        checks: rollup(v, "commits"),
        branch: clean_line(s(v, "headRefName"), 120),
        base: clean_line(s(v, "baseRefName"), 120),
        additions: n(v, "additions"),
        deletions: n(v, "deletions"),
        author: login(v),
        updated_ms: parse_iso_ms(s(v, "updatedAt")),
    })
}

fn issue_of(v: &Value) -> Option<Issue> {
    let number = v.get("number").and_then(Value::as_u64).filter(|n| *n > 0 && *n <= u32::MAX as u64)? as u32;
    let repo = repo_of(v)?;
    let state = match (s(v, "state"), s(v, "stateReason")) {
        ("OPEN", _) => IssueState::Open,
        ("CLOSED", "NOT_PLANNED") => IssueState::NotPlanned,
        ("CLOSED", _) => IssueState::Closed,
        _ => return None,
    };
    let assignees = v
        .get("assignees")
        .and_then(|a| a.get("nodes"))
        .and_then(Value::as_array)
        .map(|a| a.iter().take(3).map(|x| clean_line(s(x, "login"), 60)).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default();
    Some(Issue {
        repo,
        number,
        title: clean_line(s(v, "title"), 300),
        url: safe_url(s(v, "url")),
        state,
        author: login(v),
        assignees,
        labels: labels(v, 6),
        comments: v.get("comments").map(|c| n(c, "totalCount")).unwrap_or(0),
        updated_ms: parse_iso_ms(s(v, "updatedAt")),
    })
}

fn search_nodes(f: &Frame) -> Result<(u32, Vec<Value>), Problem> {
    let d = data(f)?;
    let search = d.get("search").ok_or_else(|| Problem::Failed("GitHub's answer had no search.".into()))?;
    let total = n(search, "issueCount");
    let nodes = search.get("nodes").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok((total, nodes.into_iter().take(PAGE as usize).collect()))
}

/// A PR search's answer.
pub fn parse_prs(f: &Frame) -> Result<Found<Pr>, Problem> {
    let (total, nodes) = search_nodes(f)?;
    let mut items: Vec<Pr> = nodes.iter().filter_map(pr_of).collect();
    dedupe(&mut items, |p| (p.repo.to_ascii_lowercase(), p.number));
    Ok(Found { total: total.max(items.len() as u32), items })
}

/// An issue search's answer.
pub fn parse_issues(f: &Frame) -> Result<Found<Issue>, Problem> {
    let (total, nodes) = search_nodes(f)?;
    let mut items: Vec<Issue> = nodes.iter().filter_map(issue_of).collect();
    dedupe(&mut items, |i| (i.repo.to_ascii_lowercase(), i.number));
    Ok(Found { total: total.max(items.len() as u32), items })
}

/// Keep the first of each repo#number: the apps key their rows by it (a repeated key crashes
/// Compose's LazyColumn), and GitHub's search can repeat a node.
fn dedupe<T>(items: &mut Vec<T>, key: impl Fn(&T) -> (String, u32)) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|x| seen.insert(key(x)));
}

/// One PR's details. Err(Failed) when GitHub has no such PR.
pub fn parse_pr(f: &Frame) -> Result<PrDetail, Problem> {
    let d = data(f)?;
    let v = d.get("repository").and_then(|r| r.get("pullRequest")).filter(|p| p.is_object()).ok_or_else(|| Problem::Failed("No such pull request.".into()))?;
    let pr = pr_of(v).ok_or_else(|| Problem::Failed("GitHub's answer wasn't a pull request.".into()))?;
    let requested = v
        .get("reviewRequests")
        .and_then(|r| r.get("nodes"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(10)
                .filter_map(|x| x.get("requestedReviewer"))
                .map(|r| clean_line(if s(r, "login").is_empty() { s(r, "name") } else { s(r, "login") }, 60))
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let reviews = v
        .get("latestReviews")
        .and_then(|r| r.get("nodes"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(10)
                .filter_map(|r| {
                    let state = s(r, "state");
                    matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "COMMENTED" | "DISMISSED" | "PENDING").then(|| ReviewBy {
                        author: login(r),
                        state: state.to_owned(),
                        submitted_ms: parse_iso_ms(s(r, "submittedAt")),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let contexts = v
        .get("checkCommit")
        .and_then(|c| c.get("nodes"))
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("commit"))
        .and_then(|c| c.get("statusCheckRollup"))
        .and_then(|c| c.get("contexts"))
        .and_then(|c| c.get("nodes"))
        .and_then(Value::as_array);
    let checks = contexts
        .map(|a| {
            a.iter()
                .take(40)
                .filter_map(|c| {
                    let (name, state, url) = if c.get("context").is_some() {
                        let st = match s(c, "state") {
                            "SUCCESS" => CheckState::Success,
                            "FAILURE" | "ERROR" => CheckState::Failure,
                            _ => CheckState::Pending,
                        };
                        (s(c, "context"), st, s(c, "targetUrl"))
                    } else {
                        let st = match (s(c, "status"), s(c, "conclusion")) {
                            ("COMPLETED", "SUCCESS") => CheckState::Success,
                            ("COMPLETED", "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE") => CheckState::Failure,
                            ("COMPLETED", _) => CheckState::Neutral,
                            _ => CheckState::Pending,
                        };
                        (s(c, "name"), st, s(c, "detailsUrl"))
                    };
                    let name = clean_line(name, 120);
                    (!name.is_empty()).then(|| Check { name, state, url: safe_url(url) })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(PrDetail {
        body: clean_text(s(v, "body"), MAX_BODY),
        created_ms: parse_iso_ms(s(v, "createdAt")),
        changed_files: n(v, "changedFiles"),
        comments: v.get("comments").map(|c| n(c, "totalCount")).unwrap_or(0),
        labels: labels(v, 10),
        requested,
        reviews,
        checks,
        pr,
    })
}

// ---------------------------------------------------------------- text for an agent

pub fn pr_state_label(pr: &Pr) -> &'static str {
    match (pr.state, pr.review) {
        (PrState::Merged, _) => "Merged",
        (PrState::Closed, _) => "Closed",
        (PrState::Draft, _) => "Draft",
        (_, Some(Review::Approved)) => "Approved",
        (_, Some(Review::ChangesRequested)) => "Changes requested",
        _ => "Review required",
    }
}

pub fn checks_label(c: Checks) -> &'static str {
    match c {
        Checks::Passing => "checks passing",
        Checks::Failing => "checks failing",
        Checks::Pending => "checks pending",
    }
}

/// What an agent gets for a PR: repo, number, author, title, state and link, never a bare number.
pub fn pr_line(pr: &Pr) -> String {
    let st = [Some(pr_state_label(pr).to_lowercase()), pr.checks.map(|c| checks_label(c).to_owned())].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let url = pr.url.clone().unwrap_or_else(|| format!("https://github.com/{}/pull/{}", pr.repo, pr.number));
    format!("PR {}#{} by {}: {} ({st}) - {url}", pr.repo, pr.number, pr.author, pr.title)
}

pub fn issue_state_label(i: &Issue) -> &'static str {
    match i.state {
        IssueState::Open => "Open",
        IssueState::Closed => "Closed",
        IssueState::NotPlanned => "Not planned",
    }
}

pub fn issue_line(i: &Issue) -> String {
    let labels = i.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ");
    let url = i.url.clone().unwrap_or_else(|| format!("https://github.com/{}/issues/{}", i.repo, i.number));
    let extra = if labels.is_empty() { String::new() } else { format!("; labels: {labels}") };
    format!("Issue {}#{} by {}: {} ({}{extra}) - {url}", i.repo, i.number, i.author, i.title, issue_state_label(i).to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::{parse_frame, FRAME_HEADER};

    fn frame(exit: i32, kc: &str, err: &str, out: &str) -> Frame {
        parse_frame(format!("{FRAME_HEADER}\nexit={exit}\nkeychain={kc}\nerr={err}\n--\n{out}").as_bytes(), false).unwrap()
    }

    const PRS: &str = r#"{"data":{"search":{"issueCount":3,"nodes":[
      {"number":12,"title":"Add the \u001b[31mwidget\u202e","url":"https://github.com/acme/rocket/pull/12","isDraft":false,"state":"OPEN",
       "updatedAt":"2026-12-30T11:00:00Z","reviewDecision":"APPROVED","author":{"login":"ada"},"repository":{"nameWithOwner":"acme/rocket"},
       "headRefName":"feat/widget","baseRefName":"main","additions":120,"deletions":7,"commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"FAILURE"}}}]}},
      {"number":3,"title":"Draft","url":"javascript:alert(1)","isDraft":true,"state":"OPEN","author":null,"repository":{"nameWithOwner":"acme/rocket"}},
      {},
      {"number":9,"title":"bad repo","state":"OPEN","repository":{"nameWithOwner":"../etc"}}
    ]}}}"#;

    #[test]
    fn search_strings_follow_the_mod() {
        let w = vec!["acme/rocket".to_string(), "acme/fuel".into(), "bad repo".into(), "ACME/rocket".into()];
        assert_eq!(repos(&w), ["acme/rocket", "acme/fuel"]);
        assert_eq!(search_string(View::Mine, Kind::Pr, "", &w).unwrap().0, "is:pr is:open involves:@me sort:updated-desc");
        assert_eq!(
            search_string(View::Watched, Kind::Issue, "", &w).unwrap().0,
            "is:issue is:open -author:app/dependabot repo:acme/rocket repo:acme/fuel sort:updated-desc"
        );
        assert_eq!(search_string(View::Watched, Kind::Pr, "", &[]), Err(Problem::NoRepos));
        let (q, repo) = search_string(View::Mine, Kind::Pr, "FUEL", &w).unwrap();
        assert_eq!((q.as_str(), repo.as_deref()), ("is:pr is:open repo:acme/fuel -author:app/dependabot sort:updated-desc", Some("acme/fuel")));
        let (q, repo) = search_string(View::Mine, Kind::Pr, "  flaky\u{202e}  test\n", &w).unwrap();
        assert_eq!((q.as_str(), repo), ("is:pr flaky test repo:acme/rocket repo:acme/fuel sort:updated-desc", None));
    }

    #[test]
    fn refs_open_a_pr() {
        let w = vec!["acme/rocket".to_string()];
        assert_eq!(parse_ref("acme/fuel#7", &w), Some(("acme/fuel".into(), 7)));
        assert_eq!(parse_ref("rocket#12", &w), Some(("acme/rocket".into(), 12)));
        assert_eq!(parse_ref("#12", &w), Some(("acme/rocket".into(), 12)));
        assert_eq!(parse_ref("#12", &[]), None);
        for bad in ["x#0", "acme/../x#1", "rocket#1a", "fuel#2", "rocket#99999999999", "text"] {
            assert_eq!(parse_ref(bad, &w), None, "{bad}");
        }
    }

    #[test]
    fn requests_are_json_with_the_text_as_a_variable() {
        let b: Value = serde_json::from_str(&search_request(Kind::Pr, "is:pr \"quoted\" '$(rm -rf ~)'")).unwrap();
        assert_eq!(b["variables"]["q"], "is:pr \"quoted\" '$(rm -rf ~)'");
        assert!(b["query"].as_str().unwrap().contains("... on PullRequest{number title"));
        let p: Value = serde_json::from_str(&pr_request("acme/rocket", 12).unwrap()).unwrap();
        assert_eq!((p["variables"]["o"].as_str(), p["variables"]["n"].as_str(), p["variables"]["num"].as_u64()), (Some("acme"), Some("rocket"), Some(12)));
        assert!(p["query"].as_str().unwrap().contains("latestReviews(first:10)"));
        assert_eq!(pr_request("acme/rocket;x", 1), None);
        assert_eq!(pr_request("acme/rocket", 0), None);
    }

    #[test]
    fn the_command_is_one_single_quoted_sh_script() {
        let script = GH_COMMAND.strip_prefix("sh -c '").and_then(|s| s.strip_suffix('\'')).expect("sh -c '…'");
        assert!(!script.contains('\''));
        let ok = std::process::Command::new("/bin/sh").args(["-n", "-c", script]).status().unwrap();
        assert!(ok.success(), "sh -n refuses the gh script");
    }

    /// The real script under sh with a fake gh: the request reaches gh's stdin byte for byte (no
    /// shell ever sees it), stdout and stderr come back apart, and a signed-out gh says so.
    #[test]
    fn the_script_runs_under_sh() {
        let req = search_request(Kind::Pr, "is:pr '$(touch pwned)' `id` \"q\" \\");
        let fake = r#"cat > "$HOME/got"; echo '{"data":{"search":{"issueCount":0,"nodes":[]}}}'; echo "a warning" >&2"#;
        let (f, home) = crate::work::run_script_for_test(GH_COMMAND, &[("gh", fake)], req.as_bytes());
        let got = std::fs::read_to_string(home.join("got")).unwrap();
        let pwned = home.join("pwned").exists() || std::path::Path::new("pwned").exists();
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(got, req);
        assert!(!pwned);
        assert_eq!((f.exit, f.err.as_str()), (0, "a warning"));
        assert_eq!(parse_prs(&f).unwrap().total, 0);
        let fail = r#"cat >/dev/null; echo "To get started with GitHub CLI, please run:  gh auth login" >&2; exit 4"#;
        let (f, home) = crate::work::run_script_for_test(GH_COMMAND, &[("gh", fail)], b"{}");
        let _ = std::fs::remove_dir_all(&home);
        let expect = if f.keychain_locked == Some(true) { Problem::KeychainLocked } else { Problem::LoggedOut };
        assert_eq!(parse_prs(&f), Err(expect));
        // (No "gh missing" run: the script also looks in /opt/homebrew/bin and /usr/local/bin, where
        // a developer's real gh may sit; exit 127 is covered by problems_are_told_apart.)
    }

    #[test]
    fn prs_parse_strictly() {
        let f = parse_prs(&frame(0, "", "", PRS)).unwrap();
        assert_eq!(f.total, 3);
        assert_eq!(f.items.len(), 2, "an empty node and a bad repo are dropped");
        let twice = PRS.replacen("{},", r#"{"number":12,"title":"again","state":"OPEN","repository":{"nameWithOwner":"ACME/rocket"}},"#, 1);
        let t = parse_prs(&frame(0, "", "", &twice)).unwrap();
        assert_eq!((t.items.len(), t.items[0].title.as_str()), (2, "Add the widget"), "a repeated repo#number is kept once");
        let p = &f.items[0];
        assert_eq!((p.repo.as_str(), p.number, p.title.as_str()), ("acme/rocket", 12, "Add the widget"));
        assert_eq!((p.state, p.review, p.checks), (PrState::Open, Some(Review::Approved), Some(Checks::Failing)));
        assert_eq!((p.branch.as_str(), p.additions, p.deletions, p.author.as_str()), ("feat/widget", 120, 7, "ada"));
        assert_eq!(p.updated_ms, Some(1_798_628_400_000));
        assert_eq!(pr_line(p), "PR acme/rocket#12 by ada: Add the widget (approved, checks failing) - https://github.com/acme/rocket/pull/12");
        let d = &f.items[1];
        assert_eq!((d.state, d.url.as_deref(), d.author.as_str()), (PrState::Draft, None, "unknown"));
        assert!(pr_line(d).ends_with("https://github.com/acme/rocket/pull/3"), "a hostile link is replaced");
    }

    #[test]
    fn issues_parse() {
        let out = r#"{"data":{"search":{"issueCount":1,"nodes":[{"number":4,"title":"Crash","url":"https://github.com/acme/fuel/issues/4",
          "state":"CLOSED","stateReason":"NOT_PLANNED","updatedAt":"2026-12-01T00:00:00Z","author":{"login":"bo"},"repository":{"nameWithOwner":"acme/fuel"},
          "labels":{"nodes":[{"name":"bug","color":"D73A4A"},{"name":"x","color":"red;"}]},"assignees":{"nodes":[{"login":"cy"}]},"comments":{"totalCount":2}}]}}}"#;
        let f = parse_issues(&frame(0, "", "", out)).unwrap();
        let i = &f.items[0];
        assert_eq!((i.state, i.comments, i.assignees.clone()), (IssueState::NotPlanned, 2, vec!["cy".to_string()]));
        assert_eq!(i.labels, [Label { name: "bug".into(), color: Some("d73a4a".into()) }, Label { name: "x".into(), color: None }]);
        assert_eq!(issue_line(i), "Issue acme/fuel#4 by bo: Crash (not planned; labels: bug, x) - https://github.com/acme/fuel/issues/4");
    }

    #[test]
    fn problems_are_told_apart() {
        assert_eq!(parse_prs(&frame(127, "", "gh: command not found", "")), Err(Problem::Missing));
        assert_eq!(parse_prs(&frame(4, "locked", "To get started with GitHub CLI, please run:  gh auth login", "")), Err(Problem::KeychainLocked), "over SSH a locked keychain looks signed out");
        assert_eq!(parse_prs(&frame(1, "", "error: User interaction is not allowed. (-25308)", "")), Err(Problem::KeychainLocked));
        assert_eq!(parse_prs(&frame(4, "unlocked", "To get started with GitHub CLI, please run:  gh auth login", "")), Err(Problem::LoggedOut));
        assert_eq!(parse_prs(&frame(1, "", "gh: Bad credentials (HTTP 401)", "")), Err(Problem::LoggedOut));
        assert_eq!(
            parse_prs(&frame(1, "", "gh: oops", r#"{"errors":[{"message":"Could not resolve to a Repository\u202e"}]}"#)),
            Err(Problem::Failed("Could not resolve to a Repository".into()))
        );
        assert_eq!(
            parse_prs(&frame(1, "locked", "gh: oops", r#"{"errors":[{"message":"Could not resolve to a Repository"}]}"#)),
            Err(Problem::Failed("Could not resolve to a Repository".into())),
            "a locked keychain doesn't hide an error that isn't about signing in"
        );
        assert_eq!(parse_prs(&frame(0, "", "", "not json")), Err(Problem::Failed("gh didn't answer.".into())));
        let mut cut = frame(0, "", "", "{\"data\":");
        cut.cut = true;
        assert_eq!(parse_prs(&cut), Err(Problem::Failed("GitHub's answer was too big.".into())));
    }

    #[test]
    fn a_pr_detail_parses() {
        let out = r#"{"data":{"repository":{"pullRequest":{"number":12,"title":"Add the widget","url":"https://github.com/acme/rocket/pull/12",
          "isDraft":false,"state":"OPEN","merged":false,"reviewDecision":"REVIEW_REQUIRED","author":{"login":"ada"},"repository":{"nameWithOwner":"acme/rocket"},
          "headRefName":"feat/widget","baseRefName":"main","additions":1,"deletions":2,"body":"Fixes it.\r\n\r\n\u001b]8;;https://evil\u0007link\u001b]8;;\u0007",
          "createdAt":"2026-12-29T00:00:00Z","changedFiles":3,"comments":{"totalCount":5},"labels":{"nodes":[{"name":"ui","color":"0e8a16"}]},
          "reviewRequests":{"nodes":[{"requestedReviewer":{"login":"bo"}},{"requestedReviewer":{"name":"core-team"}},{"requestedReviewer":{}}]},
          "latestReviews":{"nodes":[{"author":{"login":"cy"},"state":"CHANGES_REQUESTED","submittedAt":"2026-12-29T10:00:00Z"},{"author":{"login":"x"},"state":"HACKED"}]},
          "checkCommit":{"nodes":[{"commit":{"statusCheckRollup":{"state":"PENDING","contexts":{"nodes":[
            {"name":"build","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci.example/1"},
            {"name":"lint","status":"IN_PROGRESS","conclusion":null,"detailsUrl":"http://insecure"},
            {"context":"deploy","state":"ERROR","targetUrl":"https://ci.example/3"}]}}}}]}}}}}"#;
        let d = parse_pr(&frame(0, "", "", out)).unwrap();
        assert_eq!(d.body, "Fixes it.\n\nlink");
        assert_eq!((d.changed_files, d.comments, d.requested.clone()), (3, 5, vec!["bo".to_string(), "core-team".into()]));
        assert_eq!(d.reviews.len(), 1);
        assert_eq!(d.reviews[0].state, "CHANGES_REQUESTED");
        assert_eq!(d.checks.iter().map(|c| (c.name.as_str(), c.state)).collect::<Vec<_>>(), [("build", CheckState::Success), ("lint", CheckState::Pending), ("deploy", CheckState::Failure)]);
        assert_eq!(d.checks[1].url, None);
        assert_eq!(parse_pr(&frame(0, "", "", r#"{"data":{"repository":{"pullRequest":null}}}"#)), Err(Problem::Failed("No such pull request.".into())));
    }
}
