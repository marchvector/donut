//! `--demo`: the locked-down mode for the App Review demo host (tools/testsshd/DEMO.md). The
//! rest of testsshd trusts its client (it is a test fixture on loopback); a demo host faces the
//! internet, so this module holds what it enforces instead:
//!
//! - [`confine`] and [`SftpFilter`]: every path an SFTP client sends is resolved inside the
//!   sandbox (no `..`, absolute path or symlink leads out), symlink and hard-link creation are
//!   refused, and only a few `@openssh.com` extensions pass. The system `sftp-server` behind the
//!   filter only ever sees absolute paths already checked.
//! - [`Limits`] and [`Gate`]: connection counts (total and per address), a per-address
//!   connection rate, channel and mosh session caps, idle, login and lifetime timeouts.
//! - [`forward_allowed`]: port forwarding only to an explicit allow-list.
//!
//! Exec of anything but the app's own commands is refused in main.rs (`demo_exec_allowed`).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::net::IpAddr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What a demo host allows. The defaults suit a small VPS serving a handful of reviewers.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Connections open at once, from everyone.
    pub max_conns: usize,
    /// Connections open at once from one address.
    pub max_conns_per_ip: usize,
    /// New connections one address may open per minute.
    pub conns_per_ip_per_min: usize,
    /// Channels (sessions, SFTP, forwards) one connection may open over its life.
    pub max_channels: usize,
    /// mosh-servers running at once, from everyone.
    pub max_mosh: usize,
    /// A connection that hasn't logged in by then is dropped.
    pub login_timeout: Duration,
    /// A connection with no traffic for this long is dropped.
    pub idle_timeout: Duration,
    /// A connection is dropped after this long whatever it does.
    pub max_session: Duration,
    /// mosh-server exits after this long without hearing from its client.
    pub mosh_idle: Duration,
    /// The longest line the fake hc, the fake git lookup or the shell keep before dropping it.
    pub max_line: usize,
    /// The largest SFTP packet passed on (OpenSSH's own limit is 256 KiB of data).
    pub max_sftp_packet: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_conns: 32,
            max_conns_per_ip: 6,
            conns_per_ip_per_min: 20,
            max_channels: 64,
            max_mosh: 8,
            login_timeout: Duration::from_secs(20),
            idle_timeout: Duration::from_secs(15 * 60),
            max_session: Duration::from_secs(2 * 60 * 60),
            mosh_idle: Duration::from_secs(10 * 60),
            max_line: 64 * 1024,
            max_sftp_packet: 256 * 1024 + 1024,
        }
    }
}

/// Admission control for new connections: counts and a sliding one-minute rate per address.
#[derive(Debug)]
pub struct Gate {
    limits: Limits,
    inner: Mutex<GateState>,
}

#[derive(Debug, Default)]
struct GateState {
    open: usize,
    per_ip: HashMap<IpAddr, usize>,
    recent: HashMap<IpAddr, VecDeque<Instant>>,
}

/// Why a connection was turned away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Full,
    TooManyFromAddress,
    TooFast,
}

/// A connection let in; dropping it gives its slot back.
#[derive(Debug)]
pub struct Ticket<'a> {
    gate: &'a Gate,
    ip: IpAddr,
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut g = self.gate.inner.lock().unwrap();
        g.open = g.open.saturating_sub(1);
        if let Some(n) = g.per_ip.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                g.per_ip.remove(&self.ip);
            }
        }
    }
}

