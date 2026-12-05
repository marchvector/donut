//! donut-notifier: runs on the host next to hc. It watches `hc connect` events and, when an agent
//! becomes blocked, pushes to every phone registered in `~/.config/donut/devices.json` (written by
//! the app over SFTP). Two modes:
//! - **relay** (`[relay]`, store builds): through the publisher's hosted relay, which holds the
//!   APNs key and Firebase service account; the notifier sends counts and ids only ([`relay`]).
//! - **direct** (`[apns]` / `[fcm]`, self-publishers): straight to APNs and FCM with the user's
//!   own key and service account, which stay on this machine.

pub mod apns;
pub mod config;
pub mod devices;
pub mod fcm;
pub mod relay;
pub mod watch;

use apns::{Apns, Outcome};
use fcm::Fcm;
use watch::Alert;

/// Where pushes go. With a relay, every phone goes through it; otherwise either direct service
/// may be unconfigured (its phones are then skipped).
pub struct Senders {
    pub relay: Option<relay::Relay>,
    pub apns: Option<Apns>,
    pub fcm: Option<Fcm>,
}

/// Push `alert` to every registered phone; drop the ones their service says are gone. Returns how
/// many accepted it.
pub async fn push(senders: &mut Senders, devices_path: &std::path::Path, alert: &Alert, private: bool) -> usize {
    let mut sent = 0;
    let mut dead = vec![];
    let devices = devices::load(devices_path);
    if let Some(relay) = &mut senders.relay {
        // Register new phones and drop departed ones before pushing; a failure here is logged and
        // the push still tries (an unknown route is re-registered on the spot).
        if let Err(e) = relay.sync(&devices).await {
            eprintln!("donut-notifier: relay sync: {e}");
        }
    }
    for d in devices {
        let out = match (d.platform.as_str(), &mut senders.relay, &mut senders.apns, &mut senders.fcm) {
            ("ios" | "android", Some(relay), _, _) => relay.send(&d, alert).await,
            ("ios", None, Some(apns), _) => apns.send(&d.token, &d.env, &apns::payload(alert, &d.route, private), &alert.address).await,
            ("android", None, _, Some(fcm)) => fcm.send(&d.token, &d.env, &fcm::data(alert, &d.route, private), &alert.address).await,
            _ => continue,
        };
        match out {
            Outcome::Sent => sent += 1,
            Outcome::Unregistered => dead.push(d.token),
            Outcome::Failed(why) => {
                let label: String = d.label.chars().filter(|c| !c.is_control()).take(60).collect();
                eprintln!("donut-notifier: push to {label} ({}) failed: {why}", d.platform)
            }
        }
    }
    if let Err(e) = devices::remove(devices_path, &dead) {
        eprintln!("donut-notifier: couldn't prune dead tokens: {e}");
    }
    sent
}
