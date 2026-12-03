# Handoff (2026-12-03, before a reboot)

State: all work committed locally on stacked branches slice-0-scaffold … slice-12-testing (current).
Nothing pushed: tycoff has READ on marchvector/donut (to-do #2921).

## Where things are
- slice-11-features: issues #2-#8, #11-#13, #15, #16 merged; 196 Rust tests + 15/15 iOS UI tests green.
- slice-12-testing: testing issues #17-#28 (scenarios, fleet mocks, udp-chaos, golden replays, skew,
  hostile, network, push/state, lifecycle/visual, nightly). ~24 app bugs fixed. iPhone UI matrix was
  green before the macOS outage (directory services + CoreSimulatorService died mid-run).

## Next, in order
1. Re-verify slice-12-testing on a healthy machine:
   cargo test --workspace; cargo clippy --workspace --tests; scripts/swift-smoke.sh;
   scripts/swift-state-tests.sh;
   DONUT_SCENARIOS="default empty big-org needs-you hostile multi-host#gamma" scripts/ios-ui-tests.sh <iPhone 17 Pro udid> --fleet
   If Terminal goldens differ: scripts/update-goldens.sh <udid> --only testSnapshotTerminal
2. Re-run the 3 test-quality critics (they failed on an expired login): resume workflow
   run wf_b302552f-465 (critics + repair re-run; earlier agents come from cache).
3. iPad Pro 13: 10 default UI tests failing; possible app bugs in push-tap-opens-chat and focus-pin restore.
4. First Android build (NDK 30 + android-35 now installed): in a separate git worktree, add the Gradle
   wrapper, scripts/build-android.sh, compile, fix, run on an API 37 Play Store emulator. Then #29.
5. Native hc attach (slice 8) still waits on the frame-layout spec (#2919).

Blocked on the user: #2921 (push access), #2963 (Apple migration), #2919 (hc frame spec).
