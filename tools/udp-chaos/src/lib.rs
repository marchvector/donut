//! A dev-only UDP relay that sits between a mosh client and `mosh-server` and misbehaves on
//! purpose (issue #19). Every decision comes from a seeded PRNG per direction, so the same seed
//! and the same packets give the same drops, delays, duplicates and bit flips.
//!
//! - [`Profile`]: what goes wrong (`lossy`, `reorder-dup`, `latency`, `blackout`, `replay`,
//!   `corrupt`, `nat-rebind`, or `clean`), parsed from `name[:key=value,...]`.
//! - [`Engine`]: the pure decision core: packets and clock ticks in, [`Action`]s out. No sockets,
//!   no clock of its own, so unit tests drive it deterministically.
//! - [`Relay`]: the engine on real sockets: listens on one UDP address, forwards to `upstream`.
//!
//! Directions: [`Dir::Up`] is client → server, [`Dir::Down`] server → client. Never expose it
//! beyond loopback: it forwards anything it is sent.

use std::collections::VecDeque;
use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;

/// Packet direction through the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Client → server.
    Up,
    /// Server → client.
    Down,
}

impl Dir {
    fn i(self) -> usize {
        match self {
            Dir::Up => 0,
            Dir::Down => 1,
        }
    }
}

/// What the relay does to traffic. Rates are probabilities in `0.0..=1.0`, times milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub enum Profile {
    /// Forward everything untouched.
    Clean,
    /// Drop each packet with probability `up` (client → server) / `down` (server → client).
    Lossy { up: f64, down: f64 },
    /// Hold a packet back (probability `reorder`) until the next one in the same direction has
    /// gone, or `hold_ms` passes; send a packet twice with probability `dup`.
    ReorderDup { reorder: f64, dup: f64, hold_ms: u64 },
    /// Delay each packet by a uniform `min_ms..=max_ms` (jitter; packets may overtake).
    Latency { min_ms: u64, max_ms: u64 },
    /// Drop everything for `for_ms` starting `after_ms` after the relay starts; with `every_ms`
    /// > 0 the window repeats every `every_ms`.
    Blackout { after_ms: u64, for_ms: u64, every_ms: u64 },
    /// A blackout during which earlier captured server → client packets are re-sent to the
    /// client every `interval_ms` (stale but authentic: they must not count as contact).
    Replay { after_ms: u64, for_ms: u64, every_ms: u64, interval_ms: u64 },
    /// Flip `1..=bits` random bits in a packet with probability `up` (client → server) /
    /// `down` (server → client).
    Corrupt { up: f64, down: f64, bits: u32 },
    /// Every `every_ms`, client → server traffic leaves from a fresh source port (a NAT
    /// rebinding); replies to the old port are lost.
    NatRebind { every_ms: u64 },
}

/// The profile names [`Profile::parse`] accepts.
pub const PROFILES: &[&str] = &["clean", "lossy", "reorder-dup", "latency", "blackout", "replay", "corrupt", "nat-rebind"];

