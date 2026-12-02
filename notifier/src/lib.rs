//! donut-notifier: runs on the host next to hc. It watches `hc connect` events and, when an agent
//! becomes blocked, pushes straight to APNs for every phone registered in
//! `~/.config/donut/devices.json` (written by the app over SFTP). No cloud relay: the APNs key
//! stays on this machine.

pub mod apns;
pub mod config;
pub mod devices;
pub mod watch;
