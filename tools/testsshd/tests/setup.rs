//! Guided host setup end to end (#78): the app's real `SshSession::run_setup_step` over SSH to
//! testsshd's fake setup (fakes/setup.rs) for the setup scenario's hosts, streaming each step's
//! output, then `probe_host` again, as the apps do after a setup.

mod common;

use std::sync::{Arc, Mutex};

use donut_ffi::{setup_plan, setup_suggestions, DonutError, HostFacts, HostModules, HostTarget, SetupInputValue, SetupObserver, SetupStepResult, SshSession};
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

#[derive(Default)]
struct Seen {
    lines: Mutex<Vec<String>>,
    codes: Mutex<Vec<(String, String)>>,
    cancel: Mutex<bool>,
}

impl SetupObserver for Seen {
    fn on_output(&self, lines: Vec<String>) {
        self.lines.lock().unwrap().extend(lines);
    }
    fn on_device_code(&self, code: String, url: String) {
        self.codes.lock().unwrap().push((code, url));
    }
    fn is_cancelled(&self) -> bool {
        *self.cancel.lock().unwrap()
    }
}

struct Host {
    _server: common::Server,
    ssh: Arc<SshSession>,
    facts: HostFacts,
}

async fn connect(scenario: &str) -> Host {
    let server = common::start(&scenario.replace('#', "-"), &["--scenario", scenario, "--no-mosh"]);
    let mut b = [5u8; 32];
    b[0] = 3;
    let t = HostTarget { host: server.ip.clone(), port: server.port, user: "tester".into(), host_key_pin: Some(server.pin.clone()) };
    let ssh = SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects");
    let facts = ssh.probe_host().await.expect("probe");
    Host { _server: server, ssh, facts }
}

impl Host {
    /// Run every step of `action`'s plan in order (stopping at the first that fails), then probe
    /// again. Returns each step's result and everything it printed.
    async fn run(&mut self, action: &str, inputs: &[(&str, &str)]) -> (Vec<SetupStepResult>, Arc<Seen>) {
        let plan = setup_plan(action.into(), Some(self.facts.clone()));
        assert!(plan.unsupported.is_none(), "{action}: {:?}", plan.unsupported);
        let seen = Arc::new(Seen::default());
        let inputs: Vec<SetupInputValue> = inputs.iter().map(|(k, v)| SetupInputValue { key: (*k).into(), value: (*v).into() }).collect();
        let mut out = vec![];
        for i in 0..plan.steps.len() {
            let r = self.ssh.run_setup_step(action.into(), Some(self.facts.clone()), i as u32, inputs.clone(), seen.clone()).await.expect("step runs");
            let ok = r.ok;
            out.push(r);
            if !ok {
                break;
            }
        }
        self.facts = self.ssh.probe_host().await.expect("probe again");
        (out, seen)
    }

    fn setup_action(&self, module: &str) -> Option<String> {
        let m = HostModules::new(None, None);
        m.set_facts(Some(self.facts.clone()));
        m.status(module.into()).unwrap().setup_action
    }

    fn available(&self, module: &str) -> bool {
        let m = HostModules::new(None, None);
        m.set_facts(Some(self.facts.clone()));
        m.is_available(module.into())
    }
}

