//! The Work modules end to end (#76 GitHub, #77 Jira): the app's real `SshSession::github_search`,
//! `github_pr` and `jira_issues` over SSH to testsshd's fake gh and twg (fakes/github.rs,
//! fakes/jira.rs) for the work scenario's hosts. The request goes on the command's stdin, the
//! frame comes back, the core parses it.

mod common;

use std::sync::Arc;

use donut_ffi::{DonutError, GhKind, GhSearchRequest, GhView, HostTarget, JiraRequest, JiraView, SshSession, WorkProblem};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;

struct Signer(SigningKey);

impl donut_ffi::DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "test").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, DonutError> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

async fn connect(scenario: &str) -> (common::Server, Arc<SshSession>) {
    let s = common::start(&format!("work-{}", scenario.replace('#', "-")), &["--scenario", scenario, "--no-mosh"]);
    let mut b = [7u8; 32];
    b[0] = 3;
    let t = HostTarget { host: s.ip.clone(), port: s.port, user: "tester".into(), host_key_pin: Some(s.pin.clone()) };
    let ssh = SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects");
    (s, ssh)
}

fn req(view: GhView, kind: GhKind, query: &str, watched: &[&str]) -> GhSearchRequest {
    GhSearchRequest { view, kind, query: query.into(), watched: watched.iter().map(|s| s.to_string()).collect() }
}

#[tokio::test]
async fn mine_watched_search_and_a_pr() {
    let (_s, ssh) = connect("work#ready").await;
    let mine = ssh.github_search(req(GhView::Mine, GhKind::Pr, "", &[])).await.unwrap();
    assert_eq!(mine.problem, None);
    assert_eq!(mine.prs.iter().map(|p| p.number).collect::<Vec<_>>(), [12, 15]);
    let p = &mine.prs[0];
    assert_eq!((p.state_label.as_str(), p.branch.as_str(), p.additions, p.deletions), ("Approved", "feat/countdown", 120, 7));
    assert_eq!(p.line, "PR acme-labs/rocket#12 by ada-l: Add the countdown widget (approved, checks failing) - https://github.com/acme-labs/rocket/pull/12");

    let watched = ssh.github_search(req(GhView::Watched, GhKind::Issue, "", &["acme-labs/fuel"])).await.unwrap();
    assert_eq!(watched.issues.iter().map(|i| i.number).collect::<Vec<_>>(), [7]);
    let none = ssh.github_search(req(GhView::Watched, GhKind::Pr, "", &[])).await.unwrap();
    assert_eq!(none.problem, Some(WorkProblem::NoRepos));

    let found = ssh.github_search(req(GhView::Mine, GhKind::Pr, "telemetry", &["acme-labs/rocket", "acme-labs/fuel"])).await.unwrap();
    assert_eq!(found.prs.iter().map(|p| p.number).collect::<Vec<_>>(), [16]);
    let repo = ssh.github_search(req(GhView::Mine, GhKind::Pr, "fuel", &["acme-labs/fuel"])).await.unwrap();
    assert_eq!((repo.repo.as_deref(), repo.prs.len()), (Some("acme-labs/fuel"), 2));

    let d = ssh.github_pr("acme-labs/rocket".into(), 12).await.unwrap().detail.expect("PR 12");
    assert!(d.body.starts_with("Adds the countdown widget"));
    assert_eq!(d.requested, ["cy-m", "launch-team"]);
    assert_eq!((d.reviews.len(), d.checks.len(), d.labels[0].name.as_str()), (1, 2, "ui"));
    let gone = ssh.github_pr("acme-labs/rocket".into(), 99).await.unwrap();
    assert!(matches!(gone.problem, Some(WorkProblem::Failed { .. })));
    ssh.disconnect().await;
}

#[tokio::test]
async fn a_keychain_locked_since_the_probe_is_surfaced() {
    let (_s, ssh) = connect("work#relocked").await;
    let r = ssh.github_search(req(GhView::Mine, GhKind::Pr, "", &[])).await.unwrap();
    assert_eq!((r.problem, r.prs.len()), (Some(WorkProblem::KeychainLocked), 0));
    let d = ssh.github_pr("acme-labs/rocket".into(), 12).await.unwrap();
    assert_eq!(d.problem, Some(WorkProblem::KeychainLocked));
    ssh.disconnect().await;
}

