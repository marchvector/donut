#!/usr/bin/env bash
# End-to-end UI tests on Android (#29): the real app on an emulator against tools/testsshd (fake hc,
# SFTP sandbox, real mosh-server) and a tiny local web server for port forwarding. The Android twin
# of scripts/ios-ui-tests.sh; docs/TESTING.md.
#
# Usage: scripts/android-ui-tests.sh [--serial SERIAL] [--scenario NAME]... [--fleet [SPEC...]] [--only TEST]...
#   --serial SERIAL   the emulator or device (default: $ANDROID_SERIAL, else the only one adb lists).
#   --scenario NAME   run against this testsshd scenario (repeat for a matrix; default: default).
#                     Also DONUT_SCENARIOS="default needs-you" (space or comma separated).
#                     chaos-PROFILE (chaos-lossy, chaos-blackout) serves the default scenario
#                     with its mosh traffic through a udp-chaos relay (--mosh-chaos, #19).
#                     Every scenario with Android tests: default empty needs-you big-org hostile
#                     restart removed scale chaos-lossy chaos-blackout (add --fleet for the rest).
#   --fleet           also start tools/testsshd/fleet.sh (its standard servers, or the SPECs that
#                     follow up to the next flag) and pass its manifest to the tests.
#   --only TEST       one test class or method: DonutUITests, DonutUITests#testPortForward or just
#                     testPortForward (looked up in androidTest). Repeatable.
#   --no-build        skip scripts/build-android.sh (the Rust core and Kotlin bindings).
#
# The emulator reaches this Mac's loopback as 10.0.2.2, so every server here binds 127.0.0.1
# as on iOS. Each scenario gets its own testsshd and sandbox (under a temp dir, never the iOS
# runs' $TMPDIR/donut-testsshd-*), and the web server takes a free port, so this can run beside
# scripts/ios-ui-tests.sh. Tests get instrumentation arguments donutScenario, donutHost, donutPort,
# donutPin, donutManifest (base64 JSON) and donutHttpPort. Only what this script started is stopped.
# Exits non-zero if any run failed; Gradle's HTML report is under android/app/build/reports.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home}"
adb="$ANDROID_HOME/platform-tools/adb"

serial="${ANDROID_SERIAL:-}"
scenarios=()
fleet="${DONUT_FLEET:-}"
fleet_specs=()
only=()
build=1
while [ $# -gt 0 ]; do
  case "$1" in
    --serial) serial="$2"; shift 2 ;;
    --scenario) scenarios+=("$2"); shift 2 ;;
    --scenario=*) scenarios+=("${1#--scenario=}"); shift ;;
    --fleet) fleet=1; shift; while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do fleet_specs+=("$1"); shift; done ;;
    --only) only+=("$2"); shift 2 ;;
    --no-build) build=""; shift ;;
    -h|--help) sed -n '2,25p' "$0"; exit 0 ;;
    *) echo "unknown argument $1"; exit 2 ;;
  esac
