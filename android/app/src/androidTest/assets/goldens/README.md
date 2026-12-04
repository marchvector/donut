# Android screenshot goldens (#27 #29)

One folder per device model and API level, named by `SnapshotDiff.deviceKey`
(`sdk-gphone64-arm64-API-37` for the API 37 emulator). In each, one PNG per screen × scenario ×
appearance × text size, named as on iOS:

```
<screen>.<scenario>.<dark|light>-<small|large>.png      e.g. dashboard.needs-you.dark-large.png
```

| Screens | hosts, dashboard, terminal, files, company, spend, forwards, fleet, kanban, wall |
|---|---|
| Scenarios | `SnapshotUITests.snapshotScenarios`: default, empty, big-org, needs-you, hostile, multi-host#gamma (no hc); `#` becomes `-` in the file name |
| Text | small = font scale 0.85, large = 2.0 (the largest the system settings offer) |
| Appearance | `cmd uimode night yes/no`; the app pins its dark scheme, so `light-*` differs only in system UI |

- **Record or refresh:** `scripts/android-update-goldens.sh` (all six scenarios on the booted
  emulator; `--only testSnapshotDashboard` for one screen, `--clean` to start over).
- **Compare:** `scripts/android-ui-tests.sh --snapshots`. A failure writes golden / actual / diff
  PNGs and a `.txt` to `android/build/snapshots/`.
- **Tolerance:** a pixel differs when a channel is more than 16/255 off; a screen fails when more
  than 0.2 % of its pixels differ, or its size changed. The status and navigation bars and the IME
  are masked, and so is text that depends on the clock or the run (ages, sizes in bytes,
  `10.0.2.2:<port>`). Masks may hide at most 25 % of the rest (`SnapshotDiff.kt`, tested without a
  device by `./gradlew testDebugUnitTest`).
- A device with no folder here fails `--snapshots` (its tests skip, and the runner fails a skipped
  screenshot test). Inside a recorded set, a screen without a golden, or one that has a golden but
  can't be reached any more, fails.

This folder ships in the test APK only (androidTest assets), never in the app.
