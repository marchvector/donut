//! The Spaces, Agents, Tabs and Panes modules' feed end to end (#72 #73): the app's real
//! `HcHub.herdr()` over SSH to testsshd's fake hc and fake herdr-app (fakes/herdr.rs) in the
//! `herdr-plus` scenario: the doc and another machine's, git info and ~/.herdr-nest.json read over
//! SSH and `machine.exec`, the agents list with helpers and nesting, a pin written as a label, and
//! a New tab adopted into the doc and announced live.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use donut_ffi::{DonutError, HcHub, HerdrEntryKind, HerdrFeed, HerdrPrefs, HerdrSettings, HerdrStatus, HerdrView, HostTarget, SshSession};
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

struct Hub;
impl donut_ffi::HubObserver for Hub {
    fn on_agents_changed(&self) {}
    fn on_hub_status(&self, _problem: Option<String>) {}
}

#[derive(Default)]
struct Changes(AtomicU32);
impl donut_ffi::HerdrObserver for Changes {
    fn on_herdr_changed(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn settings(sort: &str, helpers: &str) -> HerdrSettings {
    HerdrSettings { space_tabs: "click".into(), split_panes: "true".into(), sort: sort.into(), helpers: helpers.into() }
}

struct Live {
    _server: common::Server,
    ssh: Arc<SshSession>,
    _hub: Arc<HcHub>,
    feed: Arc<HerdrFeed>,
    changes: Arc<Changes>,
}

async fn connect() -> Live {
    let server = common::start("herdr-plus", &["--scenario", "herdr-plus", "--no-mosh"]);
    let mut b = [6u8; 32];
    b[0] = 4;
    let t = HostTarget { host: server.ip.clone(), port: server.port, user: "tester".into(), host_key_pin: Some(server.pin.clone()) };
    let ssh = SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects");
    let hub = ssh.open_hub(Arc::new(Hub)).await.expect("hub");
    let changes = Arc::new(Changes::default());
    let feed = hub.clone().herdr(changes.clone());
    Live { _server: server, ssh, _hub: hub, feed, changes }
}

/// The view once `ok` holds, or panic with the last one.
async fn until(feed: &HerdrFeed, prefs: &Arc<HerdrPrefs>, s: &HerdrSettings, what: &str, ok: impl Fn(&HerdrView) -> bool) -> HerdrView {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let v = feed.view(prefs.clone(), s.clone());
        if ok(&v) {
            return v;
        }
        assert!(Instant::now() < end, "{what}: never happened; last view: {v:#?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn spaces_tabs_git_and_nesting_from_the_host_and_lab() {
    let l = connect().await;
    let prefs = HerdrPrefs::new(None);
    let s = settings("priority", "show");
    let v = until(&l.feed, &prefs, &s, "the layout and git", |v| v.loaded && v.spaces.len() == 4 && v.spaces[0].git.is_some()).await;
    let names: Vec<(&str, u32)> = v.spaces.iter().map(|s| (s.name.as_str(), s.depth)).collect();
    assert_eq!(names, [("api", 0), ("web", 0), ("docs", 1), ("gpu", 0)], "docs nests under web, read from ~/.herdr-nest.json over SSH");
    let api = &v.spaces[0];
    assert_eq!(api.git_tail.as_deref(), Some("acme-api · spike"));
    assert_eq!(api.git.as_ref().map(|g| (g.ahead, g.behind)), Some((2, 1)));
    assert_eq!(api.status, Some(HerdrStatus::Blocked));
    let gpu = v.spaces.iter().find(|s| s.id == "lab/sp-gpu").expect("lab's space, through doc.get {on}");
    assert_eq!(gpu.tabs[0].panes[0].terminal.as_deref(), Some("lab/t1"));
    let gpu = until(&l.feed, &prefs, &s, "lab's git through machine.exec", |v| v.spaces.iter().any(|s| s.id == "lab/sp-gpu" && s.git.is_some())).await;
    assert_eq!(gpu.spaces.iter().find(|s| s.id == "lab/sp-gpu").unwrap().git.as_ref().unwrap().repo, "gpu-lab");
    // The strip and the pane switcher follow the phone-local selection.
    assert_eq!(v.strip.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["server", "Write the migration"]);
    assert_eq!(v.panes.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), ["Fix the login flow", "zsh", "Rotate the session keys"]);
    prefs.select_pane("tb-server".into(), "p-t3".into());
    prefs.set_zoomed(true);
    let v = l.feed.view(prefs.clone(), s.clone());
    assert_eq!((v.active_pane.as_deref(), v.zoomed), (Some("p-t3"), true));
    assert!(l.changes.0.load(Ordering::SeqCst) > 0, "the observer heard about it");
    l.feed.stop();
    l.ssh.disconnect().await;
}

#[tokio::test]
async fn agents_with_helpers_nesting_and_a_pin() {
    let l = connect().await;
    let prefs = HerdrPrefs::new(None);
    let s = settings("priority", "folded");
    let v = until(&l.feed, &prefs, &s, "the agents", |v| v.loaded && v.agents == 4).await;
    assert_eq!(v.need_you, 1);
    assert_eq!(v.groups.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(), ["Pinned", "Needs you", "Working"]);
    let t1 = v.groups[2].entries.iter().find(|e| e.address == "t1").unwrap();
    assert_eq!((t1.title.as_str(), t1.detail.as_deref(), t1.helper_count, t1.folded), ("api", Some("server"), 2, true), "helpers: folded");
    let t3 = &v.groups[1].entries;
    assert_eq!((t3[0].address.as_str(), t3[1].address.as_str(), t3[1].kind), ("t3", "t4", HerdrEntryKind::Nested), "t4 is nested under t3 by its label");
    assert_eq!(v.groups[2].entries.last().unwrap().machine.as_deref(), Some("lab"));
    // Unfolding is the phone's own; the helpers show with their depth.
    prefs.set_fold("t1".into(), false);
    let v = l.feed.view(prefs.clone(), s.clone());
    let depths: Vec<(&str, u32)> = v.groups[2].entries.iter().map(|e| (e.address.as_str(), e.depth)).collect();
    assert_eq!(&depths[..3], [("t1", 0), ("t7", 1), ("t8", 2)]);
    // A pin is a label hc keeps: it comes back through the hub's events.
    l.feed.set_pinned("t1".into(), true).await.expect("pinned");
    let v = until(&l.feed, &prefs, &s, "t1 pinned", |v| v.groups[0].entries.iter().any(|e| e.address == "t1" && e.pinned)).await;
    assert_eq!(v.groups[0].title, "Pinned");
    l.feed.set_pinned("t1".into(), false).await.expect("unpinned");
    until(&l.feed, &prefs, &s, "t1 unpinned", |v| !v.groups[0].entries.iter().any(|e| e.address == "t1")).await;
    assert!(l.feed.set_pinned("t1; rm -rf ~".into(), true).await.is_err(), "a bad address never reaches hc");
    l.feed.stop();
    l.ssh.disconnect().await;
}

#[tokio::test]
async fn a_new_tab_is_adopted_into_the_space_live() {
    let l = connect().await;
    let prefs = HerdrPrefs::new(None);
    let s = settings("priority", "show");
    until(&l.feed, &prefs, &s, "the layout", |v| v.loaded && !v.spaces.is_empty()).await;
    let new = l.feed.new_tab("sp-api".into(), true, "add a health check".into()).await.expect("started");
    assert!(new.tab_id.starts_with("tb") && new.started.address.starts_with('t'), "{new:?}");
    prefs.select_tab("sp-api".into(), new.tab_id.clone());
    // herdr-app (the fake) adopts it and its doc event reaches the feed without a poll.
    let v = until(&l.feed, &prefs, &s, "the adopted tab", |v| v.strip.iter().any(|t| t.id == new.tab_id && !t.pending && t.active)).await;
    assert_eq!(v.active_tab.as_deref(), Some(new.tab_id.as_str()));
    assert_eq!(v.panes[0].terminal.as_deref(), Some(new.started.address.as_str()));
    // A shell tab on another machine.
    let shell = l.feed.new_tab("lab/sp-gpu".into(), false, String::new()).await.expect("a shell on lab");
    assert!(shell.tab_id.starts_with("lab/tb") && shell.started.address.starts_with("lab/t"), "{shell:?}");
    assert!(l.feed.new_tab("sp-nope".into(), false, String::new()).await.is_err(), "not a space in the layout");
    l.feed.stop();
    l.ssh.disconnect().await;
}