done
if [ ${#scenarios[@]} -eq 0 ]; then
  read -r -a scenarios <<<"$(echo "${DONUT_SCENARIOS:-default}" | tr ',' ' ')"
fi
if [ -z "$serial" ]; then
  serial=$("$adb" devices | awk 'NR > 1 && $2 == "device" { print $1 }')
  [ "$(echo "$serial" | grep -c .)" = 1 ] || { echo "pick a device with --serial (adb devices: ${serial:-none})"; exit 1; }
fi
"$adb" -s "$serial" get-state >/dev/null 2>&1 || { echo "no device $serial (boot the emulator first)"; exit 1; }
export ANDROID_SERIAL="$serial"
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

# --only NAME → the runner's class filter (dev.donut.Class or dev.donut.Class#method).
filters=()
for t in ${only[@]+"${only[@]}"}; do
  if [[ "$t" == *"#"* || "$t" =~ ^[[:upper:]] ]]; then
    filters+=("dev.donut.$t")
  else
    f=$(grep -l "fun $t()" android/app/src/androidTest/java/dev/donut/*.kt | head -1)
    [ -n "$f" ] || { echo "no test named $t"; exit 2; }
    filters+=("dev.donut.$(basename "$f" .kt)#$t")
  fi
done
class_filter=$(IFS=,; echo "${filters[*]:-}")

[ -n "$build" ] && scripts/build-android.sh >/dev/null
cargo build -q -p donut-testsshd
(cd android && ./gradlew -q assembleDebug assembleDebugAndroidTest)

work=$(mktemp -d "${TMPDIR:-/tmp}/donut-android-ui.XXXXXX")
pids=()
cleanup() {
  for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
  # DONUT_UI_LOGS=DIR keeps every Gradle and testsshd log of the run there.
  if [ -n "${DONUT_UI_LOGS:-}" ]; then mkdir -p "$DONUT_UI_LOGS" && cp "$work"/*.log "$DONUT_UI_LOGS"/ 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

http_port=$(free_port)
mkdir -p "$work/www" && echo '<h1>donut tunnel ok</h1>' >"$work/www/index.html"
python3 -m http.server "$http_port" --bind 127.0.0.1 -d "$work/www" >"$work/http.log" 2>&1 & pids+=($!); disown

manifest=""
if [ -n "$fleet" ]; then
  tools/testsshd/fleet.sh --manifest "$work/fleet.json" ${fleet_specs[@]+"${fleet_specs[@]}"} >"$work/fleet.log" 2>&1 & pids+=($!); disown
  for _ in $(seq 300); do [ -s "$work/fleet.json" ] && break; sleep 0.1; done
  [ -s "$work/fleet.json" ] || { echo "fleet did not start"; cat "$work/fleet.log"; exit 1; }
  manifest=$(cat "$work/fleet.json")
  echo "fleet: $manifest"
fi

# Starts a testsshd with the given flags; sets $sshd_pid, $sshd_port and $sshd_pin.
start_sshd() {
  local log="$1"; shift
  target/debug/donut-testsshd --port 0 "$@" >"$log" 2>&1 & sshd_pid=$!; pids+=("$sshd_pid"); disown
  for _ in $(seq 100); do grep -q '^pin ' "$log" 2>/dev/null && break; sleep 0.1; done
  sshd_pin=$(sed -n 's/^pin //p' "$log")
  sshd_port=$(sed -n 's/^listening .*://p' "$log")
  [ -n "$sshd_pin" ] || { echo "testsshd ($*) did not start"; cat "$log"; exit 1; }
}

b64() { printf '%s' "$1" | base64 | tr -d '\n'; }

# chaos-PROFILE pseudo-scenarios (#19): the default scenario with its mosh traffic through a
# tools/udp-chaos relay, at the settings ChaosUITests.kt is written against (as on iOS); any other
# udp-chaos profile name runs with its defaults.
chaos_profile() {
  case "$1" in
    lossy) echo "lossy:rate=0.3" ;;
    # Longer than iOS's: typing on the emulator waits up to 10 s for focus and the IME, and the
    # line typed in the dark must land inside the window (ChaosUITests.kt).
    blackout) echo "blackout:after=15000,for=20000" ;;
    *) echo "$1" ;;
  esac
}

failed=()
n=0
for sc in "${scenarios[@]}"; do
  n=$((n + 1))
  safe="$n-$(echo "$sc" | tr '#/' '__')" # numbered: a scenario may repeat (flake hunting)
  sshd_args=(--scenario "$sc")
  case "$sc" in chaos-*) sshd_args=(--scenario default --mosh-chaos "$(chaos_profile "${sc#chaos-}")") ;; esac
  # shellcheck disable=SC2086 # DONUT_TESTSSHD_FLAGS is a word list
  start_sshd "$work/sshd-$safe.log" "${sshd_args[@]}" --sandbox "$work/sandbox-$safe" ${DONUT_TESTSSHD_FLAGS:-}
  spid=$sshd_pid
  echo "== scenario $sc (port $sshd_port) on $serial"
  args=(
    "-Pandroid.testInstrumentationRunnerArguments.donutScenario=$sc"
    "-Pandroid.testInstrumentationRunnerArguments.donutHost=10.0.2.2"
    "-Pandroid.testInstrumentationRunnerArguments.donutPort=$sshd_port"
    "-Pandroid.testInstrumentationRunnerArguments.donutPin=$sshd_pin"
    "-Pandroid.testInstrumentationRunnerArguments.donutHttpPort=$http_port"
  )
  [ -n "$manifest" ] && args+=("-Pandroid.testInstrumentationRunnerArguments.donutManifest=$(b64 "$manifest")")
  # DONUT_STACKS=1: a timed-out wait logs every thread's stack to logcat (DONUTSTACK).
  [ -n "${DONUT_STACKS:-}" ] && args+=("-Pandroid.testInstrumentationRunnerArguments.donutStacks=1")
  [ -n "$class_filter" ] && args+=("-Pandroid.testInstrumentationRunnerArguments.class=$class_filter")
  log="$work/test-$safe.log"
  if (cd android && ./gradlew connectedDebugAndroidTest "${args[@]}") >"$log" 2>&1; then
    grep -E "Tests? on .* (finished|tests completed)|BUILD SUCCESSFUL" "$log" || true
  else
    grep -E "FAILED|Exception|Error|AssertionError|tests completed" "$log" | head -40 || true
    failed+=("$sc")
  fi
  # Keep this scenario's XML (the next scenario's run replaces it) for DONUT_UI_LOGS.
  cp android/app/build/outputs/androidTest-results/connected/debug/*.xml "$work/results-$safe.log" 2>/dev/null || true
  # Per-test results, from the runner's XML (what was skipped as another scenario's is left out),
  # then the counts: Gradle succeeds when every test skipped (a scenario with no Android tests, a
  # typo, a fleet server missing from the manifest), so a run of 0 tests fails, and so does a
  # skipped default-scenario test under --fleet (requireFleet's skip: the manifest lacked it).
  counts=$(python3 -I - android/app/build/outputs/androidTest-results/connected/debug <<'PY' || true
import glob, os, sys, xml.etree.ElementTree as ET
ran, skipped = 0, []
for f in glob.glob(os.path.join(sys.argv[1], "**", "*.xml"), recursive=True):
    for tc in ET.parse(f).getroot().iter("testcase"):
        if tc.find("skipped") is not None:
            skipped.append(tc.get("name")); continue
        ran += 1
        bad = tc.find("failure") if tc.find("failure") is not None else tc.find("error")
        print(f"  {'FAIL' if bad is not None else 'ok  '} {tc.get('classname').split('.')[-1]}.{tc.get('name')} ({tc.get('time')}s)", file=sys.stderr)
        if bad is not None: print("       " + (bad.get("message") or bad.text or "").strip().splitlines()[0][:300], file=sys.stderr)
print(ran, " ".join(n for n in skipped if not n.startswith("testIn")))
PY
)
  read -r ran default_skipped <<<"${counts:-0}"
  echo "   $sc: ${ran:-0} ran"
  if [ "${ran:-0}" -eq 0 ]; then
    failed+=("$sc(no test ran)")
  elif [ -n "$fleet" ] && [ "$sc" = default ] && [ -z "$class_filter" ] && [ -n "$default_skipped" ]; then
    failed+=("$sc(skipped under --fleet: $default_skipped)")
  fi
  kill "$spid" 2>/dev/null || true
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED: ${failed[*]} (report: android/app/build/reports/androidTests/connected/debug/index.html)"
  exit 1
fi
echo "all passed: ${scenarios[*]} on $serial"
