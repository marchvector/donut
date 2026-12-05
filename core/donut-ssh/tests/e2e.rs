//! donut-ssh against an in-process russh server: pin checks, native-signer auth, PTY, exec.

use std::sync::Arc;
use std::time::Duration;

use donut_ssh::{fingerprint, DeviceSigner, PtyEvent, Session, SshError, Target};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::{PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Server as _, Session as SrvSession, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use tokio::net::TcpListener;

const HOST_KEY: &str = include_str!("fixtures/host_ed25519");

struct TestSigner {
    key: SigningKey,
}

impl TestSigner {
    fn new(seed: u8) -> Self {
        let mut bytes = [seed; 32];
        bytes[0] = 1;
        TestSigner { key: SigningKey::from_bytes(&bytes.into()).unwrap() }
    }
    fn public(&self) -> PublicKey {
        let point = self.key.verifying_key().to_encoded_point(false);
        let ecdsa = EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap();
        PublicKey::new(KeyData::Ecdsa(ecdsa), "donut-test")
    }
}

impl DeviceSigner for TestSigner {
    fn public_key_openssh(&self) -> String {
        self.public().to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        let sig: Signature = self.key.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

#[derive(Clone)]
struct Srv {
    allowed: PublicKey,
    tunnels: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<ChannelId>>>,
}

impl server::Server for Srv {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, _: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        Ok(if key.public_key.key_data() == self.allowed.key_data() { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut SrvSession,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        ch: ChannelId,
        term: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut SrvSession,
    ) -> Result<(), Self::Error> {
        s.data(ch, format!("pty {term} {cols}x{rows}\r\n").into_bytes())?;
        s.channel_success(ch)?;
        Ok(())
    }

    async fn shell_request(&mut self, ch: ChannelId, s: &mut SrvSession) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        Ok(())
    }

    async fn exec_request(&mut self, ch: ChannelId, data: &[u8], s: &mut SrvSession) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        let cmd = String::from_utf8_lossy(data).to_string();
        if let Some(rest) = cmd.strip_prefix("echo ") {
            s.data(ch, format!("{rest}\n").into_bytes())?;
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
        }
        Ok(())
    }

    async fn data(&mut self, ch: ChannelId, data: &[u8], s: &mut SrvSession) -> Result<(), Self::Error> {
        if self.tunnels.lock().unwrap().contains(&ch) {
            return Ok(()); // the Channel stream carries tunnel bytes
        }
        if data == b"exit\r" {
            s.exit_status_request(ch, 7)?;
            s.close(ch)?;
        } else {
            s.data(ch, data.to_ascii_uppercase())?;
        }
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut SrvSession,
    ) -> Result<(), Self::Error> {
        if host != "127.0.0.1" {
            return Ok(());
        }
        self.tunnels.lock().unwrap().insert(channel.id());
        reply.accept().await;
        tokio::spawn(async move {
            let Ok(mut tcp) = tokio::net::TcpStream::connect(("127.0.0.1", port as u16)).await else { return };
            let mut stream = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
        });
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        ch: ChannelId,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        s: &mut SrvSession,
    ) -> Result<(), Self::Error> {
        s.data(ch, format!("resize {cols}x{rows}\r\n").into_bytes())?;
        Ok(())
    }
}

async fn start(allowed: PublicKey) -> (u16, String) {
    let host = PrivateKey::from_openssh(HOST_KEY).unwrap();
    let fp = fingerprint(host.public_key());
    let config = Arc::new(server::Config {
        keys: vec![host],
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        ..Default::default()
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut srv = Srv { allowed, tunnels: Default::default() };
        let _ = srv.run_on_socket(config, &listener).await;
    });
    (port, fp)
}

fn target(port: u16, pin: Option<String>) -> Target {
    Target { host: "127.0.0.1".into(), port, user: "tyler".into(), host_key_pin: pin }
}

async fn recv_text(pty: &donut_ssh::Pty, want: &str) -> String {
    let mut acc = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !acc.contains(want) {
        match tokio::time::timeout_at(deadline, pty.recv()).await.expect("timed out") {
            PtyEvent::Data(d) => acc.push_str(&String::from_utf8_lossy(&d)),
            other => panic!("unexpected {other:?} with {acc:?}"),
        }
    }
    acc
}

#[tokio::test]
async fn unpinned_host_reports_fingerprint() {
    let signer = TestSigner::new(3);
    let (port, fp) = start(signer.public()).await;
    match Session::connect(&target(port, None), &signer).await {
        Err(SshError::HostKeyUnpinned { fingerprint }) => assert_eq!(fingerprint, fp),
        other => panic!("{:?}", other.err()),
    }
    match Session::connect(&target(port, Some("SHA256:nope".into())), &signer).await {
        Err(SshError::HostKeyMismatch { got, .. }) => assert_eq!(got, fp),
        other => panic!("{:?}", other.err()),
    }
}

#[tokio::test]
async fn wrong_device_key_is_rejected() {
    let (port, fp) = start(TestSigner::new(3).public()).await;
    let err = Session::connect(&target(port, Some(fp)), &TestSigner::new(9)).await.err().unwrap();
    assert!(matches!(err, SshError::AuthRejected { .. }), "{err:?}");
}

#[tokio::test]
async fn exec_and_pty_round_trip() {
    let signer = TestSigner::new(3);
    let (port, fp) = start(signer.public()).await;
    let session = Session::connect(&target(port, Some(fp)), &signer).await.unwrap();

    let out = session.exec("echo hello").await.unwrap();
    assert_eq!(out.stdout, b"hello\n");
    assert_eq!(out.exit_status, Some(0));

    let pty = session.open_pty(100, 30, None).await.unwrap();
    recv_text(&pty, "pty xterm-256color 100x30").await;
    pty.write(b"ls".to_vec()).unwrap();
    recv_text(&pty, "LS").await;
    pty.resize(80, 24).unwrap();
    recv_text(&pty, "resize 80x24").await;
    pty.write(b"exit\r".to_vec()).unwrap();
    assert_eq!(pty.recv().await, PtyEvent::Exit(7));
    session.close().await;
}

#[tokio::test]
async fn local_port_forward_carries_tcp() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // The "dev server" on the host side: reverses what it gets (the fake shell uppercases, so a
    // mixed-up path can't pass by accident).
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_port = upstream.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = upstream.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                let n = s.read(&mut buf).await.unwrap();
                let mut r = buf[..n].to_vec();
                r.reverse();
                s.write_all(&r).await.unwrap();
            });
        }
    });
    let signer = TestSigner::new(3);
    let (port, fp) = start(signer.public()).await;
    let session = Arc::new(Session::connect(&target(port, Some(fp)), &signer).await.unwrap());
    let fwd = session.forward_local(0, "127.0.0.1".into(), target_port).await.unwrap();
    assert_ne!(fwd.port, 0);
    for word in ["hello", "again"] {
        let mut c = tokio::net::TcpStream::connect(("127.0.0.1", fwd.port)).await.unwrap();
        c.write_all(word.as_bytes()).await.unwrap();
        let mut buf = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf)).await.unwrap().unwrap();
        let want: String = word.chars().rev().collect();
        assert_eq!(&buf[..n], want.as_bytes());
    }
    fwd.stop();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", fwd.port)).await.is_err(), "listener closed after stop");
}
