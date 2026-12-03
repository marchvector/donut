//! Network conditions (#24) against the real testsshd binary: an IPv6-only host, a captive
//! portal, and a slow SSH handshake. Every failure must be a clear error, and every connect must
//! end within a bound (no hangs). DNS failure and an unreachable address are in
//! core/donut-ssh/tests/network.rs, since they need no server.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{start, Signer};
use donut_ssh::{Session, SshError, Timeouts};

fn short(handshake_secs: u64) -> Timeouts {
    Timeouts { handshake: Duration::from_secs(handshake_secs), ..Timeouts::default() }
}

/// Connect, returning the result and how long it took; never more than `cap`, so a hang fails
/// the test instead of stalling it.
async fn timed(f: impl std::future::Future<Output = Result<Session, SshError>>, cap: Duration) -> (Result<Session, SshError>, Duration) {
    let t0 = Instant::now();
    let r = tokio::time::timeout(cap, f).await.unwrap_or_else(|_| panic!("connect hung past {cap:?}"));
    (r, t0.elapsed())
}

// ------------------------------------------------------------------ IPv6-only host

/// What the app's FFI layer sees: SshSession::connect then open_mosh, the exact path the iOS
/// TerminalController takes.
struct NoopObserver;
impl donut_ffi::TerminalObserver for NoopObserver {
    fn on_update(&self) {}
    fn on_title(&self, _: String) {}
    fn on_bell(&self) {}
    fn on_exit(&self, _: Option<u32>) {}
    fn on_connection(&self, _: Option<u32>) {}
}

