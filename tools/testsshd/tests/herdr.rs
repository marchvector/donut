//! The Spaces, Agents, Tabs and Panes modules' feed end to end (#72 #73): the app's real
//! `HcHub.herdr()` over SSH to testsshd's fake hc and fake herdr-app (fakes/herdr.rs) in the
//! `herdr-plus` scenario: the doc and another machine's, git info and ~/.herdr-nest.json read over
//! SSH and `machine.exec`, the agents list with helpers and nesting, a pin written as a label, and
//! a New tab adopted into the doc and announced live.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use donut_ffi::{claude_account_card, focus_folder, DonutError, HcHub, HerdrEntryKind, HerdrFeed, HerdrPrefs, HerdrSettings, HerdrStatus, HerdrView, HostTarget, SshSession};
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
    connect_to("herdr-plus").await
}

async fn connect_to(scenario: &str) -> Live {
    let server = common::start(scenario, &["--scenario", scenario, "--no-mosh"]);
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
    // Refused before hc is asked (the fake would refuse it too, so check whose refusal it is).
    let err = l.feed.set_pinned("t1; rm -rf ~".into(), true).await.expect_err("a bad address");
    assert!(matches!(&err, DonutError::Network { detail } if detail == "bad terminal address"), "a bad address never reaches hc: {err:?}");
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
    // A shell tab reads as its shell (what the apps' New tab shows).
    let sh = l.feed.new_tab("sp-api".into(), false, String::new()).await.expect("a shell");
    prefs.select_tab("sp-api".into(), sh.tab_id.clone());
    let v = until(&l.feed, &prefs, &s, "the shell tab", |v| v.strip.iter().any(|t| t.id == sh.tab_id && !t.pending)).await;
    assert_eq!(v.strip.iter().find(|t| t.id == sh.tab_id).unwrap().label, "zsh");
    // A shell tab on another machine.
    let shell = l.feed.new_tab("lab/sp-gpu".into(), false, String::new()).await.expect("a shell on lab");
    assert!(shell.tab_id.starts_with("lab/tb") && shell.started.address.starts_with("lab/t"), "{shell:?}");
    let err = l.feed.new_tab("sp-nope".into(), false, String::new()).await.expect_err("not a space");
    assert!(matches!(&err, DonutError::Network { detail } if detail.contains("isn't in the layout")), "not a space in the layout: {err:?}");
    l.feed.stop();
    l.ssh.disconnect().await;
}

/// herdr-broken: a host doc that isn't one, a machine doc that's a string, a hostile one, an
/// unreachable machine and a nest file that isn't JSON. The problem is reported, the usable parts
/// shown (cleaned), and the agents list still works.
#[tokio::test]
async fn a_broken_host_reports_and_keeps_the_usable_parts() {
    let l = connect_to("herdr-broken").await;
    let prefs = HerdrPrefs::new(None);
    let s = settings("priority", "show");
    let v = until(&l.feed, &prefs, &s, "the problem and zoo's space", |v| v.loaded && v.problem.is_some() && !v.spaces.is_empty()).await;
    assert!(v.problem.as_deref().unwrap().contains("no spaces list"), "{:?}", v.problem);
    let ids: Vec<&str> = v.spaces.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["zoo/sp-zoo"], "lab's string doc, far (unreachable) and the path id are not spaces");
    let zoo = &v.spaces[0];
    assert_eq!((zoo.name.as_str(), zoo.folder.as_deref(), zoo.depth), ("zooevil[2J", None, 0), "cleaned; a relative folder dropped; the bad nest file nests nothing");
    let terminals: Vec<Option<&str>> = zoo.tabs[0].panes.iter().map(|p| p.terminal.as_deref()).collect();
    assert_eq!(terminals, [None, Some("zoo/t1")], "a shell line is not a terminal");
    assert!(v.skipped >= 1, "the path id counted as skipped");
    assert_eq!((v.agents, v.need_you), (2, 1), "the agents list works without the host's layout");
    let t1 = v.groups.iter().flat_map(|g| &g.entries).find(|e| e.address == "t1").unwrap();
    assert_eq!((t1.space_id.as_deref(), t1.title.as_str()), (None, "Fix the build"), "an agent in no space reads as itself");
    l.feed.stop();
    l.ssh.disconnect().await;
}

/// Picking a pane or an agent focuses it (slice 35): the view's `focused` is what Files and Changes
/// follow (`focus_folder`) and what Account's `session` card reads, end to end over SSH.
#[tokio::test]
async fn a_picked_pane_or_agent_is_the_focus_for_files_changes_and_account() {
    let l = connect().await;
    let prefs = HerdrPrefs::new(None);
    let s = settings("priority", "show");
    let v = until(&l.feed, &prefs, &s, "the layout and agents", |v| v.loaded && !v.groups.is_empty()).await;
    assert_eq!(v.focused, None, "nothing picked yet");
    let hub = &l._hub;
    let folders = hub.working_folders().await;
    let accounts = l.ssh.claude_accounts().await.expect("accounts");
    assert_eq!(claude_account_card(accounts.clone(), "session".into(), v.focused.clone()).account.map(|a| a.number), Some(2), "unfocused: the default");
    // An agent picked in Agents: t3, pinned to account #1, in the api space's server tab.
    let t3 = v.groups.iter().flat_map(|g| &g.entries).find(|e| e.address == "t3").cloned().expect("t3 listed");
    prefs.focus_agent(t3);
    let v = l.feed.view(prefs.clone(), s.clone());
    assert_eq!((v.focused.as_deref(), v.active_pane.as_deref()), (Some("t3"), Some("p-t3")));
    assert_eq!(focus_folder(folders.clone(), v.focused.clone()).as_deref(), Some("/home/fake/src/api"));
    let card = claude_account_card(accounts.clone(), "session".into(), v.focused.clone());
    assert_eq!((card.account.map(|a| a.number), card.pinned, card.session.as_deref()), (Some(1), true, Some("t3")));
    assert_eq!(claude_account_card(accounts.clone(), "local".into(), v.focused.clone()).account.map(|a| a.number), Some(2), "local stays the host's login");
    // A space picked in Spaces: its selected pane, t5 in web.
    prefs.select_space("sp-web".into());
    let v = l.feed.view(prefs.clone(), s.clone());
    assert_eq!(v.focused.as_deref(), Some("t5"));
    assert_eq!(focus_folder(folders, v.focused.clone()).as_deref(), Some("/home/fake/src/web"));
    l.feed.stop();
    l.ssh.disconnect().await;
}
