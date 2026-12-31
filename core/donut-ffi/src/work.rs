//! The Work modules through UniFFI: GitHub (#76, here) and Jira (#77, work_jira.rs) lists from the
//! host's own `gh` and `twg` logins, over the host's SSH connection. The commands are fixed and
//! their input goes on stdin (`donut_modules::{github, jira, work}`), so no repo name, search text
//! or JQL ever reaches a command line; the answers are parsed strictly there. Tokens never leave
//! the host.
//!
//! A CLI's own trouble (not installed, signed out, a locked keychain, too old, an error) comes back
//! as `problem` in the result, so the module can say what to do. Only a broken SSH connection is an
//! error.

use std::time::Duration;

use donut_modules::{github as gh, work};
use donut_ssh::{PtyEvent, Session};

use crate::{on_runtime, DonutError, SshSession};

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum WorkProblem {
    /// The CLI isn't installed on the host.
    Missing,
    /// The CLI isn't signed in.
    LoggedOut,
    /// gh's login sits in a locked macOS keychain: unlock it on the host (`security unlock-keychain`).
    KeychainLocked,
    /// The CLI is below its minimum version.
    Upgrade,
    /// The Watched view has no repos yet.
    NoRepos,
    Failed { detail: String },
}

impl From<work::Problem> for WorkProblem {
    fn from(p: work::Problem) -> Self {
        match p {
            work::Problem::Missing => WorkProblem::Missing,
            work::Problem::LoggedOut => WorkProblem::LoggedOut,
            work::Problem::KeychainLocked => WorkProblem::KeychainLocked,
            work::Problem::Upgrade => WorkProblem::Upgrade,
            work::Problem::NoRepos => WorkProblem::NoRepos,
            work::Problem::Failed(detail) => WorkProblem::Failed { detail },
        }
    }
}

/// Run one fixed CLI command with `stdin`, read its frame (bounded in time and size).
pub(crate) async fn run(session: &Session, command: &str, stdin: Vec<u8>) -> Result<Result<work::Frame, work::Problem>, DonutError> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(work::TIMEOUT_MS);
    let slow = || work::Problem::Failed("The host took too long to answer.".into());
    let Ok(stream) = tokio::time::timeout_at(deadline, session.open_stream(command)).await else { return Ok(Err(slow())) };
    let stream = stream?;
    stream.write(stdin)?;
    stream.eof()?;
    let mut out = Vec::new();
    let mut cut = false;
    loop {
        let Ok(ev) = tokio::time::timeout_at(deadline, stream.recv()).await else { return Ok(Err(slow())) };
        match ev {
            PtyEvent::Data(d) => {
                out.extend_from_slice(&d);
                if out.len() > work::MAX_OUTPUT {
                    out.truncate(work::MAX_OUTPUT);
                    cut = true;
                    break; // dropping the stream closes the channel
                }
            }
            PtyEvent::Exit(_) => {}
            PtyEvent::Closed => break,
        }
    }
    Ok(work::parse_frame(&out, cut))
}

