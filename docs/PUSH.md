# Push: "an agent needs you"

```
hc events ──► donut-notifier (on the host) ──► APNs ──► iPhone
                 │                         └─► FCM ───► Android phone
                 ▲ reads ~/.config/donut/devices.json (the app writes it over SFTP on connect)
```

No relay of our own: the APNs key and the Firebase service account stay on the host. A push carries the agent's hc name and why it is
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
   topic = "com.marchvector.donut"
   sandbox = true               # Xcode installs; false for TestFlight
   TOML
   ```
3. Build, install, and start it with launchd:
   ```sh
   cargo build --release -p donut-notifier && cp target/release/donut-notifier ~/.local/bin/
   sed "s#HOME_DIR#$HOME#g" notifier/launchd/com.marchvector.donut.notifier.plist > ~/Library/LaunchAgents/com.marchvector.donut.notifier.plist
   launchctl load -w ~/Library/LaunchAgents/com.marchvector.donut.notifier.plist
   ```
4. Open the host in the app once (it registers the phone), then: `donut-notifier --test`.

## Android (FCM)

The Android app registers its FCM token through the same `register_device` call (platform
`android`, env `debug` or `release` by build, and the id the app gave the host as the route).
donut-notifier sends Android phones a **data-only** FCM HTTP v1 message (`title`, `body`, `badge`,
`route`, `address`); the app draws the notification itself (`Push.kt`), so it looks and taps the
same in front or in the background, and a tap opens the agent's chat only for a saved, pinned host
whose id is the route, at a valid address. Only FCM's `UNREGISTERED` removes a phone from
devices.json; every other error (wrong project, bad request, outage) is logged and kept.

Firebase is optional at build time: without `android/app/google-services.json` the app builds,
runs and tests as before (`src/nofcm`'s FcmBridge does nothing and the FCM service is disabled), it
just never registers for push. To turn it on, once the Firebase project exists (to-do #2920):

1. Firebase console → the project → Add app → Android, package `com.marchvector.donut`; download
   `google-services.json` into `android/app/` (git-ignored). `./gradlew assembleDebug` now applies
   the google-services plugin, adds `firebase-messaging` and builds `src/fcm`. On Android 13+ the
   app asks for notification permission at launch.
2. Project settings → Service accounts → Generate new private key; on each host:
   ```sh
   mv ~/Downloads/<project>-*.json ~/.config/donut/fcm.json && chmod 600 ~/.config/donut/fcm.json
   cat >> ~/.config/donut/notifier.toml <<'TOML'
   [fcm]
   service_account = "/Users/YOU/.config/donut/fcm.json"
   # Optional: debug builds tied to another Firebase project use its key.
   # [fcm.env]
   # debug = "/Users/YOU/.config/donut/fcm-dev.json"
   TOML
   ```
   `[apns]` and `[fcm]` are each optional; at least one is needed. Restart the notifier
   (`launchctl kickstart -k gui/$(id -u)/com.marchvector.donut.notifier`).
3. Open the host in the Android app once, then `donut-notifier --test`.

`donut-notifier --dry-run` watches hc and prints each push it would send (its APNs payload, with
the route `dry-run`), with no config. `notifier/tests/dry_run.rs` runs it against testsshd's `live`
scenario and `notifier/tests/fixtures/push-timeline.json` and checks the exact pushes;
`notifier/tests/fcm.rs` checks the FCM sender against a fake Google, and the Android app's half is
`PushUITests` (docs/TESTING.md).
