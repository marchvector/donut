# Push: "an agent needs you"

```
hc events ──► donut-notifier (on the host) ──► APNs ──► phone
                 ▲ reads ~/.config/donut/devices.json (the app writes it over SFTP on connect)
```

No cloud relay: the APNs key stays on the host. A push carries the agent's hc name and why it is
blocked (only "An agent needs you" unless `detail = "detailed"`), plus the id the phone gave this
host when it registered and the terminal address, so a tap opens that agent's chat on the right
host. Terminal titles never reach the lock screen.

## Set up (once per host)

1. developer.apple.com → Keys → **+** → Apple Push Notifications service → download `AuthKey_XXXX.p8`.
2. Install it and the config:
   ```sh
   mkdir -p ~/.config/donut && mv ~/Downloads/AuthKey_*.p8 ~/.config/donut/apns.p8 && chmod 600 ~/.config/donut/apns.p8
   cat > ~/.config/donut/notifier.toml <<'TOML'
   detail = "detailed"          # anything else = private (fixed text only)
   quiet_seconds = 60
   [apns]
   key_path = "/Users/YOU/.config/donut/apns.p8"
   key_id = "XXXXXXXXXX"        # from the key's page
   team_id = "43FWY7NGK9"
   topic = "co.tyev.donut"
   sandbox = true               # Xcode installs; false for TestFlight
   TOML
   ```
3. Build, install, and start it with launchd:
   ```sh
   cargo build --release -p donut-notifier && cp target/release/donut-notifier ~/.local/bin/
   sed "s#HOME_DIR#$HOME#g" notifier/launchd/co.tyev.donut.notifier.plist > ~/Library/LaunchAgents/co.tyev.donut.notifier.plist
   launchctl load -w ~/Library/LaunchAgents/co.tyev.donut.notifier.plist
   ```
4. Open the host in the app once (it registers the phone), then: `donut-notifier --test`.

`donut-notifier --dry-run` watches hc and prints each push it would send (its payload, with the
route `dry-run`), with no config. `notifier/tests/dry_run.rs` runs it against testsshd's `live`
scenario and `notifier/tests/fixtures/push-timeline.json` and checks the exact pushes.
