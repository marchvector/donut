#!/usr/bin/env bash
# UI monkey (#28): the XCUITest testMonkey taps, swipes, types, goes back and rotates at random
# for N minutes against the default testsshd scenario; any crash fails it.
#
# Usage: scripts/ios-monkey.sh [simulator-udid] [--minutes N] [--seed N]
#   --minutes N  how long (default 10)
#   --seed N     replay a run (default: the clock; the test prints the seed it used)
# Boot an iPhone simulator first (same as scripts/ios-ui-tests.sh, which this wraps).
set -euo pipefail
cd "$(dirname "$0")/.."
minutes=10 seed="" dev=""
while [ $# -gt 0 ]; do
  case "$1" in
    --minutes) minutes="$2"; shift 2 ;;
    --seed) seed="$2"; shift 2 ;;
    -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
    -*) echo "unknown flag $1"; exit 2 ;;
    *) dev="$1"; shift ;;
  esac
done
export TEST_RUNNER_DONUT_MONKEY_SECONDS=$(awk "BEGIN{print int($minutes*60)}")
[ -n "$seed" ] && export TEST_RUNNER_DONUT_MONKEY_SEED="$seed"
exec scripts/ios-ui-tests.sh ${dev:+"$dev"} --scenario default --only testMonkey
