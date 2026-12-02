//! Clean-room mosh client (State Synchronization Protocol over UDP), written from the protocol
//! (AES-128-OCB3 datagrams, zlib'd protobuf instructions) — no code from the GPL C++ mosh.
//!
//! Bootstrap is SSH: run [`server_command`] with `donut-ssh`'s exec, parse the reply with
//! [`parse_connect`], then [`MoshClient::connect`] to the same host on the printed UDP port.
//! The client is transport only: host diffs come out as [`wire::HostEvent`]s that the caller
//! feeds into its terminal emulator in order.

mod client;
pub mod crypto;
mod proto;
pub mod wire;

pub use client::{MoshClient, MoshError, MoshEvent};
pub use wire::HostEvent;

/// Command to start a server over SSH. `command` runs instead of the login shell (e.g. `hc`).
pub fn server_command(command: Option<&str>) -> String {
    // -s: bind to the address the SSH connection came in on; UTF-8 locale is required.
    // The exec runs under the user's shell without a profile: Homebrew's bin isn't on PATH.
    let mut c = String::from(
        r#"PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH" mosh-server new -s -c 256 -l LANG=en_US.UTF-8 -l LC_ALL=en_US.UTF-8"#,
    );
    if let Some(cmd) = command {
        c.push_str(" -- /bin/sh -c ");
        c.push_str(&shell_quote(cmd));
    }
    c
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[derive(Debug, PartialEq)]
pub struct ConnectInfo {
    pub port: u16,
    pub key: String,
}

/// Find `MOSH CONNECT <port> <key>` in mosh-server's output.
pub fn parse_connect(output: &str) -> Option<ConnectInfo> {
    output.lines().find_map(|l| {
        let mut it = l.trim().strip_prefix("MOSH CONNECT ")?.split_whitespace();
        let port = it.next()?.parse().ok()?;
        let key = it.next()?.to_string();
        (key.len() == 22).then_some(ConnectInfo { port, key })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_connect_line() {
        let out = "\r\nMOSH CONNECT 60001 AAECAwQFBgcICQoLDA0ODw\r\n\nmosh-server (mosh 1.4.0)\n";
        assert_eq!(parse_connect(out), Some(ConnectInfo { port: 60001, key: "AAECAwQFBgcICQoLDA0ODw".into() }));
        assert_eq!(parse_connect("nope"), None);
    }

    #[test]
    fn quotes_command() {
        assert!(server_command(Some("hc attach 'x'")).ends_with(r#"-- /bin/sh -c 'hc attach '\''x'\'''"#));
    }
}
