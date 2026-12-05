//! udp-chaos: a misbehaving UDP relay for mosh tests (dev only; loopback by default).
//! Usage: udp-chaos --upstream 127.0.0.1:60001 [--listen 127.0.0.1:0] [--profile lossy:rate=0.3] [--seed N]
//! Prints `listening <addr>` once ready, then relays until killed.

use udp_chaos::{Profile, Relay, PROFILES};

fn usage(msg: &str) -> ! {
    eprintln!("udp-chaos: {msg}\nusage: udp-chaos --upstream HOST:PORT [--listen HOST:PORT] [--profile NAME[:k=v,...]] [--seed N]\nprofiles: {}", PROFILES.join(", "));
    std::process::exit(2)
}

#[tokio::main]
async fn main() {
    let (mut listen, mut upstream, mut profile, mut seed) = ("127.0.0.1:0".to_string(), None, Profile::Clean, 1u64);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| usage(&format!("{a} needs a value")));
        match a.as_str() {
            "--listen" => listen = val(),
            "--upstream" => upstream = Some(val()),
            "--profile" => profile = Profile::parse(&val()).unwrap_or_else(|e| usage(&e)),
            "--seed" => seed = val().parse().unwrap_or_else(|_| usage("--seed needs a number")),
            "-h" | "--help" => usage("help"),
            _ => usage(&format!("unknown argument {a}")),
        }
    }
    let upstream = upstream.unwrap_or_else(|| usage("--upstream is required"));
    let listen = listen.parse().unwrap_or_else(|_| usage("bad --listen"));
    let upstream = upstream.parse().unwrap_or_else(|_| usage("bad --upstream"));
    let relay = Relay::start(listen, upstream, profile.clone(), seed).await.unwrap_or_else(|e| usage(&e.to_string()));
    println!("listening {} profile {profile} seed {seed}", relay.addr());
    relay.run_forever().await
}
