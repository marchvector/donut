//! donut-notifier: runs on the host next to hc. It watches `hc connect` events and, when an agent
//! becomes blocked, pushes straight to APNs (iPhones) and FCM (Android phones) for every phone
//! registered in `~/.config/donut/devices.json` (written by the app over SFTP). No relay of our
//! own: the APNs key and the Firebase service account stay on this machine.

pub mod apns;
pub mod config;
pub mod devices;
pub mod fcm;
pub mod watch;

use apns::{Apns, Outcome};
use fcm::Fcm;
use watch::Alert;

/// Where pushes go: either service may be unconfigured (its phones are then skipped).
pub struct Senders {
    pub apns: Option<Apns>,
    pub fcm: Option<Fcm>,
}

/// Push `alert` to every registered phone; drop the ones their service says are gone. Returns how
/// many accepted it.
pub async fn push(senders: &mut Senders, devices_path: &std::path::Path, alert: &Alert, private: bool) -> usize {
    let mut sent = 0;
    let mut dead = vec![];
    for d in devices::load(devices_path) {
        let out = match (d.platform.as_str(), &mut senders.apns, &mut senders.fcm) {
            ("ios", Some(apns), _) => apns.send(&d.token, &d.env, &apns::payload(alert, &d.route, private), &alert.address).await,
            ("android", _, Some(fcm)) => fcm.send(&d.token, &d.env, &fcm::data(alert, &d.route, private), &alert.address).await,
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