impl Profile {
    /// `name` or `name:key=value,key=value`. Keys per profile:
    /// lossy `rate` (both ways), `up`, `down`; reorder-dup `reorder`, `dup`, `hold`;
    /// latency `min`, `max`; blackout `after`, `for`, `every`; replay `after`, `for`, `every`,
    /// `interval`; corrupt `rate` (both ways), `up`, `down`, `bits`; nat-rebind `every`. Unknown keys are refused.
    pub fn parse(spec: &str) -> Result<Profile, String> {
        let (name, args) = spec.split_once(':').unwrap_or((spec, ""));
        let mut kv: Vec<(&str, &str)> = Vec::new();
        for part in args.split(',').filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').ok_or_else(|| format!("{name}: expected key=value, got {part:?}"))?;
            kv.push((k.trim(), v.trim()));
        }
        let mut p = match name {
            "clean" => Profile::Clean,
            "lossy" => Profile::Lossy { up: 0.3, down: 0.3 },
            "reorder-dup" => Profile::ReorderDup { reorder: 0.3, dup: 0.2, hold_ms: 50 },
            "latency" => Profile::Latency { min_ms: 300, max_ms: 800 },
            "blackout" => Profile::Blackout { after_ms: 3000, for_ms: 10_000, every_ms: 0 },
            "replay" => Profile::Replay { after_ms: 3000, for_ms: 10_000, every_ms: 0, interval_ms: 200 },
            "corrupt" => Profile::Corrupt { up: 0.1, down: 0.1, bits: 3 },
            "nat-rebind" => Profile::NatRebind { every_ms: 5000 },
            _ => return Err(format!("unknown profile {name:?} (one of {})", PROFILES.join(", "))),
        };
        for (k, v) in kv {
            let rate = || -> Result<f64, String> {
                let r: f64 = v.parse().map_err(|_| format!("{name}.{k}: not a number: {v:?}"))?;
                if (0.0..=1.0).contains(&r) { Ok(r) } else { Err(format!("{name}.{k}: {r} is not in 0..=1")) }
            };
            let ms = || -> Result<u64, String> { v.parse().map_err(|_| format!("{name}.{k}: not a whole number: {v:?}")) };
            match (&mut p, k) {
                (Profile::Lossy { up, down }, "rate") => (*up, *down) = (rate()?, rate()?),
                (Profile::Lossy { up, .. }, "up") => *up = rate()?,
                (Profile::Lossy { down, .. }, "down") => *down = rate()?,
                (Profile::ReorderDup { reorder, .. }, "reorder") => *reorder = rate()?,
                (Profile::ReorderDup { dup, .. }, "dup") => *dup = rate()?,
                (Profile::ReorderDup { hold_ms, .. }, "hold") => *hold_ms = ms()?,
                (Profile::Latency { min_ms, .. }, "min") => *min_ms = ms()?,
                (Profile::Latency { max_ms, .. }, "max") => *max_ms = ms()?,
                (Profile::Blackout { after_ms, .. } | Profile::Replay { after_ms, .. }, "after") => *after_ms = ms()?,
                (Profile::Blackout { for_ms, .. } | Profile::Replay { for_ms, .. }, "for") => *for_ms = ms()?,
                (Profile::Blackout { every_ms, .. } | Profile::Replay { every_ms, .. }, "every") => *every_ms = ms()?,
                (Profile::Replay { interval_ms, .. }, "interval") => *interval_ms = ms()?.max(1),
                (Profile::Corrupt { up, down, .. }, "rate") => (*up, *down) = (rate()?, rate()?),
                (Profile::Corrupt { up, .. }, "up") => *up = rate()?,
                (Profile::Corrupt { down, .. }, "down") => *down = rate()?,
                (Profile::Corrupt { bits, .. }, "bits") => *bits = (ms()? as u32).max(1),
                (Profile::NatRebind { every_ms }, "every") => *every_ms = ms()?.max(1),
                _ => return Err(format!("{name}: unknown setting {k:?}")),
            }
        }
        if let Profile::Latency { min_ms, max_ms } = p {
            if min_ms > max_ms {
                return Err(format!("latency: min {min_ms} > max {max_ms}"));
            }
        }
        if let Profile::Blackout { for_ms, every_ms, .. } | Profile::Replay { for_ms, every_ms, .. } = p {
            if every_ms != 0 && every_ms <= for_ms {
                return Err(format!("{name}: every ({every_ms}) must be longer than for ({for_ms})"));
            }
        }
        Ok(p)
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Profile::Clean => write!(f, "clean"),
            Profile::Lossy { up, down } => write!(f, "lossy:up={up},down={down}"),
            Profile::ReorderDup { reorder, dup, hold_ms } => write!(f, "reorder-dup:reorder={reorder},dup={dup},hold={hold_ms}"),
            Profile::Latency { min_ms, max_ms } => write!(f, "latency:min={min_ms},max={max_ms}"),
            Profile::Blackout { after_ms, for_ms, every_ms } => write!(f, "blackout:after={after_ms},for={for_ms},every={every_ms}"),
            Profile::Replay { after_ms, for_ms, every_ms, interval_ms } => {
                write!(f, "replay:after={after_ms},for={for_ms},every={every_ms},interval={interval_ms}")
            }
            Profile::Corrupt { up, down, bits } => write!(f, "corrupt:up={up},down={down},bits={bits}"),
            Profile::NatRebind { every_ms } => write!(f, "nat-rebind:every={every_ms}"),
        }
    }
}

