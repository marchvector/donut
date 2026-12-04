//! The relay on real loopback sockets: a UDP echo server behind it, a client in front.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use udp_chaos::{Profile, Relay};

/// An echo server; returns its address and the source ports it has seen.
async fn echo() -> (SocketAddr, Arc<Mutex<BTreeSet<u16>>>) {
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = s.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(BTreeSet::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65536];
        while let Ok((n, from)) = s.recv_from(&mut buf).await {
            seen2.lock().unwrap().insert(from.port());
            let _ = s.send_to(&buf[..n], from).await;
        }
    });
    (addr, seen)
}

async fn setup(p: &str, seed: u64) -> (Relay, UdpSocket, Arc<Mutex<BTreeSet<u16>>>) {
    let (up, seen) = echo().await;
    let relay = Relay::start("127.0.0.1:0".parse().unwrap(), up, Profile::parse(p).unwrap(), seed).await.unwrap();
    let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    c.connect(relay.addr()).await.unwrap();
    (relay, c, seen)
}

/// Send `msg` and collect everything that comes back within `wait`.
async fn ping(c: &UdpSocket, msg: &[u8], wait: Duration) -> Vec<Vec<u8>> {
    c.send(msg).await.unwrap();
    collect(c, wait).await
}

async fn collect(c: &UdpSocket, wait: Duration) -> Vec<Vec<u8>> {
    let mut got = Vec::new();
    let end = tokio::time::Instant::now() + wait;
    let mut buf = vec![0u8; 65536];
    while let Ok(Ok(n)) = tokio::time::timeout_at(end, c.recv(&mut buf)).await {
        got.push(buf[..n].to_vec());
    }
    got
}

#[tokio::test]
async fn clean_round_trips() {
    let (_r, c, _) = setup("clean", 1).await;
    assert_eq!(ping(&c, b"hi", Duration::from_millis(200)).await, vec![b"hi".to_vec()]);
}

/// Each ping is answered or lost; the pattern of losses is fixed by the seed.
async fn loss_pattern(seed: u64) -> Vec<bool> {
    let (_r, c, _) = setup("lossy:rate=0.4", seed).await;
    let mut v = Vec::new();
    for i in 0..60u32 {
        v.push(!ping(&c, &i.to_be_bytes(), Duration::from_millis(30)).await.is_empty());
    }
    v
}

#[tokio::test]
async fn lossy_loses_and_the_seed_fixes_which() {
    let a = loss_pattern(11).await;
    let lost = a.iter().filter(|ok| !**ok).count();
    // A round trip survives with p = 0.6 * 0.6 = 0.36.
    assert!((20..=55).contains(&lost), "lost {lost} of 60");
    assert_eq!(loss_pattern(11).await, a, "same seed, same losses");
    assert_ne!(loss_pattern(12).await, a);
}

#[tokio::test]
async fn reorder_dup_duplicates_on_the_wire() {
    let (r, c, _) = setup("reorder-dup:reorder=0,dup=0.5", 4).await;
    let mut total = 0;
    for i in 0..40u32 {
        total += ping(&c, &i.to_be_bytes(), Duration::from_millis(30)).await.len();
    }
    assert!(total > 50, "{total} replies to 40 pings");
    assert!(r.stats().duplicated.iter().sum::<u64>() > 10);
}

#[tokio::test]
async fn reorder_swaps_packets_on_the_wire() {
    let (_r, c, _) = setup("reorder-dup:reorder=0.5,dup=0,hold=500", 2).await;
    for i in 0..40u32 {
        c.send(&i.to_be_bytes()).await.unwrap();
    }
    let got: Vec<u32> = collect(&c, Duration::from_millis(1200)).await.iter().map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).collect();
    let mut sorted = got.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, (0..40).collect::<Vec<_>>(), "nothing lost: {got:?}");
    assert!(got.windows(2).any(|w| w[1] < w[0]), "some out of order: {got:?}");
}

#[tokio::test]
async fn latency_delays_the_round_trip() {
    let (_r, c, _) = setup("latency:min=150,max=250", 1).await;
    let t = Instant::now();
    let got = ping(&c, b"x", Duration::from_millis(1500)).await;
    let rtt = t.elapsed();
    assert_eq!(got.len(), 1);
    // Both legs are delayed: at least 2 x 150 ms.
    assert!(rtt >= Duration::from_millis(300), "rtt {rtt:?}");
}

#[tokio::test]
async fn blackout_goes_dark_then_recovers() {
    // The window is 1-3 s after the relay started; each ping sits 500 ms clear of its edges,
    // timed from just after the start (so never earlier than the relay's own clock).
    let (_r, c, _) = setup("blackout:after=1000,for=2000", 1).await;
    let t0 = tokio::time::Instant::now();
    assert_eq!(ping(&c, b"before", Duration::from_millis(400)).await.len(), 1);
    assert!(t0.elapsed() < Duration::from_millis(1000), "'before' took until {:?}, into the window", t0.elapsed());
    tokio::time::sleep_until(t0 + Duration::from_millis(1500)).await;
    assert!(ping(&c, b"during", Duration::from_millis(500)).await.is_empty());
    assert!(t0.elapsed() < Duration::from_millis(3000), "'during' ran until {:?}, past the window", t0.elapsed());
    tokio::time::sleep_until(t0 + Duration::from_millis(3500)).await;
    assert_eq!(ping(&c, b"after", Duration::from_millis(1000)).await, vec![b"after".to_vec()]);
}

#[tokio::test]
async fn replay_resends_old_server_packets_during_blackout() {
    let (r, c, _) = setup("replay:after=300,for=600,interval=50", 1).await;
    assert_eq!(ping(&c, b"old", Duration::from_millis(100)).await.len(), 1);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let got = ping(&c, b"new", Duration::from_millis(500)).await;
    assert!(got.len() >= 3, "replays: {got:?}");
    assert!(got.iter().all(|b| b == b"old"), "only the captured packet comes back: {got:?}");
    assert!(r.stats().replayed >= 3);
}

#[tokio::test]
async fn corrupt_flips_bits_but_forwards() {
    let (r, c, _) = setup("corrupt:rate=1,bits=2", 5).await;
    let msg = vec![0u8; 64];
    let got = ping(&c, &msg, Duration::from_millis(200)).await;
    assert_eq!(got.len(), 1);
    let flipped: u32 = got[0].iter().map(|b| b.count_ones()).sum();
    // Corrupted on the way up and again on the way down: 2..=4 bits, unless flips cancel.
    assert!((1..=4).contains(&flipped), "flipped {flipped}");
    assert_eq!(r.stats().corrupted, [1, 1]);
}

#[tokio::test]
async fn nat_rebind_moves_the_source_port() {
    let (r, c, seen) = setup("nat-rebind:every=200", 1).await;
    for i in 0..8u32 {
        assert_eq!(ping(&c, &i.to_be_bytes(), Duration::from_millis(100)).await.len(), 1, "answered after rebind");
    }
    let ports = seen.lock().unwrap().clone();
    assert!(ports.len() >= 3, "server saw ports {ports:?}");
    let ours: BTreeSet<u16> = r.source_ports().into_iter().collect();
    assert!(ports.is_subset(&ours), "server saw {ports:?}, relay used {ours:?}");
}
