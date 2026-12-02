//! Dev-only SSH server for exercising the app shells and bindings without touching a real
//! sshd: accepts ANY public key, echoes a fake shell. Never ship or expose it.
//! Usage: cargo run -p donut-testsshd [port]   (binds 127.0.0.1 only; prints the host pin)

use std::sync::Arc;

use russh::keys::PrivateKey;
use russh::server::{self, Auth, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};

const HOST_KEY: &str = include_str!("../../../core/donut-ssh/tests/fixtures/host_ed25519");

#[derive(Clone)]
struct Srv;

impl server::Server for Srv {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Srv
    }
}

impl server::Handler for Srv {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        eprintln!("auth {user} {}", donut_ssh::fingerprint(key.public_key));
        Ok(Auth::Accept)
    }

    async fn channel_open_session(&mut self, _: Channel<Msg>, reply: server::ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(&mut self, ch: ChannelId, term: &str, c: u32, r: u32, _: u32, _: u32, _: &[(russh::Pty, u32)], s: &mut Session) -> Result<(), Self::Error> {
        s.data(ch, format!("\x1b[1;32mdonut testsshd\x1b[0m {term} {c}x{r}\r\n$ ").into_bytes())?;
        s.channel_success(ch)?;
        Ok(())
    }

    async fn shell_request(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        Ok(())
    }

    async fn exec_request(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
        s.channel_success(ch)?;
        let cmd = String::from_utf8_lossy(data).to_string();
        if cmd.starts_with("mosh-server new") {
            // Fixed command on loopback: the client's requested command is deliberately ignored.
            let out = std::process::Command::new("mosh-server")
                .args(["new", "-i", "127.0.0.1", "-l", "LANG=en_US.UTF-8", "--", "/bin/sh", "-c",
                       "printf 'donut mosh ok\\n'; stty -echo; cat"])
                .env("LANG", "en_US.UTF-8")
                .output();
            let text = match out {
                Ok(o) => [o.stdout, o.stderr].concat(),
                Err(e) => format!("mosh-server: not found ({e})\n").into_bytes(),
            };
            s.data(ch, text)?;
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
            return Ok(());
        }
        s.data(ch, format!("exec: {cmd}\n").into_bytes())?;
        s.exit_status_request(ch, 0)?;
        s.eof(ch)?;
        s.close(ch)?;
        Ok(())
    }

    async fn data(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
        let echo: Vec<u8> = data.iter().flat_map(|&b| if b == b'\r' { b"\r\n$ ".to_vec() } else { vec![b] }).collect();
        s.data(ch, echo)?;
        Ok(())
    }

    async fn window_change_request(&mut self, ch: ChannelId, c: u32, r: u32, _: u32, _: u32, s: &mut Session) -> Result<(), Self::Error> {
        s.data(ch, format!("\r\n[resize {c}x{r}]\r\n$ ").into_bytes())?;
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or(2222);
    let key = PrivateKey::from_openssh(HOST_KEY).unwrap();
    println!("pin {}", donut_ssh::fingerprint(key.public_key()));
    let config = Arc::new(server::Config { keys: vec![key], ..Default::default() });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("listening 127.0.0.1:{port}");
    Srv.run_on_socket(config, &listener).await.unwrap();
}