impl Gate {
    pub fn new(limits: Limits) -> Gate {
        Gate { limits, inner: Mutex::new(GateState::default()) }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Let a connection from `ip` in at `now`, or say why not. A refused attempt still counts
    /// toward the address's rate, so hammering doesn't get cheaper.
    pub fn admit(&self, ip: IpAddr, now: Instant) -> Result<Ticket<'_>, Refusal> {
        let mut g = self.inner.lock().unwrap();
        let recent = g.recent.entry(ip).or_default();
        while recent.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            recent.pop_front();
        }
        let too_fast = recent.len() >= self.limits.conns_per_ip_per_min;
        recent.push_back(now);
        // Forget quiet addresses so the table can't grow without bound.
        if g.recent.len() > 4096 {
            g.recent.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < Duration::from_secs(60)));
        }
        if too_fast {
            return Err(Refusal::TooFast);
        }
        if g.open >= self.limits.max_conns {
            return Err(Refusal::Full);
        }
        if g.per_ip.get(&ip).copied().unwrap_or(0) >= self.limits.max_conns_per_ip {
            return Err(Refusal::TooManyFromAddress);
        }
        g.open += 1;
        *g.per_ip.entry(ip).or_default() += 1;
        Ok(Ticket { gate: self, ip })
    }
}

/// A port-forward target the demo allows: `host:port`, where host is `127.0.0.1` or `localhost`
/// (the same port either way).
pub fn forward_allowed(allow: &[(String, u16)], host: &str, port: u32) -> bool {
    let norm = |h: &str| if h == "localhost" { "127.0.0.1".to_owned() } else { h.to_owned() };
    allow.iter().any(|(h, p)| u32::from(*p) == port && norm(h) == norm(host))
}

/// Lexically normalise an absolute path: drop `.`, apply `..` (never above `/`).
fn normalise(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
        }
    }
    out
}

/// The deepest existing ancestor of `p` (itself included) resolved with symlinks followed, with
/// the rest (names that don't exist yet, so can't be links) put back on. `None` if a link on the
/// way can't be resolved (dangling): what it would create is somewhere we can't check.
fn resolve_existing(p: &Path) -> Option<PathBuf> {
    let mut rest: Vec<&OsStr> = Vec::new();
    let mut cur = p;
    loop {
        if std::fs::symlink_metadata(cur).is_ok() {
            let mut base = std::fs::canonicalize(cur).ok()?;
            for n in rest.iter().rev() {
                base.push(n);
            }
            return Some(base);
        }
        rest.push(cur.file_name()?);
        cur = cur.parent()?;
    }
}

/// Where `path` (as an SFTP client sent it: relative to the sandbox, or absolute) lands, if that
/// is inside `root` (canonical). The answer is absolute, with every directory on the way resolved,
/// and its last name kept as is: an operation on a symlink itself (lstat, remove, rename,
/// readlink) still reaches the link. A last name that is a symlink must point inside too (open
/// and stat follow it).
pub fn confine(root: &Path, path: &[u8]) -> Option<PathBuf> {
    if path.contains(&0) {
        return None;
    }
    let p = Path::new(OsStr::from_bytes(path));
    let abs = normalise(&if p.is_absolute() { p.to_path_buf() } else { root.join(p) });
    if abs == root {
        return Some(root.to_path_buf());
    }
    let (parent, name) = (abs.parent()?, abs.file_name()?);
    let at = resolve_existing(parent)?.join(name);
    if !at.starts_with(root) || at == root.parent().unwrap_or(root) {
        return None;
    }
    if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
        let target = std::fs::canonicalize(&at).ok()?;
        if !target.starts_with(root) {
            return None;
        }
    }
    Some(at)
}

/// Whether a path goes through a `.git` folder (any case: macOS and some file systems fold it).
pub fn in_git_dir(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::Normal(n) if n.eq_ignore_ascii_case(".git")))
}

// SFTP v3 (draft-ietf-secsh-filexfer-02) packet types the filter looks at.
const INIT: u8 = 1;
const OPEN: u8 = 3;
const LSTAT: u8 = 7;
const SETSTAT: u8 = 9;
const OPENDIR: u8 = 11;
const REMOVE: u8 = 13;
const MKDIR: u8 = 14;
const RMDIR: u8 = 15;
const REALPATH: u8 = 16;
const STAT: u8 = 17;
const RENAME: u8 = 18;
const READLINK: u8 = 19;
const SYMLINK: u8 = 20;
const STATUS: u8 = 101;
const EXTENDED: u8 = 200;
// Handle-based requests: no path, passed on as they are.
const HANDLE_OPS: [u8; 6] = [4, 5, 6, 8, 10, 12]; // CLOSE READ WRITE FSTAT FSETSTAT READDIR

