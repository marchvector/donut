//! Network conditions that need no SSH server (#24): a name that doesn't resolve, an address
//! nothing answers (Tailscale down), a refused port, and a host that accepts TCP but never
//! speaks. Each must fail with a clear error within its timeout. The testsshd-backed cases
//! (IPv6-only, captive portal, 30 s handshake) are in tools/testsshd/tests/network.rs.

use std::time::{Duration, Instant};

use donut_ssh::{DeviceSigner, Session, SshError, Target, Timeouts};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;

struct Signer(SigningKey);

impl DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "t").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

fn signer() -> Signer {
    let mut b = [9u8; 32];
    b[0] = 1;
    Signer(SigningKey::from_bytes(&b.into()).unwrap())
}

fn target(host: &str, port: u16) -> Target {
    Target { host: host.into(), port, user: "tyler".into(), host_key_pin: Some("SHA256:x".into()) }
}

/// Connect with `t`, failing the test (not stalling it) past `cap`.
async fn attempt(host: &str, port: u16, t: Timeouts, cap: Duration) -> (SshError, Duration) {
    let t0 = Instant::now();
    let r = tokio::time::timeout(cap, Session::connect_with(&target(host, port), &signer(), t))
        .await
        .unwrap_or_else(|_| panic!("connect to {host}:{port} hung past {cap:?}"));
    match r {
        Err(e) => (e, t0.elapsed()),
        Ok(_) => panic!("connected to {host}:{port}"),
    }
}

fn quick() -> Timeouts {
    Timeouts { resolve: Duration::from_secs(5), connect: Duration::from_secs(2), handshake: Duration::from_secs(2) }
}

#[tokio::test]
async fn dns_failure_names_the_host_and_says_it_does_not_resolve() {
    // .invalid never resolves (RFC 6761).
    let (e, took) = attempt("donut-test.invalid", 22, quick(), Duration::from_secs(10)).await;
    assert!(matches!(&e, SshError::Unresolvable { host } if host == "donut-test.invalid"), "{e:?}");
    assert_eq!(e.to_string(), "can't find donut-test.invalid: the name doesn't resolve. Check the spelling, or this network's DNS");
    assert!(took < Duration::from_secs(6), "bounded by the resolve timeout, took {took:?}");
}

#[tokio::test]
async fn unreachable_address_like_tailscale_down_fails_within_the_connect_timeout() {
    // TEST-NET-1 (RFC 5737) is never routed: a SYN to it goes nowhere, like a 100.x Tailscale
    // address with the VPN off. Depending on the machine's routes that is a silent drop (the
    // timeout) or an immediate "no route"; both are clean.
    let (e, took) = attempt("192.0.2.1", 22, quick(), Duration::from_secs(10)).await;
    match &e {
        SshError::ConnectTimeout { secs: 2, .. } => {
            assert!(e.to_string().starts_with("no answer from 192.0.2.1 port 22 after 2 s"), "{e}");
            assert!(e.to_string().contains("Tailscale"), "{e}");
            assert!(took >= Duration::from_secs(2), "{took:?}");
        }
        SshError::Unreachable { reason, .. } => assert!(reason.contains("route") || reason.contains("unreachable"), "{e}"),
        other => panic!("wrong error: {other}"),
    }
    assert!(took < Duration::from_millis(2500), "bounded by the connect timeout, took {took:?}");
}

#[tokio::test]
async fn refused_port_is_immediate_and_says_so() {
    // A port we bound and closed again: nothing listens there, unless a test running in parallel
    // took it in the gap (then the attempt reaches that listener instead). Retry with a fresh
    // port in that case only; a refusal the app fails to report still fails every try.
    let mut tries = Vec::new();
    let (e, took) = loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let (e, took) = attempt("127.0.0.1", port, quick(), Duration::from_secs(10)).await;
        if matches!(e, SshError::Unreachable { .. }) || tries.len() == 4 {
            break (e, took);
        }
        tries.push(format!("{port}: {e}"));
    };
    assert!(matches!(e, SshError::Unreachable { .. }), "{e:?} (earlier tries: {tries:?})");
    assert!(e.to_string().contains("connection refused"), "{e}");
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[tokio::test]
async fn silent_host_that_accepts_tcp_times_out_in_the_handshake() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    // Accept and hold every connection, never saying a word.
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let (e, took) = attempt("127.0.0.1", port, quick(), Duration::from_secs(10)).await;
    assert!(matches!(e, SshError::HandshakeTimeout { secs: 2, .. }), "{e:?}");
    assert!(e.to_string().contains("accepted the connection, but SSH didn't finish within 2 s"), "{e}");
    assert!(took >= Duration::from_secs(2) && took < Duration::from_secs(3), "{took:?}");
}

#[test]
fn default_timeouts_are_bounded() {
    let t = Timeouts::default();
    // Worst case before the UI hears back: resolve + connect + handshake.
    assert!(t.resolve + t.connect + t.handshake <= Duration::from_secs(45), "{t:?}");
    assert!(t.handshake < Duration::from_secs(30), "a 30 s handshake must fail, not hang: {t:?}");
}
