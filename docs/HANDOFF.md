# Handoff (2026-12-03, after the Android merge)

State: all work committed locally on stacked branches slice-0-scaffold … slice-13-ipad-android
(current). Nothing pushed: tycoff has READ on marchvector/donut (to-do #2921).

## Where things are
- slice-11-features: issues #2-#8, #11-#13, #15, #16.
- slice-12-testing: testing issues #17-#28 (scenarios, fleet mocks, udp-chaos, golden replays, skew,
  hostile, network, push/state, lifecycle/visual, nightly).
- slice-13-ipad-android: the iPad / iPhone SE fixes, terminal goldens that follow the grid down to
  the key bar, and the `android-tests` branch merged in (#29: the first Android build, 47 Compose UI
  tests against testsshd, 7 Android app bugs fixed, one of them in the shared mosh core).

Verified on this branch after the merge (2026-12-03):

| Suite | Result |
|---|---|
| `cargo test --workspace`, `cargo clippy --workspace --tests` | green, 0 warnings |
| `swift-smoke.sh`, `swift-state-tests.sh`, `ios-typecheck.sh` | green |
| iPhone 17 Pro, `default` + `--fleet` (screenshots included) | 47 passed, 1 failed (testSnapshotSpend: the fixture, below); after ee65741 it and testSpendView pass |
| iPhone 17 Pro, the other 18 shipped scenarios (incl. chaos-lossy / chaos-blackout) | all passed (66 tests) |
| iPhone SE and iPad Pro 13, `default` + `--fleet` | 39/39 each (screenshot tests skip: no goldens for them) |
| Android emulator (API 37), 10 scenarios + `--fleet` | 47/47, twice |

The one failure the merge run found was the test fixture, not an app: testsshd keyed its generated
spend.json in UTC days while the apps sum local days, so after 16:00 PST the Spend screenshot showed
half the 7-day total. Fixed in testsshd with a test; no golden re-recorded.

Test-quality pass (2026-12-03, after the merge): 36 review findings addressed in 9a85024, 54629a1,
954a884 and later. What changed: tests that passed without running now fail, mosh tests fail without
mosh-server, every scenario `expect` key is checked, goldens carry columns and scrollback, iOS gained
scenario, fleet, hostile and iPad UI tests, and the runners fail a run where no test ran. App bugs
fixed along the way: an iOS host couldn't be deleted, a newline in a file name hid the rest of it on
iOS, and an agent with an unusable session label was offered Chat. Open items are in docs/TESTING.md
under known gaps.

## Next, in order
1. Review the two test-acceptance changes in dfee8f4 (contrast findings overridden when the
   screenshot's own pixels measure at least 4.5:1, and the notifier change) before landing.
2. Android parity (#29, branch `android/tests`): tests for every remaining scenario, the symlink
   swap, memory pressure, accessibility, soak, screenshot goldens and `scripts/android-monkey.sh`
   are written and compile; run them on the emulator (the full matrix in docs/TESTING.md), record
   the goldens with `scripts/android-update-goldens.sh`, then compare with `--snapshots`. Still
   missing: IPv6 fleet server, push / deep links / enrolment QR (no Android support yet), RTL.
3. Goldens for the iPhone SE and iPad (the screenshot tests skip devices with no folder).
4. Native hc attach (slice 8) still waits on the frame-layout spec (#2919).
5. Collapse the stack into one PR against main once push access lands (#2921).

Blocked on the user: #2921 (push access), #2963 (Apple migration), #2919 (hc frame spec).
