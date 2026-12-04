#!/usr/bin/env bash
# End-to-end UI tests: the real app in an iOS simulator against tools/testsshd (fake hc, SFTP
# sandbox, real mosh-server) and a tiny local web server for port forwarding. docs/TESTING.md.
#
# Usage: scripts/ios-ui-tests.sh [simulator-udid] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]...
#                                [--device NAME]... [--sizes] [--nightly] [--snapshots] [--record-goldens]
#   --scenario NAME   run against this testsshd scenario (repeat for a matrix; default: default).
#                     Also DONUT_SCENARIOS="default live" (space or comma separated).
#                     chaos-PROFILE (chaos-lossy, chaos-blackout, ...) serves the default scenario
#                     with its mosh traffic through a udp-chaos relay (--mosh-chaos, #19).
#   --fleet           also start tools/testsshd/fleet.sh (its standard servers, or the SPECs that
#                     follow up to the next flag) and pass its manifest to the tests.
#                     Also DONUT_FLEET=1 / DONUT_FLEET_SPECS="good nohc:--no-hc".
#   --only TEST       -only-testing:DonutUITests/DonutUITests/TEST (repeatable).
#   --device NAME     also run on this simulator, by name (repeatable; an available one is used,
#                     or one is created). Also DONUT_DEVICES="iPhone SE (3rd generation),iPad Air 11-inch (M4)".
#   --sizes           --device for the small and large ends: an iPhone SE and an iPad (#23).
#   --nightly         runs the nightly-only tests too (testNightly…: ten real minutes in the background).
#   --snapshots       only the screenshot tests (testSnapshot…, #27), comparing with the goldens.
#   --record-goldens  --snapshots, but (re)write the goldens. scripts/update-goldens.sh wraps it.
# Each scenario gets its own testsshd and sandbox; tests see TEST_RUNNER_DONUT_SCENARIO,
# _DONUT_TEST_PORT, _DONUT_TEST_PIN, _DONUT_TEST_MANIFEST and _DONUT_TEST_SANDBOX (the SFTP root on
# this Mac, which simulator tests may change directly), plus _DONUT_TEST_DROP_PORT / _PIN /
# _AFTER for a server that cuts every TCP connection after DONUT_DROP_AFTER (20) seconds.
# Screenshot failures leave golden / actual / diff PNGs and a report.html in ios/build/snapshots.
# Exits non-zero if any run failed, ran no test at all, or skipped a test it was asked for by
# name (--only, --snapshots) or a nightly test under --nightly.
# DONUT_TESTSSHD_FLAGS="--mosh-chaos lossy --chaos-seed 3" adds flags to every scenario's testsshd
# (scripts/soak.sh). Any TEST_RUNNER_X in the environment reaches the tests as X (xcodebuild).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"

