#!/usr/bin/env bash
# End-to-end UI tests: the real app in an iOS simulator against tools/testsshd (fake hc, SFTP
# sandbox, real mosh-server) and a tiny local web server for port forwarding. docs/TESTING.md.
#
# Usage: scripts/ios-ui-tests.sh [simulator-udid] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]...
#   --scenario NAME   run against this testsshd scenario (repeat for a matrix; default: default).
#                     Also DONUT_SCENARIOS="default live" (space or comma separated).
#                     chaos-PROFILE (chaos-lossy, chaos-blackout, ...) serves the default scenario
#                     with its mosh traffic through a udp-chaos relay (--mosh-chaos, #19).
#   --fleet           also start tools/testsshd/fleet.sh (its standard servers, or the SPECs that
#                     follow up to the next flag) and pass its manifest to the tests.
#                     Also DONUT_FLEET=1 / DONUT_FLEET_SPECS="good nohc:--no-hc".
#   --only TEST       -only-testing:DonutUITests/DonutUITests/TEST (repeatable).
# Each scenario gets its own testsshd and sandbox; tests see TEST_RUNNER_DONUT_SCENARIO,
# _DONUT_TEST_PORT, _DONUT_TEST_PIN, _DONUT_TEST_MANIFEST and _DONUT_TEST_SANDBOX (the SFTP root on
# this Mac, which simulator tests may change directly). Exits non-zero if any run failed.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"

dev=""
scenarios=()
fleet="${DONUT_FLEET:-}"
fleet_specs=()
only=()
while [ $# -gt 0 ]; do
  case "$1" in
    --scenario) scenarios+=("$2"); shift 2 ;;
    --scenario=*) scenarios+=("${1#--scenario=}"); shift ;;
    --fleet) fleet=1; shift; while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do fleet_specs+=("$1"); shift; done ;;
    --only) only+=("-only-testing:DonutUITests/DonutUITests/$2"); shift 2 ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    -*) echo "unknown flag $1"; exit 2 ;;
    *) dev="$1"; shift ;;
  esac
done
if [ ${#scenarios[@]} -eq 0 ]; then
  read -r -a scenarios <<<"$(echo "${DONUT_SCENARIOS:-default}" | tr ',' ' ')"
fi
if [ -n "${DONUT_FLEET_SPECS:-}" ] && [ ${#fleet_specs[@]} -eq 0 ]; then
  read -r -a fleet_specs <<<"$DONUT_FLEET_SPECS"
  fleet=1
fi
dev="${dev:-$(xcrun simctl list devices booted | grep -E 'iPhone' | grep -oE '[0-9A-F-]{36}' | head -1)}"
[ -n "$dev" ] || { echo "boot an iPhone simulator first"; exit 1; }
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

scripts/build-ios.sh >/dev/null
cargo build -q -p donut-testsshd

work=$(mktemp -d)
pids=()
cleanup() { for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done; rm -rf "$work"; }
trap cleanup EXIT

mkdir -p "$work/www" && echo '<h1>donut tunnel ok</h1>' >"$work/www/index.html"
python3 -m http.server 8765 --bind 127.0.0.1 -d "$work/www" >"$work/http.log" 2>&1 & pids+=($!)

manifest=""
if [ -n "$fleet" ]; then
  tools/testsshd/fleet.sh --manifest "$work/fleet.json" ${fleet_specs[@]+"${fleet_specs[@]}"} >"$work/fleet.log" 2>&1 & pids+=($!)
  for _ in $(seq 300); do [ -s "$work/fleet.json" ] && break; sleep 0.1; done
  [ -s "$work/fleet.json" ] || { echo "fleet did not start"; cat "$work/fleet.log"; exit 1; }
  manifest=$(cat "$work/fleet.json")
  echo "fleet: $manifest"
fi

(cd ios && xcodegen generate -q)
xcodebuild build-for-testing -project ios/Donut.xcodeproj -scheme Donut -destination "id=$dev" \
  -derivedDataPath ios/build ${XCODEBUILD_EXTRA:-} >"$work/build.log" 2>&1 || { grep -E "error:" "$work/build.log" | head -20; echo "build failed"; exit 1; }

# chaos-PROFILE pseudo-scenarios: the relay settings ChaosUITests.swift is written against;
# any other udp-chaos profile name runs with its defaults.
chaos_profile() {
  case "$1" in
    lossy) echo "lossy:rate=0.3" ;;
    blackout) echo "blackout:after=8000,for=10000" ;;
    *) echo "$1" ;;
  esac
}

failed=()
for sc in "${scenarios[@]}"; do
  log="$work/sshd-$sc.log"
  sshd_args=(--scenario "$sc")
  case "$sc" in chaos-*) sshd_args=(--scenario default --mosh-chaos "$(chaos_profile "${sc#chaos-}")") ;; esac
  target/debug/donut-testsshd --port 0 "${sshd_args[@]}" >"$log" 2>&1 & spid=$!; pids+=($spid)
  for _ in $(seq 100); do grep -q '^pin ' "$log" 2>/dev/null && break; sleep 0.1; done
  pin=$(sed -n 's/^pin //p' "$log")
  port=$(sed -n 's/^listening 127.0.0.1://p' "$log")
  sandbox=$(sed -n 's/^scenario [^ ]* sandbox //p' "$log")
  [ -n "$pin" ] || { echo "testsshd ($sc) did not start"; cat "$log"; exit 1; }
  echo "== scenario $sc (port $port)"
  TEST_RUNNER_DONUT_TEST_PORT="$port" TEST_RUNNER_DONUT_TEST_PIN="$pin" TEST_RUNNER_DONUT_SCENARIO="$sc" \
  TEST_RUNNER_DONUT_TEST_MANIFEST="$manifest" TEST_RUNNER_DONUT_TEST_SANDBOX="$sandbox" \
  xcodebuild test-without-building -project ios/Donut.xcodeproj -scheme Donut -destination "id=$dev" \
    -derivedDataPath ios/build ${only[@]+"${only[@]}"} ${XCODEBUILD_EXTRA:-} 2>&1 | tee "$work/test-$sc.log" \
    | grep -E "Test Case .*(passed|failed)|error:|\*\* TEST" || true
  grep -qE '\*\* TEST (EXECUTE )?SUCCEEDED' "$work/test-$sc.log" || failed+=("$sc")
  kill "$spid" 2>/dev/null || true
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED scenarios: ${failed[*]}"
  exit 1
fi
echo "all scenarios passed: ${scenarios[*]}"
