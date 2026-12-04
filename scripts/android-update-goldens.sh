#!/usr/bin/env bash
# Records the Android screenshot goldens (#27 #29) into
# android/app/src/androidTest/assets/goldens/<device>/ (`sdk-gphone64-arm64-API-37`): every
# testSnapshot… screen × scenario × light/dark × small/large text (font scale 0.85 / 2.0), on the
# emulator. Review with `git status` and an image viewer, then commit them with the change that
# moved the pixels. scripts/android-ui-tests.sh --snapshots compares against them.
#
# Usage: scripts/android-update-goldens.sh [--serial SERIAL] [--scenario NAME]... [--only testSnapshotX]
#                                          [--clean] [--no-build]
#   Default scenarios: SnapshotUITests.snapshotScenarios (default empty big-org needs-you hostile
#   multi-host#gamma); the screenshot tests skip every other one.
#   --only re-records one screen. --clean first deletes every recorded Android golden, so a
#   screen or scenario that went away leaves nothing stale behind.
set -euo pipefail
cd "$(dirname "$0")/.."
args=()
clean=""
while [ $# -gt 0 ]; do
  case "$1" in
    --clean) clean=1; shift ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    *) args+=("$1"); shift ;;
  esac
done
if [ -n "$clean" ]; then
  find android/app/src/androidTest/assets/goldens -name '*.png' -delete 2>/dev/null || true
fi
scripts/android-ui-tests.sh --record-goldens ${args[@]+"${args[@]}"}
git status --short android/app/src/androidTest/assets/goldens | head -50