/// splitmix64: tiny, seedable, good enough for test chaos.
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

/// What the engine wants done.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Send `bytes` onward in `dir` after `delay`.
    Send { dir: Dir, bytes: Vec<u8>, delay: Duration },
    /// Move client → server traffic to a fresh source port.
    Rebind,
}

/// Counters, per direction where it matters (`[up, down]`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub received: [u64; 2],
    pub sent: [u64; 2],
    pub dropped: [u64; 2],
    pub duplicated: [u64; 2],
    pub reordered: [u64; 2],
    pub corrupted: [u64; 2],
    /// Captured server → client packets re-sent during a replay window.
    pub replayed: u64,
    pub rebinds: u64,
}

/// Most server → client packets kept for replay.
const CAPTURE: usize = 64;

/// The decision core. Feed it packets ([`Engine::packet`]) and clock ticks ([`Engine::tick`])
/// with the time since the relay started; it answers with [`Action`]s.
#[derive(Debug, Clone)]
pub struct Engine {
    profile: Profile,
    rng: [Rng; 2],
    held: [Option<(Vec<u8>, Duration)>; 2],
    captured: VecDeque<Vec<u8>>,
    next_replay: Duration,
    replay_at: usize,
    next_rebind: Duration,
    pub stats: Stats,
}

