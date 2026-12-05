#!/usr/bin/env bash
# Records the screenshot goldens (#27) into ios/DonutUITests/Goldens/<device>-iOS-<version>/:
# every testSnapshot… screen × scenario × light/dark × small/large text, on the booted iPhone (or
# the UDID given) and any --device / --sizes simulators. Review with `git status` and an image
# viewer, then commit them with the change that moved the pixels.
#
# Usage: scripts/update-goldens.sh [simulator-udid] [--scenario NAME]... [--device NAME]... [--sizes]
#                                  [--only testSnapshotX] [--clean]
#   Default scenarios: DonutUITests.snapshotScenarios (default empty big-org needs-you hostile
#   multi-host#gamma); the screenshot tests skip every other one.
#   --only re-records one screen. --clean first deletes every recorded golden, so a screen or
#   scenario that went away leaves nothing stale behind (re-record every device set you keep).
set -euo pipefail
cd "$(dirname "$0")/.."
args=()
clean=""
have_scenario=""
while [ $# -gt 0 ]; do
  case "$1" in
    --clean) clean=1; shift ;;
    --scenario) have_scenario=1; args+=("$1" "$2"); shift 2 ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    *) args+=("$1"); shift ;;
  esac
done
if [ -z "$have_scenario" ]; then
  for s in default empty big-org needs-you hostile "multi-host#gamma"; do args+=(--scenario "$s"); done
fi
if [ -n "$clean" ]; then
  find ios/DonutUITests/Goldens -name '*.png' -delete
fi
scripts/ios-ui-tests.sh --record-goldens ${args[@]+"${args[@]}"}
git status --short ios/DonutUITests/Goldens | head -50
