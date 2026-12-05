//! The TCP side of a connect: a bounded name lookup, a bounded connect over every address the
//! name has, and a recorder of the first bytes the server sends, so a host that answers with
//! something other than SSH (a captive portal) gets a clear error.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use crate::SshError;

/// How long each stage of a connect may take. Mobile networks fail by going quiet, so every
/// stage has a bound.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// The DNS lookup.
    pub resolve: Duration,
    /// The TCP connect, shared out over all the name's addresses.
    pub connect: Duration,
    /// From TCP connected to logged in: the SSH version exchange, key exchange and auth.
    pub handshake: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts { resolve: Duration::from_secs(10), connect: Duration::from_secs(10), handshake: Duration::from_secs(20) }
    }
}

/// Resolve `host` and connect to the first of its addresses that answers.
pub(crate) async fn open(host: &str, port: u16, t: &Timeouts) -> Result<(TcpStream, SocketAddr), SshError> {
    let unresolvable = || SshError::Unresolvable { host: host.to_owned() };
    let addrs: Vec<SocketAddr> = match tokio::time::timeout(t.resolve, tokio::net::lookup_host((host, port))).await {
        Ok(Ok(a)) => a.collect(),
        Ok(Err(_)) | Err(_) => return Err(unresolvable()),
    };
    if addrs.is_empty() {
        return Err(unresolvable());
    }
    let end = tokio::time::Instant::now() + t.connect;
    let mut first_failure: Option<io::Error> = None;
    for (i, addr) in addrs.iter().enumerate() {
        // Each address gets a fair share of what's left, so one black-holed address (an IPv6
        // route that goes nowhere) can't use up the time the next one needs.
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        let share = left / (addrs.len() - i) as u32;
        match tokio::time::timeout(share, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                return Ok((s, *addr));
            }
            Ok(Err(e)) => {
                first_failure.get_or_insert(e);
            }
            Err(_) => {}
        }
    }
    Err(match first_failure {
        Some(e) => SshError::Unreachable { host: host.to_owned(), port, reason: reason(&e) },
        None => SshError::ConnectTimeout { host: host.to_owned(), port, secs: t.connect.as_secs_f64().ceil() as u64 },
    })
}

fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => "connection refused. Nothing is listening there; is sshd running, and is the port right?".into(),
        io::ErrorKind::HostUnreachable => "no route to host. The host may be off, or reachable only over a VPN (such as Tailscale) that isn't connected".into(),
        io::ErrorKind::NetworkUnreachable => "the network is unreachable. Check this device's connection, or a VPN (such as Tailscale) that isn't connected".into(),
        io::ErrorKind::TimedOut => "the connection timed out".into(),
        _ => e.to_string(),
    }
}

/// How many of the server's first bytes are kept to judge what answered.
const SNIFF: usize = 512;

/// A stream that keeps a copy of the first [`SNIFF`] bytes read from it.
pub(crate) struct Sniff {
    inner: TcpStream,
    seen: Arc<Mutex<Vec<u8>>>,
}

impl Sniff {
    pub(crate) fn new(inner: TcpStream) -> (Sniff, Arc<Mutex<Vec<u8>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        (Sniff { inner, seen: seen.clone() }, seen)
    }
}

impl AsyncRead for Sniff {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = r {
            let mut seen = self.seen.lock().unwrap();
            if seen.len() < SNIFF {
                let new = &buf.filled()[before..];
                let take = new.len().min(SNIFF - seen.len());
                seen.extend_from_slice(&new[..take]);
            }
        }
        r
    }
}

impl AsyncWrite for Sniff {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }
    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

/// What answered instead of SSH, judged from the first bytes it sent; `None` when it sent
/// nothing or an SSH version line is among them. The bytes themselves are never shown.
pub(crate) fn not_ssh(first: &[u8]) -> Option<&'static str> {
    if first.is_empty() || first.windows(4).any(|w| w == b"SSH-") {
        return None;
    }
    let lower = first.to_ascii_lowercase();
    let web = lower.starts_with(b"http/") || lower.windows(5).any(|w| w == b"<html") || lower.windows(9).any(|w| w == b"<!doctype");
    Some(if web {
        "it looks like a web page, so this network may want you to sign in first (a Wi-Fi sign-in page or a proxy). Open Safari, sign in, then retry"
    } else {
        "it sent something else. A captive portal, a proxy or another service may be on that port"
    })
}

#[cfg(test)]
mod tests {
    use super::not_ssh;

    #[test]
    fn judges_what_answered() {
        assert_eq!(not_ssh(b""), None);
        assert_eq!(not_ssh(b"SSH-2.0-OpenSSH_9.6\r\n"), None);
        // RFC 4253 allows lines before the version line.
        assert_eq!(not_ssh(b"Welcome\r\nSSH-2.0-x\r\n"), None);
        assert!(not_ssh(b"HTTP/1.1 302 Found\r\nLocation: http://login\r\n").unwrap().contains("web page"));
        assert!(not_ssh(b"<!DOCTYPE html><html>").unwrap().contains("web page"));
        assert!(not_ssh(&[0x16, 0x03, 0x01, 0x00, 0xff]).unwrap().contains("something else"));
    }
}
