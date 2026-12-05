# Store screenshots (#56)

One command shoots the App Store and Play Store screenshots from the real app. The app runs
against tools/testsshd's `store` scenario (`tools/testsshd/scenarios/store.json`), so every shot
shows the same fictional data. A second script resizes the shots to the stores' exact sizes and
adds a caption above each one.

```
scripts/store-screenshots.sh [ios|android|all] [--device NAME]... [--appearance light,dark] [--serial SERIAL] [--no-build] [--frame]
store/.venv/bin/python -I scripts/store-frame.py [--check] [--only ios|android/tablet7] [--allow-upscale]
```

| Step | Writes |
|---|---|
| `scripts/store-screenshots.sh` | `store/screenshots/raw/<platform>/<device>/<appearance>/NN-name.png` (git-ignored) |
| `scripts/store-frame.py` | `store/screenshots/final/<platform>/<device>/<appearance>/NN-name.png` |

## The screens

| Shot | iOS (`StoreScreenshots.swift`) | Android (`StoreScreenshotsUITests.kt`) | How it gets there |
|---|---|---|---|
| `01-needs-you` | `testStore01NeedsYou` | `testStore01NeedsYou` | `donut://host/<id>`: the dashboard, with a one-tap answer (`answer-…`) on screen |
| `02-terminal` | `testStore02Terminal` | `testStore02Terminal` | `…/shell`: a live mosh shell, focused, with the key bar |
| `03-kanban` | `testStore03Kanban` | `testStore03Kanban` | host → Layouts → Kanban |
| `04-wall` | `testStore04Wall` | `testStore04Wall` | host → Layouts → Wall |
| `05-chat` | `testStore05Chat` | `testStore05Chat` | `…/chat/<agent>`: a chat transcript |
| `06-files` | `testStore06Files` | `testStore06Files` | `…/files`: the SFTP browser, opened into the `quillfern-web` repo (the home folder also lists testsshd's bookkeeping files) |
| `07-company` | `testStore07Company` | `testStore07Company` | `…/company`: the company / org view |
| `08-ipad-split` | `testStore08IPadSplit` (iPad only, landscape) | – | the hosts sidebar beside the dashboard |

Android tablets show two panes on every screen (medium width and up), so they have no separate
split shot.

Each test relaunches the app once per appearance, then gets to its screen. Where a route exists
it goes through the DEBUG `--open-url` launch argument on iOS, or a launch intent with the link on
Android. Then it waits until two screenshots in a row match and saves the second.

- **iOS:** the PNG is an `XCTAttachment` named `store.<appearance>.<NN-name>` (kept even when the
  test passes). The script exports it from the result bundle with
  `xcrun xcresulttool export attachments`. The test also writes it straight to
  `STORE_SHOTS_OUT`. The script uses that copy only for shots the bundle lacks.
- **Android:** the test copies the PNG to `/data/local/tmp/donut-store-shots/<appearance>/` as
  the shell user. It uses the same route as the screenshot goldens, because Gradle uninstalls
  the app at the end of the run. The launch passes `DONUT_ALLOW_SCREENSHOTS=1`, as
  `SnapshotUITests` does, so FLAG_SECURE stays off in debug test runs. A release build ignores
  the extra.

The host is seeded as **`devbox`** with user **`demo`** (`STORE_HOST_NAME` changes the name), so
no test name or real user name shows on screen. testsshd gets a fixed port (`STORE_SSHD_PORT`,
default 47022), so the host's address stays the same between runs.

**Gating:** the `testStore…` tests run only in the `store` scenario, or when
`TEST_RUNNER_STORE_SHOTS=1` (iOS) or `donutStoreShots=1` (Android) forces them on. The script
always sets both, so `--scenario default` also works while `store.json` is still being written.
Every other test skips in the `store` scenario, and the `testStore…` tests skip everywhere else.

**Appearance:** iOS sets `XCUIDevice.shared.appearance`. Android uses `cmd uimode night`, and the
test puts it back afterwards. **Both apps pin their dark scheme**
(`.preferredColorScheme(.dark)`, `darkColorScheme`), so `light` differs from `dark` only in system
UI, if at all. Both are shot by default so the sets line up. Use `--appearance dark` to shoot
half as much.

**Chat agent:** `STORE_CHAT_AGENT` picks it. Otherwise the script uses the scenario's first
terminal with a `claude.session` label (one with a transcript), then its first blocked terminal,
then `t1`.

## Devices

| Platform | `--device` | Store size (portrait) | Notes |
|---|---|---|---|
| iOS | `"iPhone 17 Pro Max"` (default) | 1320 x 2868, App Store iPhone 6.9" | native resolution, so it fits after the caption band with no upscale |
| iOS | `"iPad Pro 13-inch (M5)"` (default) | 2064 x 2752, App Store iPad 13" | `08-ipad-split` is landscape: 2752 x 2064 |
| Android | `phone` (default) | 1080 x 1920, Play phone | the emulator's own display |
| Android | `tablet7` (default) | 1200 x 1920, Play 7" tablet | `wm size 1200x1920`, `wm density 320` (sw600dp) |
| Android | `tablet10` (default) | 1600 x 2560, Play 10" tablet | `wm size 1600x2560`, `wm density 320` (sw800dp) |

An iOS name works like `ios-ui-tests.sh --device`: the script uses an available simulator whose
name starts with NAME, or creates one. The raw folder is the name as a slug
(`iPad-Pro-13-inch-M5`). store-frame.py chooses the iPad size for any folder with "iPad" in its
name and the iPhone 6.9" size for the rest. Android profiles resize one emulator, so only one
emulator is needed. The script resets the display after each profile, and again on exit.

**Current set (2026-12-05):** iPhone 17 Pro Max, iPad Pro 13-inch (M5), and the Android phone,
`tablet7` and `tablet10` are committed under `final/`. The tablet shots come from the phone AVD
resized with `wm size` / `wm density` (a real tablet AVD would still be the better source). Two
fixes made them usable: top bars with several actions (`AdaptiveTopBar`, `AppBar.kt`) move what
doesn't fit into a ⋮ menu instead of drawing it over Back (the chat in a 7" tablet's narrow pane),
and the script leaves SystemUI demo mode and enters it again after each display change (every
re-inflation in demo mode added another wifi icon).