dev=""
scenarios=()
fleet="${DONUT_FLEET:-}"
fleet_specs=()
only=()
devices=()
nightly="${DONUT_NIGHTLY:-}"
snap_mode=""
while [ $# -gt 0 ]; do
  case "$1" in
    --scenario) scenarios+=("$2"); shift 2 ;;
    --scenario=*) scenarios+=("${1#--scenario=}"); shift ;;
    --fleet) fleet=1; shift; while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do fleet_specs+=("$1"); shift; done ;;
    --only) only+=("-only-testing:DonutUITests/DonutUITests/$2"); shift 2 ;;
    --device) devices+=("$2"); shift 2 ;;
    --device=*) devices+=("${1#--device=}"); shift ;;
    --sizes) devices+=("iPhone SE" "iPad Pro 13-inch"); shift ;;
    --nightly) nightly=1; shift ;;
    --snapshots) snap_mode="${snap_mode:-compare}"; shift ;;
    --record-goldens) snap_mode=record; shift ;;
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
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
if [ -n "${DONUT_DEVICES:-}" ] && [ ${#devices[@]} -eq 0 ]; then
  IFS=',' read -r -a devices <<<"$DONUT_DEVICES"
fi
if [ -n "$snap_mode" ] && [ ${#only[@]} -eq 0 ]; then
  # Every screenshot test, by name (xcodebuild has no prefix filter).
  while read -r t; do only+=("-only-testing:DonutUITests/DonutUITests/$t"); done \
    < <(grep -ho 'func testSnapshot[A-Za-z0-9_]*' ios/DonutUITests/*.swift | sed 's/^func //' | sort -u)
fi
dev="${dev:-$(xcrun simctl list devices booted | grep -E 'iPhone' | grep -oE '[0-9A-F-]{36}' | head -1)}"
[ -n "$dev" ] || { echo "boot an iPhone simulator first"; exit 1; }
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

# A simulator by name: an available one whose name starts with NAME (newest OS first), or a new
# one of the first device type that matches, on the newest runtime that takes it.
resolve_device() {
  local want="$1" udid
  udid=$(xcrun simctl list devices available | awk -v w="$want" '
    /^-- iOS/ { os = $0 }
    /^-- / && !/^-- iOS/ { os = "" }
    os != "" && index($0, "    " w) == 1 { if (match($0, /[0-9A-F-]{36}/)) last = substr($0, RSTART, RLENGTH) }
    END { print last }')
  if [ -n "$udid" ]; then echo "$udid"; return; fi
  local type runtime
  type=$(xcrun simctl list devicetypes | grep -F "$want" | sed -nE 's/.*\((com\.apple\.CoreSimulator\.SimDeviceType\.[^)]*)\).*/\1/p' | head -1)
  [ -n "$type" ] || return 1
  for runtime in $(xcrun simctl list runtimes available | grep -oE 'com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9]+(-[0-9]+)*' | sort -u | sort -t- -k2,2nr -k3,3nr); do
    if udid=$(xcrun simctl create "$want (donut)" "$type" "$runtime" 2>/dev/null); then echo "$udid"; return; fi
  done
  return 1
}

# Only this build may answer donut:// links: a stale build under an older bundle id (dev.donut.app)
# took the tests' links instead, and the app under test never came to the front.
app_id=$(sed -nE 's/^ *PRODUCT_BUNDLE_IDENTIFIER: (co\.[a-z.]*donut)$/\1/p' ios/project.yml | head -1)
drop_other_donut_apps() {
  local d="$1" p id
  for p in "$HOME/Library/Developer/CoreSimulator/Devices/$d/data/Containers/Bundle/Application"/*/*.app; do
    [ -f "$p/Info.plist" ] || continue
    plutil -extract CFBundleURLTypes json -o - "$p/Info.plist" 2>/dev/null | grep -q '"donut"' || continue
    id=$(plutil -extract CFBundleIdentifier raw -o - "$p/Info.plist")
    [ "$id" = "$app_id" ] && continue
    echo "uninstalling $id from $d: it also claims donut:// and would take the tests' links"
    xcrun simctl uninstall "$d" "$id" || true
  done
}

runs=("$dev")
for name in ${devices[@]+"${devices[@]}"}; do
  u=$(resolve_device "$name") || { echo "no simulator for \"$name\" (xcrun simctl list devicetypes)"; exit 1; }
  runs+=("$u")
done

scripts/build-ios.sh >/dev/null
cargo build -q -p donut-testsshd

work=$(mktemp -d)
pids=()
booted=()
overridden=()
cleanup() {
  for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
  for d in "${overridden[@]:-}"; do [ -n "$d" ] && xcrun simctl status_bar "$d" clear 2>/dev/null || true; done
  # Only the simulators this script booted.
  for d in "${booted[@]:-}"; do [ -n "$d" ] && xcrun simctl shutdown "$d" 2>/dev/null || true; done
  # DONUT_UI_LOGS=DIR keeps every xcodebuild and testsshd log of the run there.
  if [ -n "${DONUT_UI_LOGS:-}" ]; then mkdir -p "$DONUT_UI_LOGS" && cp "$work"/*.log "$DONUT_UI_LOGS"/ 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

for d in "${runs[@]}"; do
  if ! xcrun simctl list devices booted | grep -q "$d"; then
    xcrun simctl boot "$d" && booted+=("$d")
    xcrun simctl bootstatus "$d" >/dev/null
  fi
  # The software keyboard stays up. Once iOS has "seen" a hardware keyboard (the simulator's
  # keystrokes count) it minimises the keyboard to its accessory bar, so the key bar moved to the
  # bottom and the terminal grew mid-run: screenshots with the keyboard and the rotation row
  # counts flaked on it. A booted device picks this up at the next app launch.
  xcrun simctl spawn "$d" defaults write com.apple.keyboard.preferences AutomaticMinimizationEnabled -bool false || true
  xcrun simctl spawn "$d" defaults write com.apple.keyboard.preferences HardwareKeyboardLastSeen -bool false || true
  drop_other_donut_apps "$d"
  # A fixed status bar for the screenshots (the tests also mask it).
  xcrun simctl status_bar "$d" override --time 9:41 --dataNetwork wifi --wifiMode active --wifiBars 3 \
    --cellularMode active --cellularBars 4 --batteryState charged --batteryLevel 100 2>/dev/null && overridden+=("$d") || true
done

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

# Starts a testsshd with the given flags; sets $sshd_pid, $sshd_port, $sshd_pin and $sshd_sandbox.
start_sshd() {
  local log="$1"; shift
  target/debug/donut-testsshd --port 0 "$@" >"$log" 2>&1 & sshd_pid=$!; pids+=("$sshd_pid")
  for _ in $(seq 100); do grep -q '^pin ' "$log" 2>/dev/null && break; sleep 0.1; done
  sshd_pin=$(sed -n 's/^pin //p' "$log")
  sshd_port=$(sed -n 's/^listening .*://p' "$log")
  sshd_sandbox=$(sed -n 's/^scenario [^ ]* sandbox //p' "$log")
  [ -n "$sshd_pin" ] || { echo "testsshd ($*) did not start"; cat "$log"; exit 1; }
}

# Background → resume (#23): every TCP connection to this one dies after DONUT_DROP_AFTER seconds.
drop_after="${DONUT_DROP_AFTER:-20}"
start_sshd "$work/sshd-drop.log" --scenario default --sandbox "$work/drop-sandbox" --drop-after "$drop_after"
drop_port=$sshd_port drop_pin=$sshd_pin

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

snap_out="$PWD/ios/build/snapshots"
rm -rf "$snap_out" # this run's failures only
failed=()
for sc in "${scenarios[@]}"; do
  sshd_args=(--scenario "$sc")
  case "$sc" in chaos-*) sshd_args=(--scenario default --mosh-chaos "$(chaos_profile "${sc#chaos-}")") ;; esac
  # shellcheck disable=SC2086 # DONUT_TESTSSHD_FLAGS is a word list
  start_sshd "$work/sshd-$sc.log" "${sshd_args[@]}" ${DONUT_TESTSSHD_FLAGS:-}
  spid=$sshd_pid port=$sshd_port pin=$sshd_pin sandbox=$sshd_sandbox
  for d in "${runs[@]}"; do
    name=$(xcrun simctl list devices | grep "$d" | sed -E 's/^ *(.*) \([0-9A-F-]{36}\).*/\1/' | head -1)
    echo "== scenario $sc (port $port) on $name"
    log="$work/test-$sc-$d.log"
    TEST_RUNNER_DONUT_TEST_PORT="$port" TEST_RUNNER_DONUT_TEST_PIN="$pin" TEST_RUNNER_DONUT_SCENARIO="$sc" \
    TEST_RUNNER_DONUT_TEST_MANIFEST="$manifest" TEST_RUNNER_DONUT_TEST_SANDBOX="$sandbox" \
    TEST_RUNNER_DONUT_TEST_DROP_PORT="$drop_port" TEST_RUNNER_DONUT_TEST_DROP_PIN="$drop_pin" TEST_RUNNER_DONUT_TEST_DROP_AFTER="$drop_after" \
    TEST_RUNNER_DONUT_NIGHTLY="$nightly" \
    TEST_RUNNER_DONUT_SNAPSHOT_MODE="${snap_mode:-compare}" TEST_RUNNER_DONUT_GOLDENS_DIR="$PWD/ios/DonutUITests/Goldens" \
    TEST_RUNNER_DONUT_SNAPSHOT_OUT="$snap_out" \
    xcodebuild test-without-building -project ios/Donut.xcodeproj -scheme Donut -destination "id=$d" \
      -derivedDataPath ios/build ${only[@]+"${only[@]}"} ${XCODEBUILD_EXTRA:-} 2>&1 | tee "$log" \
      | grep -E "Test Case .*(passed|failed|skipped)|error:|\*\* TEST|DONUT-SOAK" || true
    grep -qE '\*\* TEST (EXECUTE )?SUCCEEDED' "$log" || failed+=("$sc@$name")
    # "** TEST SUCCEEDED" also means "every test skipped": a scenario with no tests of its own, a
    # typo in --only, a lost TEST_RUNNER_ variable or a renamed simulator. Count what ran.
    ran=$(grep -cE "Test Case '.*' passed" "$log" || true)
    skipped=$(grep -E "Test Case '.*' skipped" "$log" | sed -E "s/.*Test Case '-\[[^ ]+ ([A-Za-z0-9_]+)\]'.*/\1/" | sort -u | tr '\n' ' ' || true)
    echo "   $sc on $name: $ran passed, $(echo "$skipped" | wc -w | tr -d ' ') skipped"
    if [ "$ran" -eq 0 ]; then
      failed+=("$sc@$name(no test ran)")
    elif [ -n "$skipped" ] && { [ ${#only[@]} -gt 0 ] || [ -n "$snap_mode" ]; }; then
      # Asked for by name (--only, --snapshots): each must run, not skip.
      failed+=("$sc@$name(skipped: $skipped)")
    elif [ -n "$nightly" ] && echo "$skipped" | grep -q 'testNightly'; then
      failed+=("$sc@$name(nightly skipped: $skipped)")
    fi
  done
  kill "$spid" 2>/dev/null || true
done

# Screenshot failures: one page with golden, actual and diff side by side.
if ls "$snap_out"/*.txt >/dev/null 2>&1; then
  {
    echo '<!doctype html><meta charset="utf-8"><title>donut screenshot diffs</title>'
    echo '<style>body{font:14px system-ui;background:#111;color:#ddd}img{width:30%;margin:4px;border:1px solid #444}</style>'
    for t in "$snap_out"/*.txt; do
      n=$(basename "$t" .txt)
      printf '<h3>%s</h3><p>%s</p>' "$n" "$(cut -f2 "$t" | sed 's/&/\&amp;/g; s/</\&lt;/g')"
      for k in golden actual diff; do [ -f "$snap_out/$n.$k.png" ] && printf '<img src="%s.%s.png" title="%s">' "$n" "$k" "$k"; done
      echo
    done
  } >"$snap_out/report.html"
  echo "screenshot diffs: $snap_out/report.html"
fi
[ "$snap_mode" = record ] && echo "goldens written: ios/DonutUITests/Goldens (git status to review)"

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED: ${failed[*]}"
  exit 1
fi
echo "all passed: ${scenarios[*]} on ${#runs[@]} simulator(s)"