impl Engine {
    pub fn new(profile: Profile, seed: u64) -> Engine {
        let next_rebind = match profile {
            Profile::NatRebind { every_ms } => Duration::from_millis(every_ms),
            _ => Duration::MAX,
        };
        Engine {
            profile,
            rng: [Rng(seed ^ 0x5550_5550_5550_5550), Rng(seed ^ 0x444F_574E_444F_574E)],
            held: [None, None],
            captured: VecDeque::new(),
            next_replay: Duration::ZERO,
            replay_at: 0,
            next_rebind,
            stats: Stats::default(),
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Whether `now` falls in a blackout (or replay) window.
    pub fn in_blackout(&self, now: Duration) -> bool {
        let (after, dur, every) = match self.profile {
            Profile::Blackout { after_ms, for_ms, every_ms } | Profile::Replay { after_ms, for_ms, every_ms, .. } => {
                (after_ms, for_ms, every_ms)
            }
            _ => return false,
        };
        let t = now.as_millis() as u64;
        if t < after {
            return false;
        }
        let into = if every == 0 { t - after } else { (t - after) % every };
        into < dur
    }

    fn send(&mut self, dir: Dir, bytes: Vec<u8>, delay: Duration, out: &mut Vec<Action>) {
        self.stats.sent[dir.i()] += 1;
        out.push(Action::Send { dir, bytes, delay });
    }

    /// A packet arrived from one side at `now`.
    pub fn packet(&mut self, dir: Dir, mut bytes: Vec<u8>, now: Duration) -> Vec<Action> {
        let d = dir.i();
        self.stats.received[d] += 1;
        let mut out = Vec::new();
        out.extend(self.tick(now));
        match self.profile.clone() {
            Profile::Clean | Profile::NatRebind { .. } => self.send(dir, bytes, Duration::ZERO, &mut out),
            Profile::Lossy { up, down } => {
                let rate = if dir == Dir::Up { up } else { down };
                if self.rng[d].unit() < rate {
                    self.stats.dropped[d] += 1;
                } else {
                    self.send(dir, bytes, Duration::ZERO, &mut out);
                }
            }
            Profile::ReorderDup { reorder, dup, .. } => {
                let (r_hold, r_dup) = (self.rng[d].unit(), self.rng[d].unit());
                if let Some((h, _)) = self.held[d].take() {
                    // The held one goes after this one: swapped.
                    self.send(dir, bytes, Duration::ZERO, &mut out);
                    self.send(dir, h, Duration::ZERO, &mut out);
                } else if r_hold < reorder {
                    self.stats.reordered[d] += 1;
                    self.held[d] = Some((bytes, now));
                    return out;
                } else {
                    self.send(dir, bytes.clone(), Duration::ZERO, &mut out);
                    if r_dup < dup {
                        self.stats.duplicated[d] += 1;
                        self.send(dir, bytes, Duration::ZERO, &mut out);
                    }
                }
            }
            Profile::Latency { min_ms, max_ms } => {
                let ms = min_ms + self.rng[d].below(max_ms - min_ms + 1);
                self.send(dir, bytes, Duration::from_millis(ms), &mut out);
            }
            Profile::Blackout { .. } | Profile::Replay { .. } => {
                if self.in_blackout(now) {
                    self.stats.dropped[d] += 1;
                } else {
                    if dir == Dir::Down && matches!(self.profile, Profile::Replay { .. }) {
                        if self.captured.len() == CAPTURE {
                            self.captured.pop_front();
                        }
                        self.captured.push_back(bytes.clone());
                    }
                    self.send(dir, bytes, Duration::ZERO, &mut out);
                }
            }
            Profile::Corrupt { up, down, bits } => {
                let rate = if dir == Dir::Up { up } else { down };
                if !bytes.is_empty() && self.rng[d].unit() < rate {
                    let n = 1 + self.rng[d].below(bits as u64);
                    let mut flipped = std::collections::BTreeSet::new();
                    while (flipped.len() as u64) < n.min(bytes.len() as u64 * 8) {
                        flipped.insert(self.rng[d].below(bytes.len() as u64 * 8));
                    }
                    for bit in flipped {
                        bytes[(bit / 8) as usize] ^= 1 << (bit % 8);
                    }
                    self.stats.corrupted[d] += 1;
                }
                self.send(dir, bytes, Duration::ZERO, &mut out);
            }
        }
        out
    }

    /// Time passes: release packets held too long, replay during a replay window, rebind.
    pub fn tick(&mut self, now: Duration) -> Vec<Action> {
        let mut out = Vec::new();
        if let Profile::ReorderDup { hold_ms, .. } = self.profile {
            for dir in [Dir::Up, Dir::Down] {
                if self.held[dir.i()].as_ref().is_some_and(|(_, at)| now >= *at + Duration::from_millis(hold_ms)) {
                    let (h, _) = self.held[dir.i()].take().unwrap();
                    self.send(dir, h, Duration::ZERO, &mut out);
                }
            }
        }
        if let Profile::Replay { interval_ms, .. } = self.profile {
            if self.in_blackout(now) && now >= self.next_replay && !self.captured.is_empty() {
                let p = self.captured[self.replay_at % self.captured.len()].clone();
                self.replay_at += 1;
                self.stats.replayed += 1;
                self.next_replay = now + Duration::from_millis(interval_ms);
                self.send(Dir::Down, p, Duration::ZERO, &mut out);
            }
        }
        if let Profile::NatRebind { every_ms } = self.profile {
            if now >= self.next_rebind {
                self.stats.rebinds += 1;
                self.next_rebind = now + Duration::from_millis(every_ms);
                out.push(Action::Rebind);
            }
        }
        out
    }
}

/// How often the relay ticks the engine.
const TICK: Duration = Duration::from_millis(10);

/// A running relay. Dropping it stops it.
pub struct Relay {
    addr: SocketAddr,
    stats: Arc<Mutex<Stats>>,
    backs: Arc<Mutex<Vec<u16>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Relay {
    /// Listen on `listen` (port 0 for any) and relay to `upstream` with `profile`.
    pub async fn start(listen: SocketAddr, upstream: SocketAddr, profile: Profile, seed: u64) -> std::io::Result<Relay> {
        let front = Arc::new(UdpSocket::bind(listen).await?);
        let addr = front.local_addr()?;
        let stats = Arc::new(Mutex::new(Stats::default()));
        let backs = Arc::new(Mutex::new(Vec::new()));
        let back = Arc::new(back_socket(upstream).await?);
        backs.lock().unwrap().push(back.local_addr()?.port());
        let task = tokio::spawn(run(front, back, upstream, Engine::new(profile, seed), stats.clone(), backs.clone()));
        Ok(Relay { addr, stats, backs, task })
    }

    /// The address clients send to.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stats(&self) -> Stats {
        self.stats.lock().unwrap().clone()
    }

    /// Every source port client → server traffic has used, oldest first.
    pub fn source_ports(&self) -> Vec<u16> {
        self.backs.lock().unwrap().clone()
    }

    /// Keep relaying until the process ends (the bin's main loop).
    pub async fn run_forever(self) {
        let _keep = self;
        std::future::pending::<()>().await
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn back_socket(upstream: SocketAddr) -> std::io::Result<UdpSocket> {
    let local: SocketAddr = if upstream.is_ipv4() { "0.0.0.0:0".parse().unwrap() } else { "[::]:0".parse().unwrap() };
    let local = SocketAddr::new(if upstream.ip().is_loopback() { upstream.ip() } else { local.ip() }, 0);
    let s = UdpSocket::bind(local).await?;
    s.connect(upstream).await?;
    Ok(s)
}

async fn run(
    front: Arc<UdpSocket>,
    mut back: Arc<UdpSocket>,
    upstream: SocketAddr,
    mut engine: Engine,
    stats: Arc<Mutex<Stats>>,
    backs: Arc<Mutex<Vec<u16>>>,
) {
    let start = tokio::time::Instant::now();
    let mut client: Option<SocketAddr> = None;
    let mut tick = tokio::time::interval(TICK);
    let (mut fbuf, mut bbuf) = (vec![0u8; 65536], vec![0u8; 65536]);
    loop {
        let actions = tokio::select! {
            r = front.recv_from(&mut fbuf) => match r {
                Ok((n, from)) => {
                    client = Some(from);
                    engine.packet(Dir::Up, fbuf[..n].to_vec(), start.elapsed())
                }
                Err(_) => continue,
            },
            r = back.recv(&mut bbuf) => match r {
                Ok(n) => engine.packet(Dir::Down, bbuf[..n].to_vec(), start.elapsed()),
                Err(_) => continue,
            },
            _ = tick.tick() => engine.tick(start.elapsed()),
        };
        for a in actions {
            match a {
                Action::Send { dir: Dir::Up, bytes, delay } => {
                    let s = back.clone();
                    if delay.is_zero() {
                        let _ = s.send(&bytes).await;
                    } else {
                        tokio::spawn(async move {
                            tokio::time::sleep(delay).await;
                            let _ = s.send(&bytes).await;
                        });
                    }
                }
                Action::Send { dir: Dir::Down, bytes, delay } => {
                    let Some(to) = client else { continue };
                    let s = front.clone();
                    if delay.is_zero() {
                        let _ = s.send_to(&bytes, to).await;
                    } else {
                        tokio::spawn(async move {
                            tokio::time::sleep(delay).await;
                            let _ = s.send_to(&bytes, to).await;
                        });
                    }
                }
                Action::Rebind => {
                    if let Ok(s) = back_socket(upstream).await {
                        if let Ok(a) = s.local_addr() {
                            backs.lock().unwrap().push(a.port());
                        }
                        back = Arc::new(s);
                    }
                }
            }
        }
        *stats.lock().unwrap() = engine.stats.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn sent(actions: &[Action]) -> Vec<(Dir, Vec<u8>, Duration)> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Send { dir, bytes, delay } => Some((*dir, bytes.clone(), *delay)),
                Action::Rebind => None,
            })
            .collect()
    }

    /// Run `n` one-byte-numbered packets (as u16 big-endian) through the engine, 1 ms apart.
    fn run_n(p: &Profile, seed: u64, dir: Dir, n: u16) -> (Vec<Action>, Stats) {
        let mut e = Engine::new(p.clone(), seed);
        let mut out = Vec::new();
        for i in 0..n {
            out.extend(e.packet(dir, i.to_be_bytes().to_vec(), MS(i as u64)));
        }
        out.extend(e.tick(MS(n as u64 + 10_000)));
        (out, e.stats)
    }

    #[test]
    fn parses_profiles_and_refuses_bad_ones() {
        for name in PROFILES {
            let p = Profile::parse(name).unwrap();
            assert_eq!(Profile::parse(&p.to_string()).unwrap(), p, "{name} round-trips");
        }
        assert_eq!(Profile::parse("lossy:rate=0.5").unwrap(), Profile::Lossy { up: 0.5, down: 0.5 });
        assert_eq!(Profile::parse("latency:min=10,max=20").unwrap(), Profile::Latency { min_ms: 10, max_ms: 20 });
        for bad in ["nope", "lossy:rate=2", "lossy:rate", "lossy:speed=1", "latency:min=9,max=1", "blackout:for=10,every=5", "corrupt:rate=x"] {
            assert!(Profile::parse(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn clean_forwards_everything_in_order() {
        let (a, s) = run_n(&Profile::Clean, 1, Dir::Up, 100);
        let got: Vec<u16> = sent(&a).iter().map(|(_, b, _)| u16::from_be_bytes([b[0], b[1]])).collect();
        assert_eq!(got, (0..100).collect::<Vec<_>>());
        assert_eq!((s.sent[0], s.dropped[0]), (100, 0));
    }

    #[test]
    fn lossy_drops_about_the_rate_and_is_seeded() {
        let p = Profile::Lossy { up: 0.3, down: 0.0 };
        let (a, s) = run_n(&p, 7, Dir::Up, 10_000);
        assert!((2700..=3300).contains(&s.dropped[0]), "dropped {}", s.dropped[0]);
        assert_eq!(sent(&a).len() as u64 + s.dropped[0], 10_000);
        assert_eq!(run_n(&p, 7, Dir::Up, 10_000).0, a, "same seed, same drops");
        assert_ne!(run_n(&p, 8, Dir::Up, 10_000).0, a, "another seed, other drops");
        let (_, down) = run_n(&p, 7, Dir::Down, 1000);
        assert_eq!(down.dropped[1], 0, "down rate 0 drops nothing");
    }

    #[test]
    fn reorder_dup_swaps_and_duplicates_but_loses_nothing() {
        let p = Profile::ReorderDup { reorder: 0.3, dup: 0.2, hold_ms: 50 };
        let (a, s) = run_n(&p, 3, Dir::Down, 1000);
        let got: Vec<u16> = sent(&a).iter().map(|(_, b, _)| u16::from_be_bytes([b[0], b[1]])).collect();
        let mut uniq = got.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq, (0..1000).collect::<Vec<_>>(), "every packet arrives");
        assert!(got.windows(2).any(|w| w[1] < w[0]), "some arrive out of order");
        assert!(got.windows(2).any(|w| w[1] == w[0]), "some arrive twice");
        assert!(s.reordered[1] > 100 && s.duplicated[1] > 50, "{s:?}");
        assert_eq!(run_n(&p, 3, Dir::Down, 1000).0, a);
    }

    #[test]
    fn reorder_releases_a_held_packet_after_hold() {
        let p = Profile::ReorderDup { reorder: 1.0, dup: 0.0, hold_ms: 50 };
        let mut e = Engine::new(p, 1);
        assert!(e.packet(Dir::Up, vec![1], MS(0)).is_empty(), "held");
        assert!(e.tick(MS(49)).is_empty());
        assert_eq!(sent(&e.tick(MS(50))), vec![(Dir::Up, vec![1], Duration::ZERO)]);
    }

    #[test]
    fn latency_delays_within_bounds_with_jitter() {
        let p = Profile::Latency { min_ms: 300, max_ms: 800 };
        let (a, _) = run_n(&p, 5, Dir::Up, 1000);
        let delays: Vec<Duration> = sent(&a).iter().map(|(_, _, d)| *d).collect();
        assert_eq!(delays.len(), 1000);
        assert!(delays.iter().all(|d| (MS(300)..=MS(800)).contains(d)));
        assert!(delays.iter().any(|d| *d < MS(400)) && delays.iter().any(|d| *d > MS(700)), "jitter spans the range");
        assert_eq!(run_n(&p, 5, Dir::Up, 1000).0, a);
    }

    #[test]
    fn blackout_drops_only_inside_the_window() {
        let p = Profile::Blackout { after_ms: 100, for_ms: 200, every_ms: 0 };
        let mut e = Engine::new(p, 1);
        for t in [0, 99, 300, 5000] {
            assert_eq!(sent(&e.packet(Dir::Up, vec![1], MS(t))).len(), 1, "t={t} passes");
        }
        for t in [100, 200, 299] {
            assert!(e.packet(Dir::Down, vec![1], MS(t)).is_empty(), "t={t} blacked out");
        }
        let rep = Engine::new(Profile::Blackout { after_ms: 100, for_ms: 200, every_ms: 1000 }, 1);
        assert!(rep.in_blackout(MS(1150)) && !rep.in_blackout(MS(1350)), "repeats every second");
    }

    #[test]
    fn replay_reinjects_captured_server_packets_during_blackout() {
        let p = Profile::Replay { after_ms: 100, for_ms: 1000, every_ms: 0, interval_ms: 100 };
        let mut e = Engine::new(p, 1);
        e.packet(Dir::Down, b"old-1".to_vec(), MS(10));
        e.packet(Dir::Down, b"old-2".to_vec(), MS(20));
        e.packet(Dir::Up, b"client".to_vec(), MS(30));
        assert!(e.packet(Dir::Down, b"live".to_vec(), MS(150)).iter().all(|a| !matches!(a, Action::Send { bytes, .. } if bytes == b"live")));
        let mut replayed = Vec::new();
        for t in (200..1100).step_by(10) {
            replayed.extend(sent(&e.tick(MS(t))).into_iter().map(|(d, b, _)| (d, b)));
        }
        assert!(replayed.len() >= 8, "{} replays", replayed.len());
        assert!(replayed.iter().all(|(d, b)| *d == Dir::Down && (b == b"old-1" || b == b"old-2")));
        assert!(sent(&e.tick(MS(1200))).is_empty(), "no replay after the window");
        assert!(!e.captured.iter().any(|b| b == b"client"), "only server packets are captured");
    }

    #[test]
    fn corrupt_flips_a_few_bits_in_some_packets() {
        let p = Profile::Corrupt { up: 0.5, down: 0.5, bits: 3 };
        let mut e = Engine::new(p.clone(), 9);
        let (mut changed, mut same) = (0, 0);
        for i in 0..1000u64 {
            let orig = vec![(i % 251) as u8; 32];
            let out = sent(&e.packet(Dir::Down, orig.clone(), MS(i)));
            assert_eq!(out.len(), 1, "corrupt never drops");
            let diff: u32 = out[0].1.iter().zip(&orig).map(|(a, b)| (a ^ b).count_ones()).sum();
            assert!(diff <= 3);
            if diff > 0 { changed += 1 } else { same += 1 }
        }
        assert!((400..=600).contains(&changed) && same > 0, "changed {changed}");
        assert_eq!(e.stats.corrupted[1], changed);
        let mut e2 = Engine::new(p, 9);
        let mut e3 = Engine::new(Profile::Corrupt { up: 0.5, down: 0.5, bits: 3 }, 9);
        assert_eq!(Profile::parse("corrupt:up=0,down=1").unwrap(), Profile::Corrupt { up: 0.0, down: 1.0, bits: 3 });
        let mut one_way = Engine::new(Profile::parse("corrupt:up=0,down=1,bits=1").unwrap(), 9);
        assert_eq!(sent(&one_way.packet(Dir::Up, vec![0; 8], MS(0)))[0].1, vec![0; 8], "up untouched");
        assert_ne!(sent(&one_way.packet(Dir::Down, vec![0; 8], MS(0)))[0].1, vec![0; 8], "down always flipped");
        assert_eq!(e2.packet(Dir::Up, vec![0; 64], MS(0)), e3.packet(Dir::Up, vec![0; 64], MS(0)));
    }

    #[test]
    fn nat_rebind_rebinds_on_schedule() {
        let mut e = Engine::new(Profile::NatRebind { every_ms: 1000 }, 1);
        assert!(!e.tick(MS(999)).contains(&Action::Rebind));
        assert!(e.tick(MS(1000)).contains(&Action::Rebind));
        assert!(!e.tick(MS(1500)).contains(&Action::Rebind));
        assert!(e.tick(MS(2000)).contains(&Action::Rebind));
        assert_eq!(e.stats.rebinds, 2);
    }
}
