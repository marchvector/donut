# Screenshot goldens (#27)

One folder per simulator and OS, named by the runner (`iPhone-17-Pro-iOS-27.0`). In each, one PNG
per screen × scenario × appearance × text size:

```
<screen>.<scenario>.<dark|light>-<small|large>.png      e.g. dashboard.needs-you.dark-large.png
```

| Screens | hosts, dashboard, terminal, files, company, spend, forwards, fleet, kanban, wall |
|---|---|
| Scenarios | `DonutUITests.snapshotScenarios`: default, empty, big-org, needs-you, hostile, multi-host#gamma (no hc); `#` becomes `-` in the file name |
| Text | small = `XS`, large = `AccessibilityXXXL` |

- **Record or refresh:** `scripts/update-goldens.sh` (all scenarios, the booted iPhone; add
  `--sizes` for the iPhone SE and iPad sets, `--only testSnapshotDashboard` for one screen).
- **Compare:** `scripts/ios-ui-tests.sh --snapshots`, or any normal run on a device that has a
  folder here. A failure writes `golden` / `actual` / `diff` PNGs and `report.html` to
  `ios/build/snapshots/`, and attaches the three images to the xcresult.
- **Tolerance:** a pixel differs when a channel is more than 16/255 off; a screen fails when more
  than 0.2 % of its pixels differ, or its size changed. The status bar and the system keyboard
  are masked (`SnapshotDiff.swift`, tested on the Mac by `scripts/snapshot-diff-check.sh`), and so
  is text that depends on the clock or on earlier tests (labels with "ago" or "bytes": file ages
  and sizes, agent ages; and `127.0.0.1:<port>`, which testsshd picks afresh each run).
- A device with no folder here is skipped. Inside a recorded set, a screen without a golden, or
  one that has a golden but can't be reached any more, fails.
- The app pins dark mode (`DonutApp`), so `light-*` differs from `dark-*` only in system UI. The
  pair still guards against a view that starts following the system appearance by accident.

This folder is excluded from the UI test bundle (`ios/project.yml`); the runner reads it from
the Mac's disk.
