# Push: "an agent needs you"

Two ways to deliver a push. Both start the same way: the app writes this phone's push token to
the host's `~/.config/donut/devices.json` over SFTP when it connects, and `donut-notifier` on the
host watches hc and decides when to push.

```
relay mode (store builds):
hc events ──► donut-notifier ──signed {route, badge, address}──► relay (publisher) ──► APNs / FCM ──► phone
                 ▲ devices.json (the app writes it over SFTP on connect)

direct mode (self-publishers):
hc events ──► donut-notifier ──► APNs (your .p8 key) ──► iPhone
                             └─► FCM (your service account) ──► Android phone
```

| | Relay mode | Direct mode |
|---|---|---|
| For | Store builds (App Store, Google Play) | Building and signing donut yourself |
| Keys on the host | None: one Ed25519 key the notifier makes itself (`relay.key`) | Your APNs `.p8` and/or Firebase service account |
| Lock-screen text | Always fixed: "An agent needs you" | Fixed, or the agent's name and why (`detail = "detailed"`) |
| What leaves the host | Route id, blocked count, hc terminal address, and each phone's push token (to register it) | Everything goes straight to Apple / Google |
| Config | `[relay] url = ...` | `[apns]` and/or `[fcm]` |

Either way a push carries the id the phone gave this host when it registered (the route) and
the terminal address, so a tap opens that agent's chat on the right host. Terminal titles and
screen contents never reach the lock screen.

## Relay mode (store builds)

The publisher runs the relay (`relay/`: a Cloudflare Worker, or the same code as a Node server when APNs needs real HTTP/2); it holds the APNs key and the
Firebase service account. Set up once per host:

1. Install the notifier (step 3 of direct mode below), then:
   ```sh
   mkdir -p ~/.config/donut && cat > ~/.config/donut/notifier.toml <<'TOML'
   quiet_seconds = 60
   [relay]
   url = "https://TODO-relay-url"   # the publisher's relay (relay/README.md, deploy step 6)
   TOML
   ```
2. Start it. On first start it makes `~/.config/donut/relay.key` (0600), enrols its public key
   with the relay, and logs its notifier id. Nothing to copy anywhere: the relay derives the id
   from the key.
3. Open the host in the app once (it writes the phone into `devices.json`), then
   `donut-notifier --test`.

What happens on each push: the notifier compares `devices.json` with what it registered last
(`relay-routes.json`), registers new or changed phones with the relay as (notifier id, route) →
token, unregisters phones that left, then asks the relay to push `{route, badge, address}` to
each phone. The relay fills in the fixed text. If APNs or FCM says a token is dead, the relay
deletes its mapping and answers 410, and the notifier drops the phone from `devices.json`, as in
direct mode. If the relay forgot a route or the notifier (storage reset, KV lag), the notifier
registers again and retries once.

`detail = "detailed"` has no effect in relay mode: names would have to pass through the
publisher's relay, so the notifier never sends them. Every request is signed with `relay.key`;
deleting that file makes the notifier enrol as a new notifier on its next start.

### Why the app doesn't talk to the relay

Today's path already gets every phone's token onto the host (`register_device` in
`core/donut-ffi/src/hub.rs`, called by `HubController` on iOS and Android on connect). Reusing it
means:
- **no app change**: the same build works in relay and direct mode, decided per host;
- the relay only accepts tokens from a notifier that holds a key, and a notifier can only push
  to routes it registered itself; a token is only known to hosts the phone has connected to;
- the app gains no new network endpoint, and the app's privacy answers stay "talks only to the
  user's own servers"; the publisher's relay sees the token because the user's host registers it.

The cost: a phone only reaches the relay once its host's notifier runs a sync (at its next push),
and removing a phone from a host still means editing `devices.json` (as today).

## Direct mode (self-publishers)

No relay: the APNs key and the Firebase service account stay on the host. A push carries the
agent's hc name and why it is blocked (only "An agent needs you" unless `detail = "detailed"`).

### Set up (once per host)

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

### Android (FCM)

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
`notifier/tests/fcm.rs` checks the FCM sender against a fake Google, `notifier/tests/relay.rs`
checks relay mode against a fake relay, `relay/test/` checks the relay itself (`npm test`), and
the Android app's half is `PushUITests` (docs/TESTING.md).
