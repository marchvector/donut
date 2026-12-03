//! Shared by the testsshd integration tests: a test device key and a testsshd we start and kill
//! by PID.
#![allow(dead_code)]

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use donut_ssh::{DeviceSigner, Session, SshError, Target};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use russh::keys::ssh_key::public::{EcdsaPublicKey, KeyData};
use russh::keys::PublicKey;

pub struct Signer(SigningKey);

impl Signer {
    pub fn new() -> Signer {
        let mut b = [7u8; 32];
        b[0] = 1;
        Signer(SigningKey::from_bytes(&b.into()).unwrap())
    }
}

impl DeviceSigner for Signer {
    fn public_key_openssh(&self) -> String {
        let point = self.0.verifying_key().to_encoded_point(false);
        PublicKey::new(KeyData::Ecdsa(EcdsaPublicKey::from_sec1_bytes(point.as_bytes()).unwrap()), "test").to_openssh().unwrap()
    }
    fn sign_der(&self, data: Vec<u8>) -> Result<Vec<u8>, String> {
        let sig: Signature = self.0.sign(&data);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}

/// A running testsshd we started (killed by PID on drop).
pub struct Server {
    child: Child,
    /// The address it listens on, as printed (`127.0.0.1`, or `::1` with `--bind ::1`).
    pub ip: String,
    pub port: u16,
    pub pin: String,
    pub sandbox: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.sandbox);
    }
}

pub fn tmp(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    std::env::temp_dir().join(format!("donut-testsshd-it-{}-{tag}-{n}", std::process::id()))
}

pub fn start(tag: &str, args: &[&str]) -> Server {
    let sandbox = tmp(tag);
    let mut child = Command::new(env!("CARGO_BIN_EXE_donut-testsshd"))
        .args(["--port", "0", "--sandbox", sandbox.to_str().unwrap()])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut ip, mut port, mut pin) = (String::new(), 0, String::new());
    for l in lines.by_ref() {
        let l = l.unwrap();
        if let Some(addr) = l.strip_prefix("listening ") {
            let a: std::net::SocketAddr = addr.parse().unwrap();
            (ip, port) = (a.ip().to_string(), a.port());
        }
        if let Some(p) = l.strip_prefix("pin ") {
            pin = p.to_owned();
            break;
        }
    }
    assert!(port != 0 && !pin.is_empty(), "testsshd {args:?} did not start");
    // Keep draining stdout so the server never blocks on a full pipe.
    std::thread::spawn(move || for _ in lines {});
    Server { child, ip, port, pin, sandbox }
}

impl Server {
    pub fn target(&self, pin: &str) -> Target {
        self.target_at(&self.ip, pin)
    }
    /// The same server, named another way (`localhost`, `::1`).
    pub fn target_at(&self, host: &str, pin: &str) -> Target {
        Target { host: host.into(), port: self.port, user: "tester".into(), host_key_pin: Some(pin.to_owned()) }
    }
    pub async fn connect(&self) -> Result<Session, SshError> {
        Session::connect(&self.target(&self.pin), &Signer::new()).await
    }
}
