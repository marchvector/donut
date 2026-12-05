# Store listings and compliance drafts

Drafts for the App Store and Google Play (issues #53, #54). Nothing here is submitted. Every
claim in the copy was checked against the code on the branch it was written on; re-check after
feature changes.

## What is here

| Path | What |
|---|---|
| `listing/ios/en-US/` | fastlane `deliver` layout: name, subtitle, promotional text, description, keywords, release notes, and support/privacy/marketing URLs (TODO placeholders) |
| `listing/ios/categories.md` | Primary/secondary category suggestion and rationale |
| `listing/android/en-US/` | fastlane `supply` layout: title, short and full description, `changelogs/1.txt` (versionCode 1) |
| `listing/android/category.md` | Play category suggestion |
| `compliance/app-privacy.md` | App Store privacy labels, with what the code does with each kind of data |
| `compliance/play-data-safety.md` | Play Data safety form |
| `compliance/age-rating.md` | Apple age rating and Play IARC questionnaires |
| `compliance/export-compliance.md` | Encryption facts and the export classification (non-exempt, mass market 5D992.c) |
| `compliance/bis-self-classification.md` | Draft of the annual BIS self-classification report (due February 1) |
| `compliance/review-notes.md` | App Review notes and Play "App access", with demo-host options |

## Character limits

Counted with `wc -m`. The limited fields have no trailing newline, so the count is the length.

| File | Limit | Now |
|---|---|---|
| ios `name.txt` | 30 | 25 |
| ios `subtitle.txt` | 30 | 30 |
| ios `promotional_text.txt` | 170 | 151 |
| ios `description.txt` | 4000 | ~2900 |
| ios `keywords.txt` (comma separated, no spaces after commas; words already in the name or subtitle left out) | 100 | 97 |
| ios `release_notes.txt` | 4000 | ~260 |
| android `title.txt` | 30 | 25 |
| android `short_description.txt` | 80 | 70 |
| android `full_description.txt` | 4000 | ~3050 |
| android `changelogs/1.txt` | 500 | 314 |

Re-count after edits: `wc -m store/listing/*/en-US/*.txt store/listing/android/en-US/changelogs/*.txt`.

## Decided

| What | Decision | Where it shows |
|---|---|---|
| App name | **donut - Terminal & Agents**, both stores (check it is free in each console before creating the app record) | `listing/ios/en-US/name.txt`, `listing/android/en-US/title.txt` |
| Price | **Free, no in-app purchases**, both stores; no ads | Set in App Store Connect (Pricing: Free) and Play Console (Free; once free, a Play app can't become paid). Copy never mentions a price. |
| Export compliance | **Non-exempt** encryption, **mass market 5D992.c**, License Exception ENC; annual self-classification report filed anyway | `ITSAppUsesNonExemptEncryption = YES` in `ios/project.yml`; `compliance/export-compliance.md`, `compliance/bis-self-classification.md` |
| Push for store builds | A **hosted relay** run by the publisher holds the APNs/FCM keys; each host's notifier sends it counts and fixed text only | `relay/` (slice 18), `docs/PUSH.md` |

The iOS name and subtitle are indexed for search, so `keywords.txt` leaves out their words
(donut, terminal, agents, SSH, mosh, servers). No third-party trademarks in the keywords.

## What the user must still decide

1. **URLs**: support and privacy policy (both required), marketing (optional).
2. **France**: ship on the French storefront, and if so, file the encryption declaration
   (`compliance/export-compliance.md`).
3. **Age rating**: the "unrestricted web access" answer, and Play target audience.
4. **Demo host for review**: option A, B or C in `compliance/review-notes.md`, then fill its TODOs.
5. **Categories**: Developer Tools + Productivity (iOS), Tools (Play).
6. **Speech fallback**: declare Apple's server-side recognition or force on-device
   (`compliance/app-privacy.md`).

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

## Rules for this folder

The repo is public. Use fictional data only, and keep personal names, emails, company names,
usernames and home paths out of every file here. Contact details go in the store consoles.