#[tokio::test]
async fn a_linux_box_installs_gh_connects_jira_and_starts_the_notifier() {
    let mut h = connect("setup#linux").await;
    assert_eq!(h.setup_action("work-github").as_deref(), Some("install-gh"));
    let plan = setup_plan("install-gh".into(), Some(h.facts.clone()));
    assert!(plan.needs_sudo && plan.steps[0].command.contains("sudo -n apt-get"));
    let (r, seen) = h.run("install-gh", &[]).await;
    assert!(r[0].ok, "{r:?}");
    let lines = seen.lines.lock().unwrap().clone();
    assert!(lines.iter().any(|l| l == "Setting up gh ..."), "{lines:?}");
    assert!(lines.iter().all(|l| !l.contains('\u{1b}')), "escapes stripped: {lines:?}");
    // gh is there now, signed out: the next thing to do is signing in.
    assert_eq!(h.facts.gh, Some(true));
    assert_eq!(h.setup_action("work-github").as_deref(), Some("gh-login"));

    let (r, seen) = h.run("twg-login", &[("site", "example"), ("email", "dev@example.com"), ("token", "ATATT3xFfGF0abc")]).await;
    assert!(r[0].ok, "the fake got site, email and token on stdin: {r:?}");
    assert!(seen.lines.lock().unwrap().iter().all(|l| !l.contains("ATATT3xFfGF0abc")), "the token never comes back as output");
    assert!(h.available("work-jira"), "Jira is ready after the login is written");

    let m = HostModules::new(None, None);
    m.set_facts(Some(h.facts.clone()));
    let names: Vec<String> = setup_suggestions(m.statuses(), Some(h.facts.clone())).into_iter().map(|s| s.action).collect();
    assert!(names.contains(&"start-notifier".to_string()), "{names:?}");
    let (r, seen) = h.run("start-notifier", &[("relay", "https://push.example.org")]).await;
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|r| r.ok));
    assert!(seen.lines.lock().unwrap().iter().any(|l| l.contains("donut-notifier is running")));
    assert_eq!(format!("{:?}", h.facts.notifier), "Some(Running)");
}

#[tokio::test]
async fn a_mac_signs_gh_in_with_a_device_code() {
    let mut h = connect("setup#mac").await;
    assert_eq!(h.setup_action("work-github").as_deref(), Some("gh-login"));
    let (r, seen) = h.run("gh-login", &[]).await;
    assert!(r[0].ok);
    assert_eq!(r[0].device_code.as_deref(), Some("4F2A-9C1B"));
    let codes = seen.codes.lock().unwrap().clone();
    assert_eq!(codes, [("4F2A-9C1B".to_string(), "https://github.com/login/device".to_string())], "once, and always github.com's page");
    assert!(h.available("work-github"));
    // No notifier: install it (build, config, launchd).
    let plan = setup_plan("install-notifier".into(), Some(h.facts.clone()));
    assert_eq!(plan.steps.len(), 3);
    assert!(plan.steps[2].command.contains("launchctl"));
    let (r, _) = h.run("install-notifier", &[("source", "https://git.example.org/donut.git"), ("relay", "https://push.example.org")]).await;
    assert!(r.iter().all(|r| r.ok) && r.len() == 3);
    assert_eq!(format!("{:?}", h.facts.notifier), "Some(Running)");
}

#[tokio::test]
async fn failures_are_reported_and_change_nothing() {
    let mut h = connect("setup#fail").await;
    let before = h.facts.clone();
    let (r, seen) = h.run("install-git", &[]).await;
    assert!(!r[0].ok && r[0].sudo_wants_password, "{r:?}");
    assert_eq!(r[0].exit_code, Some(1));
    assert!(seen.lines.lock().unwrap().iter().any(|l| l.contains("password is required")));

    let (r, seen) = h.run("gh-login", &[]).await;
    assert!(!r[0].ok);
    assert_eq!(r[0].device_code.as_deref(), Some("4F2A-9C1B"), "the code was shown before it expired");
    let lines = seen.lines.lock().unwrap().clone();
    let expired = lines.iter().find(|l| l.contains("expired")).expect("says it expired");
    assert!(!expired.chars().any(donut_modules::probe::is_hidden), "{expired:?}");

    let (r, _) = h.run("twg-login", &[("site", "example"), ("email", "dev@example.com"), ("token", "ATATT3xFfGF0abc")]).await;
    assert!(!r[0].ok);
    let (r, _) = h.run("start-notifier", &[("relay", "https://push.example.org")]).await;
    assert_eq!((r.len(), r[0].ok, r[1].ok, r[1].exit_code), (2, true, false, Some(127)));
    let mut after = h.facts.clone();
    after.probed_at_ms = before.probed_at_ms;
    assert_eq!(after, before, "nothing finished, so the host looks the same");
}

