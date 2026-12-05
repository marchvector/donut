# Google Play Data safety draft

Draft answers for Play Console → App content → Data safety, from reading the code on this branch.
Play's definitions differ from Apple's: data sent off the device by an **SDK in the app**
(including Google SDKs) counts as collected, even if the developer never sees it. Data sent only
to a server the **user** controls is generally not "collected" by the developer, but confirm
against Play's current guidance.

## What the Android code does

| Data | Where it goes | Code |
|---|---|---|
| SSH private key | Android Keystore (StrongBox when present), P-256, never exported. | `android/.../KeystoreSigner.kt` |
| Hosts, pins, settings | App storage on the device. Excluded from cloud backup and device transfer (`allowBackup=false`, `data_extraction_rules.xml`). | `HostStore.kt`, `res/xml/data_extraction_rules.xml` |
| Terminal I/O, files, transcripts, shared text and images | Only to the user's own host over SSH, mosh or SFTP. Shared images go to a temp folder on that host. | `ShareActivity.kt`, `core/` |
| FCM token, device label, build env, route id | Written to the user's host (`devices.json`) for the donut notifier there. In relay mode (store builds) that notifier registers the **token, env and route id** (not the label) with the publisher's push relay, which keeps them until FCM reports the token `UNREGISTERED` or the host unregisters the phone, and forwards pushes to FCM. | `HubController.kt` (`registerDevice`), `notifier/src/relay.rs`, `relay/`, `docs/PUSH.md` |
| Firebase Cloud Messaging SDK | **Only in builds with `google-services.json`** (`src/fcm`; `src/nofcm` is a no-op). The SDK itself talks to Google (Firebase installation ID, FCM token). | `app/build.gradle.kts`, `FcmBridge.kt` |
| Google code scanner (`play-services-code-scanner`) | Scans the enrolment QR in Google Play services' own UI; the app gets the decoded text. The app holds no CAMERA permission. Google's ML Kit / Play services may send diagnostics to Google. | `app/build.gradle.kts` |
| Speech | **On-device only**: `SpeechRecognizer.createOnDeviceSpeechRecognizer` (Android 12+, `RECORD_AUDIO` asked for on first use). Phones without on-device recognition for the language (and every phone below Android 12) get a crossed-out mic that says why; there is no fallback to the system's speech app or a network recognizer. No audio leaves the device. | `OnDeviceDictation.kt` |
| Text-to-speech | System `TextToSpeech` engine. | `VoiceScreen.kt` |
| Biometrics | `androidx.biometric`; pass/fail only. | `AppLock.kt` |

Not present: analytics, crash reporting, ads, attribution SDKs; location; contacts. The app
talks to no developer-run server itself; the push relay is reached only by the user's host.

## Proposed form answers

| Question | Draft answer |
|---|---|
| Does your app collect or share any of the required user data types? | **Yes** if the store build includes FCM or the code scanner (it does today); **No** only for a build with neither. See below. |
| Is all of the user data collected by your app encrypted in transit? | **Yes** (SSH/mosh/SFTP to hosts; Google SDKs use TLS). |
| Do you provide a way for users to request that their data is deleted? | The developer holds only the push mapping on the relay. It goes away by itself when the app is uninstalled (FCM answers `UNREGISTERED` on the next push) or when the phone is removed from the host's `devices.json`; the privacy policy should also offer deletion on request (by notifier id). No accounts, so the account-deletion requirement shouldn't apply; confirm wording in Play Console. |

### Data types (if Yes)

| Data type | Collected | Shared | Purpose | Optional? | Source |
|---|---|---|---|---|---|
| Device or other IDs | Yes | No | App functionality (push) | Required for push; push itself is optional | FCM SDK, and the publisher's push relay (FCM token stored as (notifier id, route id) → token; not linked to an identity) |
| App info and performance → Diagnostics | Yes (verify) | No | Analytics by Google for the SDK's own service | Not user-controllable | ML Kit code scanner, per Google's SDK disclosure |

Not declared, with reasoning to confirm:
- **Audio / voice recordings**: not collected. The microphone is used for dictation, recognised
  on the device; no audio is stored or leaves the phone ("processed ephemerally on device" is not
  a Data safety category: on-device-only processing is not collection).
- **Files and docs, Messages, Photos**: go only to the user's own server over SSH.
- **Personal info (name, email)**: none; no accounts.

"Shared" stays **No**: Google acting as the SDK provider for FCM and the code scanner, and
Cloudflare hosting the relay, are service providers, which Play excludes from "sharing". Check Google's published Data safety guidance for
`firebase-messaging` and `play-services-code-scanner` at submission time; both pages list what the
SDK collects, and this draft follows them only from memory.

## Open questions for the user

1. **FCM in the store build: decided, hosted relay.** Push needs a Firebase project (to-do
   #2920); its service account lives only in the relay's Worker secrets (`relay/README.md`).
   The FCM token is declared above as collected by the developer through the relay.
2. **Code scanner diagnostics**: confirm Google's current disclosure for the code scanner and
   whether ML Kit's diagnostics need declaring.
3. **Privacy policy URL** is required by Play for every app, and must cover the relay. TODO,
   same page as iOS (`store/README.md`).
