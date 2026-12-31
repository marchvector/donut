//! The Account module end to end (#74): the app's real `SshSession::claude_accounts` and
//! `switch_claude_account` over SSH to testsshd's fake cswap (fakes/cswap.rs) for the account
//! scenario's hosts, then `claude_account_card` as the apps call it.

mod common;

use std::sync::Arc;

use donut_ffi::{claude_account_card, DonutError, HostTarget, SshSession};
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
    let s = common::start(&scenario.replace('#', "-"), &["--scenario", scenario, "--no-mosh"]);
    let mut b = [5u8; 32];
    b[0] = 4;
    let t = HostTarget { host: s.ip.clone(), port: s.port, user: "tester".into(), host_key_pin: Some(s.pin.clone()) };
    let ssh = SshSession::connect(t, Arc::new(Signer(SigningKey::from_bytes(&b.into()).unwrap()))).await.expect("ssh connects");
    (s, ssh)
}

#[tokio::test]
async fn accounts_usage_sessions_and_a_switch() {
    let (_server, ssh) = connect("account#ready").await;
    let x = ssh.claude_accounts().await.unwrap();
    assert!(x.cswap && x.listed && x.complete);
    assert_eq!(x.active, Some(2));
    assert_eq!(x.accounts.iter().map(|a| a.number).collect::<Vec<_>>(), [1, 2, 3]);
    let main = &x.accounts[1];
    assert_eq!((main.label.as_str(), main.active, main.plan_label.as_deref()), ("main", true, Some("Max")));
    let seven = main.seven_day.as_ref().unwrap();
    assert_eq!((seven.pct, seven.level), (91, donut_ffi::UsageLevel::Critical));
    assert!(seven.pace_text.as_deref().unwrap().starts_with("runs out in"), "{seven:?}");
    let three = &x.accounts[2];
    assert!(!three.usage_ok && three.usage_is_last_good && three.disabled);
    assert_eq!(three.plan_problem.as_deref(), Some("past_due"));
    assert_eq!(x.accounts[0].sessions.iter().map(|s| s.address.as_str()).collect::<Vec<_>>(), ["t2"]);

    let card = claude_account_card(x.clone(), "session".into(), Some("t2".into()));
    assert_eq!((card.title.as_str(), card.account.as_ref().map(|a| a.number), card.pinned), ("This session", Some(1), true));
    assert_eq!(card.note.as_deref(), Some("pinned by cswap run · default is #2"));
    let card = claude_account_card(x, "local".into(), Some("t2".into()));
    assert_eq!(card.account.map(|a| a.number), Some(2));

    let e = ssh.switch_claude_account(7).await.unwrap_err();
    assert!(e.to_string().contains("no account 7"), "{e}");
    ssh.switch_claude_account(1).await.unwrap();
    let x = ssh.claude_accounts().await.unwrap();
    assert_eq!(x.active, Some(1));
    assert!(x.accounts[0].active && !x.accounts[1].active);
    let t1 = x.sessions.iter().find(|s| s.address == "t1").unwrap();
    assert_eq!((t1.account, t1.pinned), (Some(1), false), "a plain session follows the new default");
    ssh.disconnect().await;
}

#[tokio::test]
async fn a_failing_switch_says_why() {
    let (_server, ssh) = connect("account#switch-fails").await;
    let e = ssh.switch_claude_account(1).await.unwrap_err();
    assert_eq!(e.to_string(), "the keychain is locked");
    assert_eq!(ssh.claude_accounts().await.unwrap().active, Some(2), "nothing changed");
    ssh.disconnect().await;
}

#[tokio::test]
async fn no_cswap_and_hostile_output() {
    let (_server, ssh) = connect("account#none").await;
    let x = ssh.claude_accounts().await.unwrap();
    assert!(!x.cswap && x.accounts.is_empty());
    assert_eq!(claude_account_card(x, "session".into(), None).empty.as_deref(), Some("cswap isn't installed on this host."));
    ssh.disconnect().await;

    // cswap is there but its list is an error, not JSON (a locked keychain); no hc.
    let (_server, ssh) = connect("account#broken").await;
    let x = ssh.claude_accounts().await.unwrap();
    assert!(x.cswap && !x.listed && x.complete && x.accounts.is_empty() && x.sessions.is_empty(), "{x:?}");
    assert_eq!(claude_account_card(x, "session".into(), None).empty.as_deref(), Some("cswap didn't list any accounts."));
    ssh.disconnect().await;

    let (_server, ssh) = connect("account#hostile").await;
    let x = ssh.claude_accounts().await.unwrap();
    assert_eq!(x.accounts.iter().map(|a| a.number).collect::<Vec<_>>(), [4], "the first list, valid numbers once");
    let a = &x.accounts[0];
    let shown = format!("{} {:?} {:?} {:?}", a.label, a.email, a.plan_label, x.sessions);
    assert!(!shown.chars().any(donut_modules::probe::is_hidden), "{shown:?}");
    assert_eq!(a.email.as_deref(), Some("evil@example.com"));
    assert_eq!((a.five_hour.as_ref().unwrap().pct, a.seven_day.as_ref().unwrap().pct), (100, 0));
    assert_eq!(a.seven_day.as_ref().unwrap().resets_at_ms, None);
    assert_eq!(x.sessions.iter().map(|s| (s.address.as_str(), s.account)).collect::<Vec<_>>(), [("t1", Some(4))]);
    assert_eq!(x.sessions[0].name, "click");
    ssh.disconnect().await;
}