#[tokio::test]
async fn only_the_plans_own_steps_and_good_inputs_run() {
    let h = connect("setup#linux").await;
    let seen = Arc::new(Seen::default());
    let f = Some(h.facts.clone());
    let e = h.ssh.run_setup_step("install-gh".into(), f.clone(), 5, vec![], seen.clone()).await.unwrap_err();
    assert!(e.to_string().contains("isn't part"), "{e}");
    let bad = vec![
        SetupInputValue { key: "site".into(), value: "example".into() },
        SetupInputValue { key: "email".into(), value: "dev@example.com".into() },
        SetupInputValue { key: "token".into(), value: "x\"; rm -rf ~; \"".into() },
    ];
    let e = h.ssh.run_setup_step("twg-login".into(), f.clone(), 0, bad, seen.clone()).await.unwrap_err();
    assert!(e.to_string().starts_with("token:"), "{e}");
    let e = h.ssh.run_setup_step("install-hc".into(), f, 0, vec![], seen.clone()).await.unwrap_err();
    assert!(e.to_string().contains("isn't part"), "no plan, no steps");
    assert!(seen.lines.lock().unwrap().is_empty(), "nothing ran");
    // A host that never answered the probe (a gate key) gets no steps at all.
    assert!(setup_plan("install-gh".into(), None).steps.is_empty());
}

#[tokio::test]
async fn a_step_can_be_cancelled() {
    let h = connect("setup#mac").await;
    let seen = Arc::new(Seen::default());
    *seen.cancel.lock().unwrap() = true;
    let r = h.ssh.run_setup_step("gh-login".into(), Some(h.facts.clone()), 0, vec![], seen.clone()).await.unwrap();
    assert!(r.cancelled && !r.ok);
}

/// A locked keychain is explained, not run; and a host printing hostile output gets it capped,
/// cleaned, cut into short lines, and only GitHub's page with the first real code.
#[tokio::test]
async fn a_locked_keychain_is_explained_and_hostile_output_is_tamed() {
    let mut h = connect("setup#locked").await;
    assert_eq!(h.setup_action("work-github").as_deref(), Some("unlock-keychain"));
    let p = setup_plan("unlock-keychain".into(), Some(h.facts.clone()));
    assert!(p.steps.is_empty() && p.unsupported.as_deref().unwrap_or("").contains("keychain"), "{p:?}");
    let m = HostModules::new(None, None);
    m.set_facts(Some(h.facts.clone()));
    let names: Vec<String> = setup_suggestions(m.statuses(), Some(h.facts.clone())).into_iter().map(|s| s.action).collect();
    assert!(names.contains(&"unlock-keychain".to_string()) && !names.iter().any(|n| n.contains("notifier")), "{names:?}");

    let (r, seen) = h.run("gh-login", &[]).await;
    assert!(r[0].ok && r[0].truncated, "{:?}", r[0]);
    assert_eq!(r[0].device_code.as_deref(), Some("4F2A-9C1B"), "the first code on a line about a code, not the look-alikes");
    assert_eq!(*seen.codes.lock().unwrap(), [("4F2A-9C1B".to_string(), "https://github.com/login/device".to_string())]);
    let lines = seen.lines.lock().unwrap().clone();
    assert!(lines.iter().all(|l| l.chars().count() <= 1001), "lines are cut");
    assert!(lines.iter().all(|l| !l.chars().any(|c| c.is_control() || donut_modules::probe::is_hidden(c))), "{lines:?}");
    assert!(lines.iter().map(|l| l.len() + 1).sum::<usize>() <= 256 * 1024 + 100, "output is capped");
    assert!(lines.last().unwrap().contains("not shown"));
    assert!(lines.iter().any(|l| l == "progress 100%"), "carriage returns end lines");
}