const FX_PERMISSION_DENIED: u32 = 3;
const FX_OP_UNSUPPORTED: u32 = 8;

/// Extensions passed on: the rename OpenSSH clients prefer (both paths checked), statvfs (its
/// path checked) and the handle-only ones. Anything else (hardlink@openssh.com,
/// expand-path@openssh.com, copy-data, home-directory, …) is refused.
const EXT_TWO_PATHS: [&str; 1] = ["posix-rename@openssh.com"];
const EXT_ONE_PATH: [&str; 2] = ["statvfs@openssh.com", "lsetstat@openssh.com"];
const EXT_HANDLE: [&str; 3] = ["fstatvfs@openssh.com", "fsync@openssh.com", "limits@openssh.com"];

/// What to do with one client packet (its 4-byte length included).
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Send this to sftp-server (the packet, its paths rewritten to the checked absolute ones).
    Forward(Vec<u8>),
    /// Don't: send this STATUS reply to the client instead.
    Reply(Vec<u8>),
    /// A packet that isn't SFTP or is too big: end the channel.
    Close,
}

fn status(id: u32, code: u32, msg: &str) -> Vec<u8> {
    let mut body = vec![STATUS];
    body.extend_from_slice(&id.to_be_bytes());
    body.extend_from_slice(&code.to_be_bytes());
    put_str(&mut body, msg.as_bytes());
    put_str(&mut body, b"en");
    frame(body)
}

fn frame(body: Vec<u8>) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend(body);
    out
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s);
}

fn get_u32(b: &[u8], at: &mut usize) -> Option<u32> {
    let v = u32::from_be_bytes(b.get(*at..*at + 4)?.try_into().ok()?);
    *at += 4;
    Some(v)
}

fn get_str<'a>(b: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let n = get_u32(b, at)? as usize;
    let s = b.get(*at..at.checked_add(n)?)?;
    *at += n;
    Some(s)
}

/// Splits the client's byte stream into SFTP packets and judges each one against the sandbox.
#[derive(Debug)]
pub struct SftpFilter {
    root: PathBuf,
    max_packet: usize,
    buf: Vec<u8>,
}

impl SftpFilter {
    /// `root` must be canonical.
    pub fn new(root: PathBuf, max_packet: usize) -> SftpFilter {
        SftpFilter { root, max_packet, buf: Vec::new() }
    }

