# App Store privacy ("nutrition labels") draft

Draft answers for App Store Connect → App Privacy, from reading the code on this branch.
Re-check before each submission: a new SDK or endpoint changes the answers.

## Proposed answer: one data type, for push

Apple counts data as **collected** when it is sent off the device in a way the developer (or a
third-party partner of the developer) can access. donut has no account system, analytics or ads
SDK. Almost everything that leaves the phone goes to servers the user runs themselves, or to
Apple's own OS services. The one exception is push: store builds push through the publisher's
**hosted relay** (`relay/`), so the phone's APNs device token reaches a server the developer
runs. The app itself never talks to the relay; the user's host registers the token there
(`docs/PUSH.md`), but the token still ends up with the developer, so declare it:

| App Store Connect | Answer |
|---|---|
| Data type | **Identifiers → Device ID** (the APNs device token) (**verify** Apple still treats push tokens as Device ID) |
| Purpose | **App Functionality** |
| Linked to the user's identity? | **No**: the relay keeps the token under a random route id and a key fingerprint, with no account, name, email or IP address |
| Used for tracking? | **No** |

Not declared, with reasoning: the blocked-agent count and terminal address the relay forwards in
each push are not stored and carry no user content; the notification text is fixed by the relay.
If the push model changes (direct mode only, or no push), go back to "Data Not Collected".

## What the code does with data

| Data | Where it goes | Counts as collected? | Code |
|---|---|---|---|
| SSH private key | Generated on the device; Secure Enclave P-256 where available, software key in the Keychain otherwise. Signing happens on the native side; the key never enters the Rust core and is never exported. | No (never leaves the device) | `ios/Donut/Core/DeviceKey.swift` |
| SSH public key | Shown to the user to add to `authorized_keys` on their host. | No | same |
| Host list (names, addresses, ports, users, pinned host keys) | `UserDefaults` / Keychain on the device. | No | `ios/Donut/Hosts/HostStore.swift` |
| Terminal I/O, files, agent transcripts, spend figures | Only between the phone and the user's own host, over SSH, mosh (AES-128-OCB3) or SFTP. | No (user's own server; developer has no access) | `core/donut-ssh`, `core/donut-mosh`, `core/donut-sftp` |
| Push token (APNs), device name, platform, build env | Written to the user's host over SFTP (`~/.config/donut/devices.json`). In relay mode (store builds) the host's notifier registers the **token, platform, env and route id** (not the device name) with the publisher's relay, which stores them until APNs reports the token dead or the host unregisters it, and forwards pushes to APNs. | **Yes: Device ID, App Functionality, not linked, no tracking** (relay mode). No in direct mode. | `ios/Donut/Agents/HubController.swift` (`registerDevice`), `notifier/src/relay.rs`, `relay/`, `docs/PUSH.md` |
| Microphone audio (dictation, voice mode) | Apple's Speech framework. On-device when `supportsOnDeviceRecognition`; otherwise Apple's servers. The text goes into the terminal or compose field. | Not by the developer. See open question 1. | `ios/Donut/Compose/Dictation.swift` |
| Text-to-speech (voice mode) | `AVSpeechSynthesizer`, on the device. | No | `ios/Donut/Agents/Speaker.swift` |
| Camera (enrolment QR) | Frames processed on the device to read the host-key QR. Nothing stored or sent. | No | `ios/Donut/Hosts/QRScanner.swift` |
| Face ID | `LocalAuthentication`; the app only gets pass/fail. | No | `ios/Donut/Core/AppLock.swift` |
| Clipboard | Only on user copy/paste. | No | |

Checked and **not present**: analytics, crash reporting, advertising, attribution or tracking SDKs
(no Firebase on iOS, no Sentry/Crashlytics/Mixpanel etc.); `URLSession` calls to any
developer-run endpoint from the app (the relay is reached only by the user's host); IDFA / App
Tracking Transparency; iCloud or CloudKit sync.
Third-party code is Rust crates (russh, alacritty_terminal, aes/ocb3, tokio, uniffi) compiled
into the app; none of them phone home.

Tracking: **No.** donut does not link data with third-party data or share it with data brokers.

## Open questions for the user

1. **Speech recognition fallback.** When on-device recognition is unavailable, audio goes to
   Apple. Apple-provided OS services are generally not declared as developer collection, but
   confirm against Apple's current App Privacy guidance. If declaring, it would be
   "Audio Data → App Functionality, not linked, not tracking". Alternative: force
   `requiresOnDeviceRecognition = true` and drop dictation on devices without it (a code change).
2. **Push in store builds: decided, hosted relay.** Declared above. The relay is run by the
   publisher on Cloudflare Workers and forwards to Apple (APNs); Cloudflare and Apple act as
   service providers. Re-check this page if the relay ever stores more than the token mapping.
3. **Privacy policy URL** is required (`store/listing/ios/en-US/privacy_url.txt` is a TODO) and
   must now cover the relay; see `store/README.md` for what it must say.

## Related: privacy manifest (code, not App Store Connect)

`ios/Donut/PrivacyInfo.xcprivacy` (a resource of the Donut target in `ios/project.yml`) declares
`NSPrivacyTracking = false`, no tracking domains, no collected data types, and these
required-reason APIs:

| Category | Reason | Why |
|---|---|---|
| `NSPrivacyAccessedAPICategoryUserDefaults` | `CA92.1` | Settings and the host list, read and written only by the app (`@AppStorage`, `UserDefaults.standard`) |
| `NSPrivacyAccessedAPICategorySystemBootTime` | `35F9.1` | Elapsed-time measurement inside the app (Rust `Instant`, tokio timers) |
| `NSPrivacyAccessedAPICategoryFileTimestamp` | `C617.1` | `stat`/`fstat`/`lstat` from the Rust core and std on files in the app's own container |

Disk-space symbols (`fstatfs`, `fstatvfs`) appear in the Rust static library only as unused
`rustix` wrappers; re-check a Release archive before each submission (`store/README.md`). If the
privacy-label answer above changes, `NSPrivacyCollectedDataTypes` must change with it.