struct FfiSigner(Signer);
impl donut_ffi::DeviceSigner for FfiSigner {
    fn public_key_openssh(&self) -> String {
        donut_ssh::DeviceSigner::public_key_openssh(&self.0)
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, donut_ffi::DonutError> {
        donut_ssh::DeviceSigner::sign_der(&self.0, data).map_err(|m| donut_ffi::DonutError::Key { message: m })
    }
}

async fn mosh_banner_via_ffi(host: &str, port: u16, pin: &str) -> Result<String, String> {
    let target = donut_ffi::HostTarget { host: host.into(), port, user: "tester".into(), host_key_pin: Some(pin.into()) };
    let ssh = donut_ffi::SshSession::connect(target, Arc::new(FfiSigner(Signer::new()))).await.map_err(|e| e.to_string())?;
    let term = ssh.open_mosh(60, 12, None, Arc::new(NoopObserver)).await.map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let text = term.text().join("\n");
        if text.contains("donut mosh ok") {
            term.close();
            return Ok(text);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    term.close();
    Err(format!("no mosh banner from {host}; screen: {:?}", term.text().join("\n")))
}

#[tokio::test]
async fn ipv6_only_host_connects_by_address_and_by_name_and_mosh_follows_it() {
    let s = start("ipv6", &["--bind", "::1"]);
    assert_eq!(s.ip, "::1", "--bind ::1 listens on ::1 only");

    // By literal address.
    let (r, _) = timed(Session::connect(&s.target_at("::1", &s.pin), &Signer::new()), Duration::from_secs(15)).await;
    let ssh = r.expect("connects to [::1]");
    assert_eq!(ssh.exec("uname").await.unwrap().exit_status, Some(0));
    assert!(ssh.peer_addr().is_ipv6());

    // By a name with both an A and an AAAA record: the IPv4 address is refused, the IPv6 one works.
    let (r, _) = timed(Session::connect(&s.target_at("localhost", &s.pin), &Signer::new()), Duration::from_secs(15)).await;
    let ssh = r.expect("connects to localhost, which has ::1");
    assert_eq!(ssh.peer_addr().ip(), "::1".parse::<std::net::IpAddr>().unwrap(), "reached the host over IPv6");

    // The IPv4 address has nothing listening: a clear refusal, not a hang.
    let (r, took) = timed(Session::connect(&s.target_at("127.0.0.1", &s.pin), &Signer::new()), Duration::from_secs(15)).await;
    match r {
        Err(e @ SshError::Unreachable { .. }) => assert!(e.to_string().contains("connection refused"), "{e}"),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("connected over IPv4 to an IPv6-only host"),
    }
    assert!(took < Duration::from_secs(2), "a refusal is immediate, took {took:?}");

    // mosh's UDP goes to the address SSH reached, so it works by literal and by name.
    let text = mosh_banner_via_ffi("::1", s.port, &s.pin).await.unwrap();
    assert!(text.contains("donut mosh ok"));
    mosh_banner_via_ffi("localhost", s.port, &s.pin).await.unwrap();
}

/// The other half of a dual-stack name: an IPv4-only host named `localhost` (whose first address
/// is usually ::1). SSH falls through to 127.0.0.1, and mosh must follow it there rather than
/// resolving the name again and sending UDP to ::1, where nothing listens.
#[tokio::test]
async fn ipv4_only_host_by_a_dual_stack_name_gets_mosh_on_the_address_ssh_reached() {
    let s = start("ipv4-by-name", &[]);
    let (r, _) = timed(Session::connect(&s.target_at("localhost", &s.pin), &Signer::new()), Duration::from_secs(15)).await;
    assert_eq!(r.expect("connects to localhost").peer_addr().ip(), "127.0.0.1".parse::<std::net::IpAddr>().unwrap());
    mosh_banner_via_ffi("localhost", s.port, &s.pin).await.unwrap();
}

// ------------------------------------------------------------------ captive portal

#[tokio::test]
async fn captive_portal_answering_http_is_reported_as_a_sign_in_page() {
    for how in ["http", "http-close"] {
        let s = start(&format!("captive-{how}"), &["--captive", how]);
        let (r, took) = timed(Session::connect_with(&s.target(&s.pin), &Signer::new(), short(3)), Duration::from_secs(10)).await;
        match r {
            Err(e @ SshError::NotSsh { .. }) => {
                let m = e.to_string();
                assert!(m.contains("answered, but not with SSH") && m.contains("sign in"), "{how}: {m}");
                // Nothing the portal sent reaches the message.
                assert!(!m.contains("Guest Wi-Fi") && !m.contains("portal.invalid") && !m.contains("302"), "{how}: {m}");
            }
            Err(e) => panic!("{how}: wrong error: {e}"),
            Ok(_) => panic!("{how}: connected to a captive portal"),
        }
        // A portal that keeps the connection open is bounded by the handshake timeout; one that
        // closes fails at once.
        let cap = if how == "http-close" { 2 } else { 4 };
        assert!(took < Duration::from_secs(cap), "{how}: took {took:?}");
    }
}

#[tokio::test]
async fn captive_portal_answering_binary_noise_is_not_ssh_and_does_not_hang() {
    let s = start("captive-garbage", &["--captive", "garbage"]);
    let (r, took) = timed(Session::connect_with(&s.target(&s.pin), &Signer::new(), short(3)), Duration::from_secs(10)).await;
    match r {
        Err(e @ SshError::NotSsh { .. }) => assert!(e.to_string().contains("something else"), "{e}"),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("connected to noise"),
    }
    assert!(took < Duration::from_secs(4), "took {took:?}");
}

// ------------------------------------------------------------------ slow handshake

#[tokio::test]
async fn thirty_second_handshake_times_out_with_a_clear_message() {
    let s = start("slow30", &["--handshake-delay", "30"]);
    // A short budget, to keep the test quick...
    let (r, took) = timed(Session::connect_with(&s.target(&s.pin), &Signer::new(), short(2)), Duration::from_secs(10)).await;
    match r {
        Err(e @ SshError::HandshakeTimeout { secs: 2, .. }) => {
            assert!(e.to_string().contains("accepted the connection, but SSH didn't finish within 2 s"), "{e}")
        }
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("connected before the server spoke"),
    }
    assert!(took >= Duration::from_secs(2) && took < Duration::from_secs(3), "took {took:?}");
    // ...and the app's own defaults: the 30 s handshake ends before it would have finished.
    let budget = Timeouts::default().handshake;
    assert!(budget < Duration::from_secs(30), "the default handshake budget must be under 30 s");
    let (r, took) = timed(s.connect(), Duration::from_secs(40)).await;
    assert!(matches!(r, Err(SshError::HandshakeTimeout { .. })), "{:?}", r.err());
    assert!(took >= budget && took < budget + Duration::from_secs(2), "took {took:?}");
}

#[tokio::test]
async fn slow_but_finishing_handshake_still_connects() {
    let s = start("slow2", &["--handshake-delay", "2"]);
    let (r, took) = timed(s.connect(), Duration::from_secs(15)).await;
    let ssh = r.expect("a 2 s handshake is within the default budget");
    assert!(took >= Duration::from_secs(2), "the delay was applied ({took:?})");
    assert_eq!(ssh.exec("uname").await.unwrap().exit_status, Some(0));
}