    /// Feed client bytes; get the verdict for every packet they completed, in order.
    pub fn feed(&mut self, data: &[u8]) -> Vec<Verdict> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 4 {
                break;
            }
            let len = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if len == 0 || len > self.max_packet {
                out.push(Verdict::Close);
                self.buf.clear();
                break;
            }
            if self.buf.len() < 4 + len {
                break;
            }
            let pkt: Vec<u8> = self.buf.drain(..4 + len).collect();
            out.push(self.judge(&pkt[4..]));
        }
        out
    }

    fn judge(&self, body: &[u8]) -> Verdict {
        let kind = body[0];
        if kind == INIT {
            return Verdict::Forward(frame(body.to_vec()));
        }
        let mut at = 1;
        let Some(id) = get_u32(body, &mut at) else { return Verdict::Close };
        if HANDLE_OPS.contains(&kind) {
            return Verdict::Forward(frame(body.to_vec()));
        }
        let denied = || Verdict::Reply(status(id, FX_PERMISSION_DENIED, "outside the demo folder"));
        let unsupported = || Verdict::Reply(status(id, FX_OP_UNSUPPORTED, "not on the demo host"));
        // Rebuild the packet with `n` paths checked and rewritten, then the rest as it was.
        let rewrite = |at: usize, n: usize, prefix: &[u8]| -> Verdict {
            let mut at = at;
            let mut out = vec![kind];
            out.extend_from_slice(&id.to_be_bytes());
            out.extend_from_slice(prefix);
            for _ in 0..n {
                let Some(p) = get_str(body, &mut at) else { return Verdict::Close };
                // No `.git` either: git runs in the scenario repos (the diff and branch lookups),
                // and a hook or a config written there would run commands.
                let Some(ok) = confine(&self.root, p).filter(|p| !in_git_dir(p)) else { return denied() };
                put_str(&mut out, ok.as_os_str().as_bytes());
            }
            out.extend_from_slice(&body[at..]);
            Verdict::Forward(frame(out))
        };
        match kind {
            OPEN | LSTAT | SETSTAT | OPENDIR | REMOVE | MKDIR | RMDIR | REALPATH | STAT | READLINK => rewrite(at, 1, &[]),
            RENAME => rewrite(at, 2, &[]),
            SYMLINK => unsupported(),
            EXTENDED => {
                let name_at = at;
                let Some(name) = get_str(body, &mut at) else { return Verdict::Close };
                let name = String::from_utf8_lossy(name);
                let prefix = &body[name_at..at];
                if EXT_TWO_PATHS.contains(&name.as_ref()) {
                    rewrite(at, 2, prefix)
                } else if EXT_ONE_PATH.contains(&name.as_ref()) {
                    rewrite(at, 1, prefix)
                } else if EXT_HANDLE.contains(&name.as_ref()) {
                    Verdict::Forward(frame(body.to_vec()))
                } else {
                    unsupported()
                }
            }
            _ => unsupported(),
        }
    }
}

/// Splits sftp-server's output into whole packets, so a refusal the filter writes never lands
/// in the middle of one of them.
#[derive(Debug, Default)]
pub struct Framer {
    buf: Vec<u8>,
}

