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
| `compliance/export-compliance.md` | Encryption facts and the export questions to decide |
| `compliance/review-notes.md` | App Review notes and Play "App access", with demo-host options |

## Character limits

Counted with `wc -m`. The limited fields have no trailing newline, so the count is the length.

| File | Limit | Now |
|---|---|---|
| ios `name.txt` | 30 | 27 |
| ios `subtitle.txt` | 30 | 28 |
| ios `promotional_text.txt` | 170 | 151 |
| ios `description.txt` | 4000 | ~2900 |
| ios `keywords.txt` (comma separated, no spaces after commas; words already in the name left out) | 100 | 99 |
| ios `release_notes.txt` | 4000 | ~260 |
| android `title.txt` | 30 | 27 |
| android `short_description.txt` | 80 | 70 |
| android `full_description.txt` | 4000 | ~3050 |
| android `changelogs/1.txt` | 500 | 314 |

Re-count after edits: `wc -m store/listing/*/en-US/*.txt store/listing/android/en-US/changelogs/*.txt`.

## What the user must still decide

1. **App name**: "donut: SSH, mosh and agents" is a placeholder; check it is free on both stores.
2. **URLs**: support and privacy policy (both required), marketing (optional).
3. **Push model for store builds**: today each host's notifier needs the publisher's APNs key
   and Firebase service account (`docs/PUSH.md`), which can't go to the public; `relay/` is
   empty. Pick relay, per-user setup, or no push in v1. This changes both privacy forms and the
   push lines in the copy.
4. **Export compliance**: exempt or not, `ITSAppUsesNonExemptEncryption`, any BIS filing, France
   (`compliance/export-compliance.md`).
5. **Age rating**: the "unrestricted web access" answer, and Play target audience.
6. **Demo host for review**: option A, B or C in `compliance/review-notes.md`, then fill its TODOs.
7. **Categories**: Developer Tools + Productivity (iOS), Tools (Play).
8. **Speech fallback**: declare Apple's server-side recognition or force on-device
   (`compliance/app-privacy.md`).

## Code work these drafts found (outside `store/`)

- iOS has no `PrivacyInfo.xcprivacy` (needed for `UserDefaults` at least).
- `aps-environment` is `development` in `ios/project.yml`; store builds need `production`.
- Release Android builds block screenshots (`FLAG_SECURE`); store screenshots come from the
  debug hooks and the `store` scenario (#55).

## Rules for this folder

The repo is public. Use fictional data only, and keep personal names, emails, company names,
usernames and home paths out of every file here. Contact details go in the store consoles.