#[tokio::test]
async fn hostile_fixtures_are_cleaned() {
    let (_s, ssh) = connect("work#hostile").await;
    let r = ssh.github_search(req(GhView::Mine, GhKind::Pr, "", &[])).await.unwrap();
    assert_eq!(r.prs.iter().map(|p| p.number).collect::<Vec<_>>(), [66, 67], "a bad repo is dropped");
    let p = &r.prs[0];
    let shown = format!("{}{}{}{}", p.title, p.author, p.branch, p.line);
    assert!(!shown.chars().any(donut_modules::probe::is_hidden), "{shown:?}");
    assert_eq!(p.title, "Fix red and gnp.exe zero");
    assert_eq!(r.prs[1].url, None, "a javascript: link never reaches the app");
    let d = ssh.github_pr("acme-labs/rocket".into(), 66).await.unwrap().detail.unwrap();
    assert!(d.body.len() <= 16 * 1024 && d.body.starts_with("Click here"), "{:?}", &d.body[..40]);
    let i = ssh.github_search(req(GhView::Mine, GhKind::Issue, "", &[])).await.unwrap();
    assert_eq!((i.issues[0].title.as_str(), i.issues[0].labels[0].name.as_str(), i.issues[0].labels[0].color.clone()), ("Label evil", "x", None));
    ssh.disconnect().await;
}

fn jira(view: JiraView, projects: &[&str], query: &str) -> JiraRequest {
    JiraRequest { view, projects: projects.iter().map(|s| s.to_string()).collect(), query: query.into() }
}

#[tokio::test]
async fn jira_views_pages_groups_and_search() {
    let (_s, ssh) = connect("work#ready").await;
    let mine = ssh.jira_issues(jira(JiraView::Mine, &[], "")).await.unwrap();
    assert_eq!(mine.problem, None);
    assert_eq!(mine.count, 3, "two pages of two, done ones left out");
    assert_eq!(mine.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["To Do", "In Progress", "Code Review"]);
    let wip = &mine.groups[1].issues[0];
    assert_eq!((wip.key.as_str(), wip.parent_key.as_deref(), wip.priority.as_str()), ("ROCK-12", Some("ROCK-1"), "High"));
    assert_eq!(wip.line, "Jira ROCK-12 (Bug, In Progress, High): Countdown freezes when the launch is held - https://acme.example.net/browse/ROCK-12");

    let sprint = ssh.jira_issues(jira(JiraView::Sprint, &["FUEL"], "")).await.unwrap();
    assert_eq!(sprint.groups.iter().flat_map(|g| g.issues.iter().map(|i| i.key.as_str())).collect::<Vec<_>>(), ["FUEL-7"]);
    let all = ssh.jira_issues(jira(JiraView::All, &[], "telemetry")).await.unwrap();
    assert_eq!(all.groups[0].issues[0].key, "FUEL-9");
    let one = ssh.jira_issues(jira(JiraView::Mine, &[], "rock-2")).await.unwrap();
    assert_eq!(one.groups[0].issues[0].key, "ROCK-2", "a key opens that issue, done or not");
    ssh.disconnect().await;
}

#[tokio::test]
async fn jira_signed_out_since_the_probe_is_surfaced() {
    let (_s, ssh) = connect("work#relocked").await;
    let r = ssh.jira_issues(jira(JiraView::Mine, &[], "")).await.unwrap();
    assert_eq!((r.problem, r.count), (Some(WorkProblem::LoggedOut), 0));
    ssh.disconnect().await;
}

#[tokio::test]
async fn hostile_jira_is_cleaned() {
    let (_s, ssh) = connect("work#hostile").await;
    let r = ssh.jira_issues(jira(JiraView::Mine, &[], "")).await.unwrap();
    let issues: Vec<_> = r.groups.iter().flat_map(|g| g.issues.iter()).collect();
    assert_eq!(issues.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["ROCK-67", "ROCK-66"], "a bad key is dropped");
    let evil = issues[1];
    assert_eq!((evil.summary.as_str(), evil.status.as_str(), evil.url.clone()), ("Evil summary", "In Progress", None));
    let shown: String = issues.iter().map(|i| format!("{}{}{}{:?}", i.summary, i.status, i.line, i.assignee)).collect();
    assert!(!shown.chars().any(donut_modules::probe::is_hidden), "{shown:?}");
    assert!(issues[0].summary.len() <= 300);
    ssh.disconnect().await;
}