impl Framer {
    pub fn feed(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        while self.buf.len() >= 4 {
            let len = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if self.buf.len() < 4 + len {
                break;
            }
            out.push(self.buf.drain(..4 + len).collect());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("donut-demo-unit-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home/sub")).unwrap();
        std::fs::write(d.join("home/a.txt"), "a").unwrap();
        std::fs::write(d.join("outside.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(d.join("outside.txt"), d.join("home/out-link")).unwrap();
        std::os::unix::fs::symlink(d.join("home/a.txt"), d.join("home/in-link")).unwrap();
        std::os::unix::fs::symlink(d.join("nowhere"), d.join("home/dangling")).unwrap();
        std::os::unix::fs::symlink(d.clone(), d.join("home/up-dir")).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }

    fn req(kind: u8, id: u32, strs: &[&[u8]], tail: &[u8]) -> Vec<u8> {
        let mut b = vec![kind];
        b.extend_from_slice(&id.to_be_bytes());
        for s in strs {
            put_str(&mut b, s);
        }
        b.extend_from_slice(tail);
        frame(b)
    }

    fn status_code(v: &Verdict) -> Option<u32> {
        let Verdict::Reply(p) = v else { return None };
        assert_eq!(p[4], STATUS);
        Some(u32::from_be_bytes(p[9..13].try_into().unwrap()))
    }

    #[test]
    fn confine_keeps_paths_inside_the_sandbox() {
        let d = sandbox("confine");
        let root = d.join("home");
        let ok = |p: &str| confine(&root, p.as_bytes());
        assert_eq!(ok("a.txt"), Some(root.join("a.txt")));
        assert_eq!(ok("."), Some(root.clone()));
        assert_eq!(ok(""), Some(root.clone()));
        assert_eq!(ok("sub/../a.txt"), Some(root.join("a.txt")));
        assert_eq!(ok(root.join("sub/new.txt").to_str().unwrap()), Some(root.join("sub/new.txt")));
        assert_eq!(ok("sub/new-dir/new.txt"), Some(root.join("sub/new-dir/new.txt")), "a file in a folder not made yet");
        assert_eq!(ok("in-link"), Some(root.join("in-link")), "a link that stays inside is the link itself");
        // Out by `..`, by an absolute path, by a symlink (as the last name or on the way), by a
        // dangling link (whatever it would create is unchecked), or with a NUL.
        for bad in ["..", "../outside.txt", "sub/../../outside.txt", "/etc/passwd", "/", "out-link", "up-dir/outside.txt",
            "up-dir", "dangling", "dangling/x"] {
            assert_eq!(ok(bad), None, "{bad} got out");
        }
        assert_eq!(confine(&root, b"a.txt\0/etc/passwd"), None);
        assert_eq!(ok(d.join("outside.txt").to_str().unwrap()), None);
        // `..` above `/` stays at `/`, still outside.
        assert_eq!(ok("../../../../../../../../etc"), None);
    }

    #[test]
    fn the_filter_rewrites_paths_and_refuses_escapes_links_and_unknown_extensions() {
        let d = sandbox("filter");
        let root = d.join("home");
        let mut f = SftpFilter::new(root.clone(), 300 * 1024);
        // INIT and a handle op pass untouched.
        let init = frame(vec![INIT, 0, 0, 0, 3]);
        assert_eq!(f.feed(&init), vec![Verdict::Forward(init.clone())]);
        let read = req(5, 9, &[b"h1"], &[0; 12]);
        assert_eq!(f.feed(&read), vec![Verdict::Forward(read.clone())]);
        // A relative OPEN is rewritten to the checked absolute path; its flags and attrs stay.
        let tail = [0, 0, 0, 1, 0, 0, 0, 0];
        let v = f.feed(&req(OPEN, 1, &[b"a.txt"], &tail));
        assert_eq!(v, vec![Verdict::Forward(req(OPEN, 1, &[root.join("a.txt").as_os_str().as_bytes()], &tail))]);
        // Escapes get PERMISSION_DENIED with the request's id; nothing reaches sftp-server.
        for (kind, paths) in [(OPEN, vec!["/etc/passwd"]), (OPENDIR, vec!["/"]), (STAT, vec!["../outside.txt"]),
            (REALPATH, vec![".."]), (REMOVE, vec!["out-link"]), (MKDIR, vec!["up-dir/x"]), (SETSTAT, vec!["/etc/hosts"]),
            (RENAME, vec!["a.txt", "../stolen.txt"]), (RENAME, vec!["/etc/passwd", "p.txt"]),
            (OPEN, vec!["repo/.git/hooks/post-checkout"]), (MKDIR, vec![".GIT"]), (RENAME, vec!["a.txt", "r/.git/config"])] {
            let strs: Vec<&[u8]> = paths.iter().map(|p| p.as_bytes()).collect();
            let v = f.feed(&req(kind, 7, &strs, &[0, 0, 0, 0]));
            assert_eq!(v.len(), 1);
            assert_eq!(status_code(&v[0]), Some(FX_PERMISSION_DENIED), "{kind} {paths:?} was let through: {v:?}");
            let Verdict::Reply(p) = &v[0] else { unreachable!() };
            assert_eq!(&p[5..9], &7u32.to_be_bytes(), "the refusal answers the request's id");
        }
        // Making links is refused outright, even inside.
        assert_eq!(status_code(&f.feed(&req(SYMLINK, 3, &[b"x", b"a.txt"], &[]))[0]), Some(FX_OP_UNSUPPORTED));
        assert_eq!(status_code(&f.feed(&req(EXTENDED, 4, &[b"hardlink@openssh.com", b"a.txt", b"h.txt"], &[]))[0]), Some(FX_OP_UNSUPPORTED));
        assert_eq!(status_code(&f.feed(&req(EXTENDED, 4, &[b"expand-path@openssh.com", b"~"], &[]))[0]), Some(FX_OP_UNSUPPORTED));
        // posix-rename checks both paths.
        assert_eq!(status_code(&f.feed(&req(EXTENDED, 5, &[b"posix-rename@openssh.com", b"a.txt", b"/tmp/x"], &[]))[0]), Some(FX_PERMISSION_DENIED));
        let v = f.feed(&req(EXTENDED, 5, &[b"posix-rename@openssh.com", b"a.txt", b"b.txt"], &[]));
        let want = req(EXTENDED, 5, &[b"posix-rename@openssh.com", root.join("a.txt").as_os_str().as_bytes(), root.join("b.txt").as_os_str().as_bytes()], &[]);
        assert_eq!(v, vec![Verdict::Forward(want)]);
        // An unknown packet type is refused; an oversized or zero-length one ends the channel.
        assert_eq!(status_code(&f.feed(&req(99, 6, &[], &[]))[0]), Some(FX_OP_UNSUPPORTED));
        assert_eq!(f.feed(&(400 * 1024u32).to_be_bytes()), vec![Verdict::Close]);
    }

    #[test]
    fn the_filter_and_framer_handle_packets_split_and_joined() {
        let d = sandbox("split");
        let root = d.join("home");
        let mut f = SftpFilter::new(root.clone(), 300 * 1024);
        let mut both = req(STAT, 1, &[b"a.txt"], &[]);
        both.extend(req(STAT, 2, &[b"/etc"], &[]));
        let (a, b) = both.split_at(7);
        assert!(f.feed(a).is_empty());
        let v = f.feed(b);
        assert_eq!(v.len(), 2);
        assert!(matches!(v[0], Verdict::Forward(_)));
        assert_eq!(status_code(&v[1]), Some(FX_PERMISSION_DENIED));
        let mut fr = Framer::default();
        let p = status(1, 0, "ok");
        let mut two = p.clone();
        two.extend(&p);
        assert!(fr.feed(&two[..3]).is_empty());
        assert_eq!(fr.feed(&two[3..]), vec![p.clone(), p]);
    }

    #[test]
    fn the_gate_caps_connections_and_their_rate() {
        let g = Gate::new(Limits { max_conns: 3, max_conns_per_ip: 2, conns_per_ip_per_min: 3, ..Limits::default() });
        let (a, b, c): (IpAddr, IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap(), "192.0.2.3".parse().unwrap());
        let t0 = Instant::now();
        let a1 = g.admit(a, t0).unwrap();
        let _a2 = g.admit(a, t0).unwrap();
        assert_eq!(g.admit(a, t0).unwrap_err(), Refusal::TooManyFromAddress);
        let _b1 = g.admit(b, t0).unwrap();
        assert_eq!(g.admit(c, t0).unwrap_err(), Refusal::Full);
        drop(a1);
        // a's slot is back, but a has now tried 3 times this minute.
        assert_eq!(g.admit(a, t0).unwrap_err(), Refusal::TooFast);
        // A minute on, a may connect again (and has a free slot).
        let _a3 = g.admit(a, t0 + Duration::from_secs(61)).unwrap();
    }

    #[test]
    fn forwards_need_the_allow_list() {
        let allow = vec![("127.0.0.1".to_owned(), 8080)];
        assert!(forward_allowed(&allow, "127.0.0.1", 8080));
        assert!(forward_allowed(&allow, "localhost", 8080));
        assert!(!forward_allowed(&allow, "127.0.0.1", 22));
        assert!(!forward_allowed(&allow, "10.0.0.1", 8080));
        assert!(!forward_allowed(&allow, "metadata.google.internal", 80));
        assert!(!forward_allowed(&[], "127.0.0.1", 8080));
    }
}
