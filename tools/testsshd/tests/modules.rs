//! The capability probe end to end (#71): the app's real `SshSession::probe_host` over SSH to
//! testsshd's fake probe (fakes/probe.rs) for the modules scenario's hosts, then `HostModules`
//! over the facts, as the apps do it.

mod common;

use std::sync::Arc;

use donut_ffi::{DonutError, HostModules, HostTarget, ModuleState, SshSession};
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

async fn probe(scenario: &str) -> (donut_ffi::HostFacts, Arc<HostModules>) {
    let s = common::start(&scenario.replace('#', "-"), &["--scenario", scenario, "--no-mosh"]);
    let mut b = [5u8; 32];
    b[0] = 3;
    let t = HostTarget { host: s.ip.clone(), port: s.port, user: "tester".into(), host_key_pin: Some(s.pin.clone()) };
    let ssh = SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects");
    let facts = ssh.probe_host().await.unwrap_or_else(|e| panic!("{scenario}: {e}"));
    ssh.disconnect().await;
    let m = HostModules::new(None, None);
    m.set_facts(Some(facts.clone()));
    (facts, m)
}

fn state(m: &HostModules, id: &str) -> ModuleState {
    m.status(id.into()).unwrap().state
}

#[tokio::test]
async fn a_full_host_has_every_module() {
    let (f, m) = probe("modules#full").await;
    assert!(f.complete);
    assert_eq!(f.os.as_deref(), Some("Darwin"));
    assert_eq!(f.hc_version.as_deref(), Some("hc 0.1.23"));
    assert!(m.statuses().iter().all(|s| s.available), "{:#?}", m.statuses());
    assert!(!m.probe_due(f.probed_at_ms + 1000));
}

#[tokio::test]
async fn a_locked_keychain_and_a_logged_out_twg() {
    let (f, m) = probe("modules#locked").await;
    assert_eq!((f.gh_auth, f.keychain_locked), (Some(donut_ffi::AuthState::KeychainLocked), Some(true)));
    let gh = m.status("work-github".into()).unwrap();
    assert_eq!((gh.state, gh.setup_action.as_deref()), (ModuleState::Unavailable, Some("unlock-keychain")));
    assert!(gh.hint.unwrap().contains("keychain"));
    assert_eq!(m.status("work-jira".into()).unwrap().setup_action.as_deref(), Some("twg-login"));
    assert_eq!(state(&m, "spaces"), ModuleState::Unavailable, "no herdr-app doc yet");
    assert_eq!(state(&m, "agents"), ModuleState::Ready);
}

#[tokio::test]
async fn a_bare_box_and_a_probe_cut_short() {
    let (f, m) = probe("modules#bare").await;
    assert_eq!((f.hc, f.git), (Some(false), Some(false)));
    assert_eq!(m.status("agents".into()).unwrap().setup_action.as_deref(), Some("install-hc"));
    assert!(m.is_available("files".into()));
    let (f, m) = probe("modules#partial").await;
    assert!(!f.complete);
    assert_eq!(state(&m, "work-github"), ModuleState::Checking, "cut off before gh: not known, not missing");
    assert!(m.probe_due(f.probed_at_ms), "an incomplete probe is due again");
}

#[tokio::test]
async fn hostile_probe_output_is_cleaned() {
    let (f, m) = probe("modules#hostile").await;
    assert_eq!(f.os.as_deref(), Some("Linux"), "the first value, its bidi override and NUL stripped");
    assert_eq!(f.hc_version.as_deref(), Some("hc 9.9"));
    assert_eq!(f.hc_methods.as_deref(), Some(&["terminal.run".to_string()][..]));
    assert_eq!(f.package_manager, None);
    let all: String = m.statuses().iter().filter_map(|s| s.hint.clone()).collect();
    assert!(!all.chars().any(donut_modules::probe::is_hidden), "{all:?}");
    assert_eq!(state(&m, "work-jira"), ModuleState::Checking, "twg=perhaps is not known");
}

#[tokio::test]
async fn a_scenario_without_capabilities_follows_its_hc() {
    let (f, m) = probe("default").await;
    assert_eq!((f.hc, f.git, f.gh), (Some(true), Some(true), Some(false)));
    assert_eq!(state(&m, "agents"), ModuleState::Ready);
    assert_eq!(state(&m, "work-github"), ModuleState::Unavailable);
}