// ---------------------------------------------------------------- GitHub

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhView {
    Mine,
    Watched,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhKind {
    Pr,
    Issue,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhPrState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhReview {
    Approved,
    ChangesRequested,
    Required,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhChecks {
    Passing,
    Failing,
    Pending,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhIssueState {
    Open,
    Closed,
    NotPlanned,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhCheckState {
    Success,
    Failure,
    Pending,
    Neutral,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhLabel {
    pub name: String,
    /// Six hex digits (no #), when GitHub's colour was one.
    pub color: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhPr {
    pub repo: String,
    pub number: u32,
    pub title: String,
    /// https only.
    pub url: Option<String>,
    pub state: GhPrState,
    pub review: Option<GhReview>,
    pub checks: Option<GhChecks>,
    /// Merged, Closed, Draft, Approved, Changes requested or Review required.
    pub state_label: String,
    pub branch: String,
    pub base: String,
    pub additions: u32,
    pub deletions: u32,
    pub author: String,
    pub updated_ms: Option<u64>,
    /// What Send to agent types: repo, number, author, title, state and link.
    pub line: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhIssue {
    pub repo: String,
    pub number: u32,
    pub title: String,
    pub url: Option<String>,
    pub state: GhIssueState,
    pub state_label: String,
    pub author: String,
    pub assignees: Vec<String>,
    pub labels: Vec<GhLabel>,
    pub comments: u32,
    pub updated_ms: Option<u64>,
    pub line: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhCheck {
    pub name: String,
    pub state: GhCheckState,
    pub url: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhReviewBy {
    pub author: String,
    /// APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED or PENDING.
    pub state: String,
    pub submitted_ms: Option<u64>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhPrDetail {
    pub pr: GhPr,
    /// The description as plain text (markdown), cleaned, at most 16 KiB.
    pub body: String,
    pub created_ms: Option<u64>,
    pub changed_files: u32,
    pub comments: u32,
    pub labels: Vec<GhLabel>,
    /// Requested reviewers (people and teams).
    pub requested: Vec<String>,
    pub reviews: Vec<GhReviewBy>,
    pub checks: Vec<GhCheck>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhSearchRequest {
    pub view: GhView,
    pub kind: GhKind,
    /// The search box: empty for the view's list, a repo (`owner/repo` or a watched repo's
    /// name) for its open ones, anything else is searched for in the watched repos.
    pub query: String,
    /// The module's `watch` setting, split (`workList`).
    pub watched: Vec<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhSearchResult {
    pub prs: Vec<GhPr>,
    pub issues: Vec<GhIssue>,
    /// GitHub's count (search answers the first 60).
    pub total: u32,
    /// The repo the query named, when it named one.
    pub repo: Option<String>,
    pub problem: Option<WorkProblem>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhPrResult {
    pub detail: Option<GhPrDetail>,
    pub problem: Option<WorkProblem>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GhRef {
    pub repo: String,
    pub number: u32,
}

fn label(l: gh::Label) -> GhLabel {
    GhLabel { name: l.name, color: l.color }
}

fn pr_record(p: gh::Pr) -> GhPr {
    GhPr {
        state_label: gh::pr_state_label(&p).into(),
        line: gh::pr_line(&p),
        state: match p.state {
            gh::PrState::Open => GhPrState::Open,
            gh::PrState::Draft => GhPrState::Draft,
            gh::PrState::Merged => GhPrState::Merged,
            gh::PrState::Closed => GhPrState::Closed,
        },
        review: p.review.map(|r| match r {
            gh::Review::Approved => GhReview::Approved,
            gh::Review::ChangesRequested => GhReview::ChangesRequested,
            gh::Review::Required => GhReview::Required,
        }),
        checks: p.checks.map(|c| match c {
            gh::Checks::Passing => GhChecks::Passing,
            gh::Checks::Failing => GhChecks::Failing,
            gh::Checks::Pending => GhChecks::Pending,
        }),
        repo: p.repo,
        number: p.number,
        title: p.title,
        url: p.url,
        branch: p.branch,
        base: p.base,
        additions: p.additions,
        deletions: p.deletions,
        author: p.author,
        updated_ms: p.updated_ms,
    }
}

fn issue_record(i: gh::Issue) -> GhIssue {
    GhIssue {
        state_label: gh::issue_state_label(&i).into(),
        line: gh::issue_line(&i),
        state: match i.state {
            gh::IssueState::Open => GhIssueState::Open,
            gh::IssueState::Closed => GhIssueState::Closed,
            gh::IssueState::NotPlanned => GhIssueState::NotPlanned,
        },
        repo: i.repo,
        number: i.number,
        title: i.title,
        url: i.url,
        author: i.author,
        assignees: i.assignees,
        labels: i.labels.into_iter().map(label).collect(),
        comments: i.comments,
        updated_ms: i.updated_ms,
    }
}

fn detail_record(d: gh::PrDetail) -> GhPrDetail {
    GhPrDetail {
        pr: pr_record(d.pr),
        body: d.body,
        created_ms: d.created_ms,
        changed_files: d.changed_files,
        comments: d.comments,
        labels: d.labels.into_iter().map(label).collect(),
        requested: d.requested,
        reviews: d.reviews.into_iter().map(|r| GhReviewBy { author: r.author, state: r.state, submitted_ms: r.submitted_ms }).collect(),
        checks: d
            .checks
            .into_iter()
            .map(|c| GhCheck {
                name: c.name,
                url: c.url,
                state: match c.state {
                    gh::CheckState::Success => GhCheckState::Success,
                    gh::CheckState::Failure => GhCheckState::Failure,
                    gh::CheckState::Pending => GhCheckState::Pending,
                    gh::CheckState::Neutral => GhCheckState::Neutral,
                },
            })
            .collect(),
    }
}

fn failed(p: work::Problem) -> GhSearchResult {
    GhSearchResult { prs: vec![], issues: vec![], total: 0, repo: None, problem: Some(p.into()) }
}

/// What a search box entry opens directly (`owner/repo#12`, `repo#12`, `#12` with one watched
/// repo); None when it's a search.
#[uniffi::export]
pub fn github_ref(query: String, watched: Vec<String>) -> Option<GhRef> {
    gh::parse_ref(&query, &watched).map(|(repo, number)| GhRef { repo, number })
}

/// A list setting's value (`"a/b, c/d"`) as its items.
#[uniffi::export]
pub fn work_list(value: String) -> Vec<String> {
    value.split([',', ' ', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// How long ago, as the Work panels say it: `5m`, `3h`, `2d`.
#[uniffi::export]
pub fn work_age(then_ms: u64, now_ms: u64) -> String {
    work::age(then_ms, now_ms)
}

#[uniffi::export]
impl SshSession {
    /// Open PRs or issues for a view (Mine: involving you; Watched: in the watched repos) or a
    /// search, through the host's `gh api graphql` (#76). At most 60 (`total` says how many).
    pub async fn github_search(&self, request: GhSearchRequest) -> Result<GhSearchResult, DonutError> {
        let view = match request.view {
            GhView::Mine => gh::View::Mine,
            GhView::Watched => gh::View::Watched,
        };
        let kind = match request.kind {
            GhKind::Pr => gh::Kind::Pr,
            GhKind::Issue => gh::Kind::Issue,
        };
        let (search, repo) = match gh::search_string(view, kind, &request.query, &request.watched) {
            Ok(s) => s,
            Err(p) => return Ok(failed(p)),
        };
        let s = self.inner.clone();
        on_runtime(async move {
            let f = match run(&s, gh::GH_COMMAND, gh::search_request(kind, &search).into_bytes()).await? {
                Ok(f) => f,
                Err(p) => return Ok(failed(p)),
            };
            Ok(match kind {
                gh::Kind::Pr => match gh::parse_prs(&f) {
                    Ok(found) => GhSearchResult { total: found.total, prs: found.items.into_iter().map(pr_record).collect(), issues: vec![], repo, problem: None },
                    Err(p) => failed(p),
                },
                gh::Kind::Issue => match gh::parse_issues(&f) {
                    Ok(found) => GhSearchResult { total: found.total, issues: found.items.into_iter().map(issue_record).collect(), prs: vec![], repo, problem: None },
                    Err(p) => failed(p),
                },
            })
        })
        .await
    }

    /// One PR's details: reviews, requested reviewers, labels, description and checks.
    pub async fn github_pr(&self, repo: String, number: u32) -> Result<GhPrResult, DonutError> {
        let Some(body) = gh::pr_request(&repo, number) else {
            return Ok(GhPrResult { detail: None, problem: Some(WorkProblem::Failed { detail: "Not a pull request donut can look up.".into() }) });
        };
        let s = self.inner.clone();
        on_runtime(async move {
            let parsed = run(&s, gh::GH_COMMAND, body.into_bytes()).await?.and_then(|f| gh::parse_pr(&f));
            Ok(match parsed {
                Ok(d) => GhPrResult { detail: Some(detail_record(d)), problem: None },
                Err(p) => GhPrResult { detail: None, problem: Some(p.into()) },
            })
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_values_split() {
        assert_eq!(work_list("acme/rocket, acme/fuel".into()), ["acme/rocket", "acme/fuel"]);
        assert!(work_list("".into()).is_empty());
        assert_eq!(github_ref("rocket#4".into(), vec!["acme/rocket".into()]), Some(GhRef { repo: "acme/rocket".into(), number: 4 }));
        assert_eq!(work_age(0, 120_000), "2m");
    }
}
