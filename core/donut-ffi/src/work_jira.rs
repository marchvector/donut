//! Jira (#77) through UniFFI: the host's `twg` (Atlassian's CLI, its own saved login) in a login
//! shell, read-only. The argv is built and allow-listed in `donut_modules::jira` and goes to the
//! fixed command on stdin, one argument per line; the answer is parsed strictly there. See work.rs
//! for how problems come back.

use donut_modules::{jira, work};
use donut_ssh::Session;

use crate::work::{run, WorkProblem};
use crate::{on_runtime, DonutError, SshSession};

#[uniffi::export]
impl SshSession {
    /// Jira issues for a view (Mine, Sprint, All) or a search (a key, text or JQL), through the
    /// host's `twg` in a login shell, read-only (#77). Grouped by status, at most 100.
    pub async fn jira_issues(&self, request: JiraRequest) -> Result<JiraResult, DonutError> {
        let view = match request.view {
            JiraView::Mine => jira::View::Mine,
            JiraView::Sprint => jira::View::Sprint,
            JiraView::All => jira::View::All,
        };
        let s = self.inner.clone();
        on_runtime(async move {
            let q = request.query.trim().to_ascii_uppercase();
            let mut found: Vec<jira::Issue> = Vec::new();
            let mut more = false;
            if let Some(argv) = jira::get_argv(&q, None) {
                match fetch(&s, &argv).await? {
                    Ok(p) => found = p.issues,
                    Err(p) => return Ok(jira_failed(p)),
                }
            } else {
                let jql = jira::jql(view, &request.projects, &request.query);
                let mut after: Option<String> = None;
                for _ in 0..jira::MAX_PAGES {
                    let argv = jira::query_argv(&jql, jira::MAX_ISSUES - found.len(), after.as_deref(), None);
                    let page = match fetch(&s, &argv).await? {
                        Ok(p) => p,
                        Err(p) => return Ok(jira_failed(p)),
                    };
                    let before = found.len();
                    found.extend(page.issues);
                    jira::dedupe(&mut found);
                    let got = found.len() - before;
                    after = page.next;
                    if found.len() >= jira::MAX_ISSUES {
                        more = after.is_some() || found.len() > jira::MAX_ISSUES;
                        break;
                    }
                    if after.is_none() || got == 0 {
                        break;
                    }
                }
                // Out of pages with the host still offering more: say there's more.
                more = more || after.is_some();
                found.truncate(jira::MAX_ISSUES);
            }
            let count = found.len() as u32;
            Ok(JiraResult { groups: jira::groups(&found).into_iter().map(group_record).collect(), count, more, problem: None })
        })
        .await
    }
}

async fn fetch(s: &Session, argv: &[String]) -> Result<Result<jira::Page, work::Problem>, DonutError> {
    let Some(stdin) = jira::stdin_for(argv) else {
        return Ok(Err(work::Problem::Failed("Refused a twg call that isn't a read.".into())));
    };
    Ok(run(s, jira::TWG_COMMAND, stdin).await?.and_then(|f| jira::parse_page(&f)))
}

// ---------------------------------------------------------------- Jira

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum JiraView {
    Mine,
    Sprint,
    All,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum JiraTone {
    Todo,
    Progress,
    Review,
    Blocked,
    Done,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum JiraPriority {
    Highest,
    High,
    Medium,
    Low,
    Other,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct JiraIssue {
    pub key: String,
    /// https only.
    pub url: Option<String>,
    pub summary: String,
    pub status: String,
    pub tone: JiraTone,
    pub issue_type: String,
    pub priority: String,
    pub priority_level: JiraPriority,
    pub assignee: Option<String>,
    pub updated_ms: Option<u64>,
    pub parent_key: Option<String>,
    pub parent_summary: Option<String>,
    /// What Send to agent types: key, type, status, priority, summary and link.
    pub line: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct JiraGroup {
    pub name: String,
    pub tone: JiraTone,
    pub issues: Vec<JiraIssue>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct JiraRequest {
    pub view: JiraView,
    /// The module's `projects` setting, split (`workList`): Sprint covers only these.
    pub projects: Vec<String>,
    /// The search box: a key opens that issue, JQL is ANDed in, other text is searched for.
    pub query: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct JiraResult {
    pub groups: Vec<JiraGroup>,
    pub count: u32,
    /// More than 100 matched: search to narrow it down.
    pub more: bool,
    pub problem: Option<WorkProblem>,
}

fn tone(t: jira::Tone) -> JiraTone {
    match t {
        jira::Tone::Todo => JiraTone::Todo,
        jira::Tone::Progress => JiraTone::Progress,
        jira::Tone::Review => JiraTone::Review,
        jira::Tone::Blocked => JiraTone::Blocked,
        jira::Tone::Done => JiraTone::Done,
    }
}

fn jira_issue(i: jira::Issue) -> JiraIssue {
    JiraIssue {
        line: jira::issue_line(&i),
        tone: tone(i.tone),
        priority_level: match i.priority_level {
            jira::Priority::Highest => JiraPriority::Highest,
            jira::Priority::High => JiraPriority::High,
            jira::Priority::Medium => JiraPriority::Medium,
            jira::Priority::Low => JiraPriority::Low,
            jira::Priority::Other => JiraPriority::Other,
        },
        key: i.key,
        url: i.url,
        summary: i.summary,
        status: i.status,
        issue_type: i.issue_type,
        priority: i.priority,
        assignee: i.assignee,
        updated_ms: i.updated_ms,
        parent_key: i.parent_key,
        parent_summary: i.parent_summary,
    }
}

fn group_record(g: jira::Group) -> JiraGroup {
    JiraGroup { name: g.name, tone: tone(g.tone), issues: g.issues.into_iter().map(jira_issue).collect() }
}

fn jira_failed(p: work::Problem) -> JiraResult {
    JiraResult { groups: vec![], count: 0, more: false, problem: Some(p.into()) }
}
