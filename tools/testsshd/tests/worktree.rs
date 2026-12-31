//! The Files and Changes modules end to end (#75): the app's real `HostGit` and
//! `HcHub::working_folders` over SSH to testsshd's `changes` scenario, whose repos are real and
//! whose worktree command runs the real script (fakes/worktree.rs).

mod common;

use std::sync::Arc;

use donut_ffi::{focus_folder, ChangeKind, DonutError, HcHub, HostGit, HostTarget, HubObserver, SshSession};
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

struct Quiet;
impl HubObserver for Quiet {
    fn on_agents_changed(&self) {}
    fn on_hub_status(&self, _: Option<String>) {}
}

async fn connect(s: &common::Server) -> Arc<SshSession> {
    let mut b = [5u8; 32];
    b[0] = 4;
    let t = HostTarget { host: s.ip.clone(), port: s.port, user: "tester".into(), host_key_pin: Some(s.pin.clone()) };
    SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects")
}

fn real(s: &common::Server) -> String {
    std::fs::canonicalize(&s.sandbox).unwrap().to_str().unwrap().to_owned()
}

#[tokio::test]
async fn folders_follow_the_layout_and_the_focused_agent() {
    let s = common::start("worktree-folders", &["--scenario", "changes", "--no-mosh"]);
    let ssh = connect(&s).await;
    let hub: Arc<HcHub> = ssh.open_hub(Arc::new(Quiet)).await.expect("hub opens");
    let root = real(&s);
    let folders = hub.working_folders().await;
    let paths: Vec<String> = folders.iter().map(|f| f.path.trim_start_matches(&root).to_owned()).collect();
    assert_eq!(paths, ["/work/app/src", "/work/app", "/work/fresh", "/notes"], "{folders:#?}");
    assert_eq!(folders[0].label, "app");
    assert_eq!(focus_folder(folders.clone(), Some("t2".into())), Some(format!("{root}/work/fresh")));
    assert_eq!(focus_folder(folders, None), Some(format!("{root}/work/app/src")), "nothing focused: the first space's agent");
    hub.stop();
    ssh.disconnect().await;
}

#[tokio::test]
async fn status_diff_and_commit_over_ssh() {
    let s = common::start("worktree-git", &["--scenario", "changes", "--no-mosh"]);
    let ssh = connect(&s).await;
    let git = HostGit::new(ssh.clone());
    let root = real(&s);

    let st = git.status(format!("{root}/work/app/src")).await.unwrap();
    assert_eq!(st.problem, None);
    assert_eq!(st.root.as_deref(), Some(format!("{root}/work/app").as_str()));
    assert_eq!((st.branch.as_str(), st.has_head, st.added, st.removed), ("main", true, 3, 3));
    let mut files: Vec<(String, ChangeKind)> = st.files.iter().map(|f| (f.path.clone(), f.kind)).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(files, [("notes/new.md".into(), ChangeKind::Added), ("old.txt".into(), ChangeKind::Deleted), ("src/app.py".into(), ChangeKind::Modified)]);

    let repo = st.root.clone().unwrap();
    let d = git.diff(repo.clone(), "src/app.py".into()).await.unwrap();
    assert_eq!((d.added, d.removed), (3, 2), "{d:?}");
    let new = git.diff(repo.clone(), "notes/new.md".into()).await.unwrap();
    assert_eq!(new.added, 1);
    assert!(git.diff(repo.clone(), "../escape".into()).await.is_err(), "refused before it is sent");

    let fresh = git.status(format!("{root}/work/fresh")).await.unwrap();
    assert_eq!((fresh.branch.as_str(), fresh.files.len()), ("spike", 2), "{fresh:?}");
    let notes = git.status(format!("{root}/notes")).await.unwrap();
    assert_eq!(notes.problem.as_deref(), Some("Not a git repository"));
    let outside = git.status("/etc".into()).await.unwrap();
    assert_eq!(outside.problem.as_deref(), Some("The folder is gone"), "the fake never leaves its sandbox");

    assert!(git.commit(repo.clone(), " \n ".into()).await.is_err(), "an empty message is refused");
    let c = git.commit(repo.clone(), "feat: from the phone; it's \"quoted\" $(touch pwned)".into()).await.unwrap();
    assert!(c.ok, "{c:?}");
    assert!(c.hash.is_some());
    assert!(!std::path::Path::new(&repo).join("pwned").exists());
    let after = git.status(repo.clone()).await.unwrap();
    assert!(after.files.is_empty(), "everything was committed: {after:?}");
    let again = git.commit(repo, "again".into()).await.unwrap();
    assert!(!again.ok && !again.output.is_empty(), "nothing to commit is reported: {again:?}");
    ssh.disconnect().await;
}