## What the script does

1. Runs `scripts/loadguard.sh`, then `nice cargo build -j4 -p donut-testsshd`, then starts
   `donut-testsshd --scenario store` with its own sandbox.
2. **iOS:** `build-ios.sh` (skipped with `--no-build`), `xcodegen`, then one `build-for-testing`
   for `generic/platform=iOS Simulator`. Then for each device, one at a time: boot it (only if it
   wasn't running), turn off keyboard minimisation, uninstall other apps that claim `donut://`,
   and override the status bar (9:41, full bars, charged). Then `test-without-building` with
   `-only-testing` for every `testStore…` and its own `-resultBundlePath`. Then export the
   attachments into `raw/ios/<device>/`. A simulator the script booted is shut down before the
   next one starts.
3. **Android:** `build-android.sh` (skipped with `--no-build`), `gradlew --max-workers=4
   assembleDebug assembleDebugAndroidTest`, and SystemUI demo mode (9:41, full wifi, no mobile
   icon, 100 % battery). Android 16+ ignores demo mode's notification switch, so the notifications
   posted at the start are snoozed for an hour (unsnoozed on exit). Then for each profile: set the display,
   `connectedDebugAndroidTest` with only `dev.donut.StoreScreenshotsUITests`, pull
   `/data/local/tmp/donut-store-shots` into `raw/android/<profile>/`, and reset the display.
4. `--frame` then runs store-frame.py, using `store/.venv/bin/python` when that venv exists.

Every heavy step runs `scripts/loadguard.sh` first and runs under `nice -n 10`. On exit, the
`trap` stops only what the script started: its testsshd, the simulators it booted, its status
bar overrides, a display size or density it set, and demo mode, which goes back to the previous
`sysui_demo_allowed` value. `DONUT_UI_LOGS=DIR` keeps the xcodebuild, Gradle and testsshd logs.
The script exits non-zero if a device's run failed or a build broke.

Before running it, boot the Android emulator yourself. The script never starts one. Simulators
are booted on demand.

## Framing: store-frame.py

```
python3 -m venv store/.venv && store/.venv/bin/pip install Pillow   # once
store/.venv/bin/python -I scripts/store-frame.py
```

`-I` ignores the user site-packages, so Pillow has to come from a venv (or from the interpreter's
own site-packages). Without Pillow the script exits and prints the install line. `--check` needs
no Pillow: it lists every output with its raw and store sizes and its caption.

- **Sizes:** the table above. Each canvas is the exact store size, with the caption band on top
  (`style.band`, 15 % of the height). The screenshot is scaled to fit below the band, centred,
  with rounded corners and a thin border.
- **Never upscales silently.** A shot smaller than its slot is drawn at its own size with a
  warning. `--allow-upscale` scales it up instead, and still warns.
- **Play limits** are checked on every Android output: each side 320–3840 px, and the long side
  at most twice the short one.
- **Captions** come from `store/screenshots/captions.json` (`screens`: `NN-name` → text), so they
  are reviewed together with the listing copy. `overrides["android/tablet10"]` replaces a caption
  for one platform/device folder. A shot without a caption is framed without one and gets a
  warning. `style` sets the band height, margins, corner radius, a font path (the default is the
  system SF / Arial / DejaVu), and the light and dark colours. The appearance folder picks the
  colours.
- **Deterministic:** the same raw shots give byte-identical PNGs, with no timestamps or
  metadata.

## Adding a screen

1. Add `testStoreNNName` to both `ios/DonutUITests/StoreScreenshots.swift` and
   `StoreScreenshotsUITests.kt`, using the same `NN-name`.
2. Add its caption to `store/screenshots/captions.json`.
3. The script finds the new iOS test by its `testStore` prefix. Android runs the whole class.

## Checks without a device

```
scripts/ios-typecheck.sh                                    # the app and the UI tests, incl. StoreScreenshots.swift
scripts/loadguard.sh && (cd android && nice -n 10 ./gradlew :app:compileDebugAndroidTestKotlin --max-workers=4 && ./gradlew --stop)
bash -n scripts/store-screenshots.sh && shellcheck -S warning -e SC2155 scripts/store-screenshots.sh
python3 -I scripts/store-frame.py --check                   # after a capture
```
