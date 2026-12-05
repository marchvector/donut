#!/usr/bin/env bash
# Android UI monkey (#28 #29), the twin of scripts/ios-monkey.sh: `adb shell monkey` taps, swipes,
# types, goes back and rotates at random in the debug app for N minutes, against the default
# testsshd scenario (the app starts on that one host, with no lock). Any crash or ANR fails it.
#
# Usage: scripts/android-monkey.sh [--serial SERIAL] [--minutes N] [--seed N] [--throttle MS] [--no-build]
#   --minutes N    how long (default 10)
#   --seed N       replay a run (default: the clock; printed, and in the report)
#   --throttle MS  pause between events (default 150; the event count is minutes / throttle)
#   --no-build     skip scripts/build-android.sh and the APK build
# Boot the emulator first. The report (monkey output, the crash buffer, the app's logcat) goes to
# target/monkey/<time>/. Only the testsshd this script started is stopped, and the monkey it
# started if the run is interrupted.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home}"
adb="$ANDROID_HOME/platform-tools/adb"
pkg=com.marchvector.donut

serial="${ANDROID_SERIAL:-}" minutes=10 seed="" throttle=150 build=1
while [ $# -gt 0 ]; do
  case "$1" in
    --serial) serial="$2"; shift 2 ;;
    --minutes) minutes="$2"; shift 2 ;;
    --seed) seed="$2"; shift 2 ;;
    --throttle) throttle="$2"; shift 2 ;;
    --no-build) build=""; shift ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    *) echo "unknown argument $1"; exit 2 ;;
  esac
done
[[ "$minutes" =~ ^[0-9]+([.][0-9]+)?$ ]] || { echo "--minutes takes a number"; exit 2; }
[[ "$throttle" =~ ^[0-9]+$ ]] && [ "$throttle" -gt 0 ] || { echo "--throttle takes a positive number of ms"; exit 2; }
seed="${seed:-$(date +%s)}"
[[ "$seed" =~ ^[0-9]+$ ]] || { echo "--seed takes a number"; exit 2; }
if [ -z "$serial" ]; then
  serial=$("$adb" devices | awk 'NR > 1 && $2 == "device" { print $1 }')
  [ "$(echo "$serial" | grep -c .)" = 1 ] || { echo "pick a device with --serial (adb devices: ${serial:-none})"; exit 1; }
fi
"$adb" -s "$serial" get-state >/dev/null 2>&1 || { echo "no device $serial (boot the emulator first)"; exit 1; }
export ANDROID_SERIAL="$serial"
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

if [ -n "$build" ]; then
  scripts/build-android.sh >/dev/null
  (cd android && ./gradlew -q assembleDebug)
fi
cargo build -q -p donut-testsshd

out="target/monkey/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out"
work=$(mktemp -d "${TMPDIR:-/tmp}/donut-android-monkey.XXXXXX")
sshd_pid="" monkey_running=""
cleanup() {
  if [ -n "$monkey_running" ]; then "$adb" shell pkill -f com.android.commands.monkey >/dev/null 2>&1 || true; fi
  [ -n "$sshd_pid" ] && kill "$sshd_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

target/debug/donut-testsshd --port 0 --scenario default --sandbox "$work/sandbox" >"$work/sshd.log" 2>&1 & sshd_pid=$!; disown
for _ in $(seq 100); do grep -q '^pin ' "$work/sshd.log" 2>/dev/null && break; sleep 0.1; done
pin=$(sed -n 's/^pin //p' "$work/sshd.log")
port=$(sed -n 's/^listening .*://p' "$work/sshd.log")
[ -n "$pin" ] || { echo "testsshd did not start"; cat "$work/sshd.log"; exit 1; }

"$adb" install -r -t android/app/build/outputs/apk/debug/app-debug.apk >/dev/null
"$adb" shell am force-stop "$pkg"
"$adb" logcat -c
"$adb" logcat -b crash -c 2>/dev/null || true
# The one host (TestHooks: DEBUG builds only), no lock, no stale focus pin. The JSON has no single
# quotes, so it survives the device shell inside them.
seed_json="[{\"id\":\"11111111-2222-3333-4444-555555555555\",\"name\":\"testsshd (dev)\",\"host\":\"10.0.2.2\",\"port\":$port,\"user\":\"tyler\",\"pin\":\"$pin\",\"useMosh\":true}]"
"$adb" shell "am start -W -n $pkg/dev.donut.MainActivity --es DONUT_SEED_HOSTS '$seed_json' --es DONUT_NO_LOCK 1 --es DONUT_TEST_CLEAR_FOCUS 1" >/dev/null
sleep 3
pid_before=$("$adb" shell pidof "$pkg" | tr -d '\r' || true)
[ -n "$pid_before" ] || { echo "the app didn't start"; exit 1; }

events=$(awk "BEGIN{print int($minutes*60*1000/$throttle)}")
echo "monkey: $events events, throttle ${throttle} ms, seed $seed, on $serial (testsshd :$port)"
# No system keys (Home, power, volume, calls): the app's own UI, Back included (nav keys).
monkey_running=1
set +e
"$adb" shell monkey -p "$pkg" -s "$seed" --throttle "$throttle" --pct-syskeys 0 --pct-appswitch 2 \
  -v -v "$events" >"$out/monkey.log" 2>&1
code=$?
set -e
monkey_running=""

"$adb" logcat -d -b crash >"$out/crash.log" 2>/dev/null || true
"$adb" logcat -d >"$out/logcat.log" 2>/dev/null || true
pid_after=$("$adb" shell pidof "$pkg" | tr -d '\r' || true)
{
  echo "seed $seed, $events events, throttle $throttle ms, $minutes min, on $serial"
  echo "monkey exit $code; app pid $pid_before before, ${pid_after:-none} after"
} >"$out/report.txt"

problems=()
[ "$code" -eq 0 ] || problems+=("monkey exited $code")
grep -q "Monkey aborted" "$out/monkey.log" && problems+=("monkey aborted")
grep -qE "// CRASH: $pkg|// NOT RESPONDING: $pkg" "$out/monkey.log" && problems+=("$(grep -m1 -E "// (CRASH|NOT RESPONDING): $pkg" "$out/monkey.log")")
grep -q "Process: $pkg" "$out/crash.log" && problems+=("a crash in the crash buffer")
grep -q "Events injected: $events" "$out/monkey.log" || problems+=("not every event was injected ($(grep -m1 'Events injected' "$out/monkey.log" || echo none))")
# The process may be gone at the end without a crash (the monkey's Back left the app and the
# system reclaimed it), so a missing or new pid alone isn't a failure; a crash above is.
if [ ${#problems[@]} -gt 0 ]; then
  printf '%s\n' "${problems[@]}" >>"$out/report.txt"
  echo "FAILED (seed $seed, replay with --seed $seed): ${problems[*]}"
  echo "report: $out/"
  grep -m1 -A20 "// CRASH" "$out/monkey.log" || grep -m1 -A20 "FATAL EXCEPTION" "$out/crash.log" || true
  exit 1
fi
echo "passed: $events events, seed $seed (report: $out/)"
