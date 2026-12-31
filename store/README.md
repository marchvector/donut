# Store listings and compliance drafts

Drafts for the App Store and Google Play (issues #53, #54). Nothing here is submitted. Every
claim in the copy was checked against the code on the branch it was written on; re-check after
feature changes.

## What is here

| Path | What |
|---|---|
| `listing/ios/en-US/` | fastlane `deliver` layout: name, subtitle, promotional text, description, keywords, release notes, and support/privacy/marketing URLs (TODO placeholders) |
| `listing/ios/categories.md` | Primary/secondary category and rationale |
| `listing/android/en-US/` | fastlane `supply` layout: title, short and full description, `changelogs/1.txt` (versionCode 1) |
| `listing/android/category.md` | Play category |
| `compliance/app-privacy.md` | App Store privacy labels, with what the code does with each kind of data |
| `compliance/play-data-safety.md` | Play Data safety form |
| `compliance/age-rating.md` | Apple age rating and Play IARC questionnaires |
| `compliance/export-compliance.md` | Encryption facts and the export classification (non-exempt, mass market 5D992.c) |
| `compliance/bis-self-classification.md` | Draft of the annual BIS self-classification report (due February 1) |
| `compliance/review-notes.md` | App Review notes and Play "App access", with the demo host |
| `compliance/anssi-declaration.md` | France: the ANSSI declaration of supply of a cryptology means (draft, technical annex, submitter TODOs) |

## Character limits

Counted with `wc -m`. The limited fields have no trailing newline, so the count is the length.

| File | Limit | Now |
|---|---|---|
| ios `name.txt` | 30 | 25 |
| ios `subtitle.txt` | 30 | 30 |
| ios `promotional_text.txt` | 170 | 151 |
| ios `description.txt` | 4000 | ~2850 |
| ios `keywords.txt` (comma separated, no spaces after commas; words already in the name or subtitle left out) | 100 | 97 |
| ios `release_notes.txt` | 4000 | ~260 |
| android `title.txt` | 30 | 25 |
| android `short_description.txt` | 80 | 70 |
| android `full_description.txt` | 4000 | ~3000 |
| android `changelogs/1.txt` | 500 | 314 |

Re-count after edits: `wc -m store/listing/*/en-US/*.txt store/listing/android/en-US/changelogs/*.txt`.

## Decided

| What | Decision | Where it shows |
|---|---|---|
| App name | **donut - Terminal & Agents**, both stores (check it is free in each console before creating the app record) | `listing/ios/en-US/name.txt`, `listing/android/en-US/title.txt` |
| Price | **Free, no in-app purchases**, both stores; no ads | Set in App Store Connect (Pricing: Free) and Play Console (Free; once free, a Play app can't become paid). Copy never mentions a price. |
| Export compliance | **Non-exempt** encryption, **mass market 5D992.c**, License Exception ENC; annual self-classification report filed anyway | `ITSAppUsesNonExemptEncryption = YES` in `ios/project.yml`; `compliance/export-compliance.md`, `compliance/bis-self-classification.md` |
| Push for store builds | A **hosted relay** run by the publisher holds the APNs/FCM keys; each host's notifier registers phones' tokens and sends counts and ids only; the relay sends fixed text | `relay/`, `docs/PUSH.md`; privacy forms updated |
| Speech recognition | **On-device only**, both platforms; no fallback to Apple's servers or a network recognizer. Where on-device recognition is missing for the language (and on Android below 12), the mic is disabled and says why. No audio leaves the device. | `ios/Donut/Compose/Dictation.swift` (`requiresOnDeviceRecognition`), `android/.../OnDeviceDictation.kt`; `compliance/app-privacy.md`, `compliance/play-data-safety.md` |
| Age rating | Apple: **Yes** to unrestricted web access. Play target audience: **18+ only** | `compliance/age-rating.md` |
| Categories | iOS: **Developer Tools** primary, **Productivity** secondary. Play: **Tools** | `listing/ios/categories.md`, `listing/android/category.md` |
| France | **File the ANSSI declaration** of supply; France stays unticked in both consoles until the receipt arrives | `compliance/anssi-declaration.md` |
| Demo host for review | Option A, `donut-testsshd --demo` in a container; deploy, then fill the address and fingerprint | `tools/testsshd/DEMO.md`, `compliance/review-notes.md` |

The iOS name and subtitle are indexed for search, so `keywords.txt` leaves out their words
(donut, terminal, agents, SSH, mosh, servers). No third-party trademarks in the keywords.

## What the user must still decide or do

1. **URLs**: support and privacy policy (both required), marketing (optional). The privacy
   policy is **clearly required** now that a developer-run service touches user data; see
   "Privacy policy must cover" below.
2. **ANSSI**: fill the submitter TODOs in `compliance/anssi-declaration.md`, file it, and tick
   France only after the receipt arrives.
3. **Demo host**: deploy it and fill the address, port and fingerprint in
   `compliance/review-notes.md`.

## Privacy policy must cover

Both stores require the policy URL; with the relay it can't just say "we collect nothing". It must
say, in plain words:

- **What the publisher's relay processes**: each phone's push token (APNs device token or FCM
  registration token), its platform and build env, a random route id per host, and each host
  notifier's public key. Not names, emails, IP addresses, terminal contents or agent names.
- **Why**: only to deliver "an agent needs you" notifications the user's own host asks for.
- **How long**: until the token is reported dead by Apple/Google (e.g. the app is uninstalled),
  the phone is removed from the host, or the user asks for deletion.
- **Who else**: Cloudflare (hosts the relay), Apple (APNs) and Google (FCM, and on Android the
  Firebase and code-scanner SDKs) as service providers. No sale, no sharing, no tracking, no ads.
- **Everything else** (terminal I/O, files, transcripts, keys, host list) stays on the device or
  goes only to the user's own servers. Dictation audio is recognised on the device and never
  leaves it.
- **Contact and deletion requests**: how to reach the publisher (in the store consoles, not this
  repo), and that deletion can be asked for by notifier id (shown in the notifier's log).
- Self-publishers using direct mode don't go through the relay at all.

## Code work these drafts found (outside `store/`)

- Done: `ios/Donut/PrivacyInfo.xcprivacy` (UserDefaults `CA92.1`, boot time `35F9.1`, file
  timestamp `C617.1`; `compliance/app-privacy.md`). Before each submission, check the Release
  archive for new required-reason symbols:
  `nm -u <archive>/Products/Applications/Donut.app/Donut | grep -E 'statfs|statvfs|getattrlist|mach_absolute_time|systemUptime'`
  (disk-space symbols would need `NSPrivacyAccessedAPICategoryDiskSpace`).
- Done: `aps-environment` is `development` for Debug and `production` for Release
  (`DONUT_APS_ENVIRONMENT` in `ios/project.yml`).
- Release Android builds block screenshots (`FLAG_SECURE`); store screenshots come from the
  debug hooks and the `store` scenario (#55).

## Screenshots to reshoot (company view removed, #70)

The company / org view and Spend are gone from both apps, and so is the `07-company` shot
(`captions.json`, both store-screenshot suites). The committed shots under
`screenshots/final/` were **not** regenerated; reshoot with `scripts/store-screenshots.sh all
--frame` before the next submission. Until then these are stale:

| Shot | Why |
|---|---|
| `07-company.png`, every platform and device | the screen no longer exists; delete these files when reshooting (nothing writes them any more) |
| `01-needs-you.png`, every platform and device | the host screen's top section still shows the Company and Spend rows |
| `ios/iPad-Pro-13-inch-M5/*/08-ipad-split.png` | the dashboard beside the sidebar shows the Company and Spend rows |
| `android/tablet7/*` and `android/tablet10/*`: `05-chat.png`, `06-files.png` (and any other shot whose left pane is the host screen) | the host pane shows the Company and Spend rows |

## Rules for this folder

The repo is public. Use fictional data only, and keep personal names, emails, company names,
usernames and home paths out of every file here. Contact details go in the store consoles.
