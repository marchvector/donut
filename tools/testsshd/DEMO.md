# The App Review demo host

App Review (and Play's "App access") needs a server a reviewer can reach with a key their phone
just made. `donut-testsshd --demo` is that server: the fictional Quillfern data of the `store`
scenario (the same data as the store screenshots), served over real SSH, mosh and SFTP, with
everything a stranger could misuse turned off. `store/compliance/review-notes.md` has the steps
the reviewer follows.

## What `--demo` allows and refuses

| | Allowed | Refused |
|---|---|---|
| Login | user `demo` (`--demo-user`), any public key | every other user name; passwords (never offered) |
| Commands | only the app's own: `hc connect` (the fake hc), the git branch lookup, the diff of a scenario repo file, `mosh-server new` as the app sends it, `hc attach <address>` | anything else: "command not found", exit 127, nothing runs |
| Terminal | the scenario's mosh "shell": a banner, then `cat` (typing echoes, nothing runs) | a real shell |
| SFTP | read, write, rename and delete inside the sandbox | any path outside it (`..`, absolute paths, symlinks that lead out, dangling links), anything inside a `.git` folder, making symlinks or hard links, `@openssh.com` extensions other than posix-rename, statvfs, fsync and limits |
| Port forwards | only targets given with `--demo-forward 127.0.0.1:PORT` (none by default) | every other host and port; remote forwards, agent and X11 forwarding |
| Network | `--bind 0.0.0.0` (only `--demo` may bind beyond loopback) | |

Limits (defaults; change one with `--demo-limit KEY=VALUE`):

| Key | Default | What |
|---|---|---|
| `max_conns` | 32 | connections open at once |
| `max_conns_per_ip` | 6 | connections open at once from one address |
| `conns_per_ip_per_min` | 20 | new connections per address per minute (refused attempts count) |
| `max_channels` | 64 | channels one connection may open |
| `max_mosh` | 8 | mosh sessions at once |
| `mosh_ports` | `60001:60008` | mosh-server's UDP ports (one per session) |
| `login_timeout` | 20 s | to finish the handshake and log in |
| `idle_timeout` | 15 min | a connection that went silent; the host also sends keepalives every 30 s and drops a client that misses 3, so a live app keeps its connection until `max_session` |
| `max_session` | 2 h | a connection's whole life |
| `mosh_idle` | 10 min | a mosh session whose client went away |
| `max_line` | 64 KiB | the longest line the fake hc keeps |
| `max_sftp_packet` | 257 KiB | the largest SFTP packet |

`--demo` also refuses to start without `--host-key PATH` (the default host key's private half is
in this public repository) or `--sandbox DIR`, and with any test-only flag (`--reject-keys`,
`--drop-after`, `--mosh-chaos`, `--handshake-delay`, `--captive`, `--timeline-speed`).

The sandbox is wiped and filled from the scenario at every start, so a restart resets whatever a
reviewer changed. The checks are in `src/demo.rs` (unit tests) and `tests/demo.rs` (a real demo
host, refused commands, SFTP escapes, links, forwards, connection and channel limits, flags).

The container adds a second fence: a read-only image, a non-root user, no Linux capabilities,
no privilege gain, a 64 MB tmpfs sandbox and memory, CPU, process and file limits
(`compose.demo.yaml`).

## Deploy (for the publisher)

Any small Linux VPS with Docker works (1 vCPU and 512 MB is plenty). Steps:

1. Create the VPS with a public IPv4 address (and IPv6 if you like) and point a DNS name at it,
   e.g. `demo.<your-domain>`. Move the VPS's own SSH to another port (or to a VPN), since the
   demo takes port 22.
2. Open the firewall: TCP 22 and UDP 60001-60008 inbound; nothing else. If you can, block
   outbound traffic from the container too (`DOCKER-USER` chain or the provider's firewall):
   the demo needs none.
3. Get the repository onto the VPS and start it from the repository root:

   ```
   docker compose -f tools/testsshd/compose.demo.yaml up -d --build
   docker compose -f tools/testsshd/compose.demo.yaml logs demo | grep ' pin \|^pin '
   ```

   The `pin SHA256:…` line is the host-key fingerprint. Put it, the DNS name and the port into
   `store/compliance/review-notes.md` (the `TODO`s) and into App Store Connect / Play Console.
   The key is kept in the `hostkey` volume, so the fingerprint survives restarts and rebuilds;
   `docker compose down -v` deletes it (and changes the fingerprint).
4. Reset it nightly, so one reviewer's edits never reach the next:

   ```
   # crontab -e on the VPS
   15 4 * * * cd /path/to/donut && docker compose -f tools/testsshd/compose.demo.yaml restart demo
   ```

5. Check it from your own phone: add the host by hand (user `demo`), compare the fingerprint,
   and walk the review notes' steps. Keep it running for the whole review and for each later
   update's review.

Without Docker: build `cargo build --release -p donut-testsshd` on the VPS, install
`openssh-sftp-server`, `mosh`, `git` and a `en_US.UTF-8` locale, and run the same command as
the Dockerfile's `ENTRYPOINT` as an unprivileged user (a systemd unit with `DynamicUser=yes`,
`ProtectSystem=strict`, `PrivateTmp=yes`, `MemoryMax=256M` and `Restart=always` gives most of the
container's fences).

Fly.io and similar: SSH works (a TCP service on port 22), but their UDP needs mosh-server to
bind to a provider-specific address that testsshd doesn't support, so mosh would fail there; the
reviewer would have to turn "Use mosh" off for the host. A plain VPS avoids that.

## Not covered

- Push notifications during review: the notifier isn't in the container. If review should see
  a push, run `donut-notifier` in relay mode beside it (docs/PUSH.md).
- The demo shares one timeline between everyone connected: two reviewers at once see the same
  agents change.
