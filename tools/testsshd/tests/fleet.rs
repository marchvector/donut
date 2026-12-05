//! tools/testsshd/fleet.sh (#18): the manifest the Android and iOS --fleet runs read. A pin-of
//! entry publishes the other server's key as its pin (what the app pinned) while presenting its
//! own, a closed entry is a port nothing listens on, and stopping fleet.sh stops its servers.

mod common;

use std::io::BufRead;
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::Signer;
use donut_ssh::{Session, SshError, Target};
use serde_json::Value;

/// fleet.sh, stopped with SIGTERM (its own cleanup) if the test ends early.
struct Fleet(std::process::Child);

impl Drop for Fleet {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
            let _ = self.0.wait();
        }
    }
}

fn listening(port: u16) -> bool {
    TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_millis(500)).is_ok()
}

#[tokio::test]
async fn fleet_manifest_pins_closed_ports_and_cleanup() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let manifest = common::tmp("fleet").with_extension("json");
    // Its stderr goes to a file, never to the harness: a server it failed to stop would hold
    // an inherited pipe open and hang `cargo test`.
    let err = manifest.with_extension("err");
    let mut fleet = Fleet(
        Command::new("bash")
            .current_dir(root)
            .args(["tools/testsshd/fleet.sh", "--manifest", manifest.to_str().unwrap(), "a", "b:--host-key=generate,pin-of=a", "c:closed"])
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&err).unwrap())
            .spawn()
            .unwrap(),
    );
    let pid = fleet.0.id() as i32;
    // fleet.sh prints the manifest once every server is up.
    let mut out = std::io::BufReader::new(fleet.0.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let printed: Value = serde_json::from_str(&line)
        .unwrap_or_else(|e| panic!("fleet.sh printed {line:?}: {e}; stderr: {}", std::fs::read_to_string(&err).unwrap_or_default()));
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
    assert_eq!(printed, written, "the manifest file holds what was printed");
    let by = |n: &str| printed.as_array().unwrap().iter().find(|e| e["name"] == n).unwrap_or_else(|| panic!("no {n}: {printed}")).clone();
    let (a, b, c) = (by("a"), by("b"), by("c"));
    let s = |v: &Value| v.as_str().unwrap_or_else(|| panic!("not a string: {v}")).to_owned();

    assert_eq!(a["pin"], a["presented"], "a plain entry pins what it presents");
    assert_eq!(s(&b["pin"]), s(&a["presented"]), "pin-of=a publishes a's key as b's pin");
    assert_ne!(s(&b["presented"]), s(&a["presented"]), "b presents a key of its own");
    assert_eq!(b["flags"], serde_json::json!(["--host-key=generate", "pin-of=a"]));
    assert!(c["pin"].is_null() && c["presented"].is_null(), "a closed entry has no key: {c}");
    let port = |v: &Value| v["port"].as_u64().unwrap() as u16;
    assert!(!listening(port(&c)), "something listens on the closed port {}", port(&c));

    // The keys are the servers' real ones: b connects with what it presents, and the pin the
    // manifest gives it (a's) fails closed as a key change.
    let target = |p: u16, pin: String| Target { host: "127.0.0.1".into(), port: p, user: "tester".into(), host_key_pin: Some(pin) };
    Session::connect(&target(port(&a), s(&a["pin"])), &Signer::new()).await.expect("a connects with its pin");
    Session::connect(&target(port(&b), s(&b["presented"])), &Signer::new()).await.expect("b connects with the key it presents");
    match Session::connect(&target(port(&b), s(&b["pin"])), &Signer::new()).await {
        Err(SshError::HostKeyMismatch { .. }) => {}
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("b accepted a's pin"),
    }

    // Stopping fleet.sh (as a run does, with SIGTERM) stops every server it started.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let end = Instant::now() + Duration::from_secs(10);
    while fleet.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "fleet.sh outlived SIGTERM");
        std::thread::sleep(Duration::from_millis(50));
    }
    let end = Instant::now() + Duration::from_secs(5);
    while listening(port(&a)) || listening(port(&b)) {
        assert!(Instant::now() < end, "a server outlived fleet.sh");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(manifest);
    let _ = std::fs::remove_file(err);
}
