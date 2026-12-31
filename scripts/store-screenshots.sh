#!/usr/bin/env bash
# Store screenshots (#56): the hero screens of the real app against tools/testsshd's `store`
# scenario, in light and dark, one simulator / emulator profile at a time. Raw shots land in
# store/screenshots/raw/<platform>/<device>/<appearance>/NN-name.png; scripts/store-frame.py
# turns them into the store sizes with captions. docs/STORE-SCREENSHOTS.md.
#
# Usage: scripts/store-screenshots.sh [ios|android|all] [--device NAME]... [--appearance LIST]
#                                     [--serial SERIAL] [--scenario NAME] [--no-build] [--frame]
#   ios|android|all   which platform(s) (default: all).
#   --device NAME     iOS: a simulator by name (repeatable; default "iPhone 17 Pro Max" and
#                     "iPad Pro 13-inch (M5)": the 6.9" and 13" sizes). An available one is used,
#                     or one is created. Android: a display profile (repeatable; default phone,
#                     tablet7, tablet10): phone is the emulator as it is, tablet7 / tablet10 resize
#                     its display with `wm size` / `wm density` (put back afterwards).
#                     A name that isn't an Android profile counts for iOS, and the reverse.
#   --appearance LIST light,dark (default), or one of them.
#   --serial SERIAL   the Android emulator (default: $ANDROID_SERIAL, else the only one adb lists).
#   --scenario NAME   the testsshd scenario (default: store). Any other also works: the tests are
#                     forced on with STORE_SHOTS=1 / donutStoreShots=1.
#   --no-build        skip the Rust core / bindings build (scripts/build-ios.sh, build-android.sh).
#   --frame           run scripts/store-frame.py over the raw shots afterwards.
#
# Laptop rules: scripts/loadguard.sh before every heavy step, everything under nice, cargo -j$STORE_JOBS,
# Gradle --max-workers=$STORE_JOBS (STORE_JOBS, default 4), one device at a time. Only what this script started is stopped: its
# testsshd, the simulators it booted, its status bar override, demo mode if it turned it on, and
# a display size / density it set. Re-running with no app change gives the same images, as far
# as the scenario's own clock allows (testsshd gets a fixed port so the host row doesn't move).
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-4}"
adb="$ANDROID_HOME/platform-tools/adb"
jobs="${STORE_JOBS:-4}"

platform=all
ios_devices=()
android_profiles=()
appearances="light,dark"
serial="${ANDROID_SERIAL:-}"
scenario=store
build=1
frame=""
while [ $# -gt 0 ]; do
  case "$1" in
    ios|android|all) platform="$1"; shift ;;
    --device) case "$2" in phone|tablet7|tablet10) android_profiles+=("$2") ;; *) ios_devices+=("$2") ;; esac; shift 2 ;;
    --device=*) d="${1#--device=}"; case "$d" in phone|tablet7|tablet10) android_profiles+=("$d") ;; *) ios_devices+=("$d") ;; esac; shift ;;
    --appearance) appearances="$2"; shift 2 ;;
    --appearance=*) appearances="${1#--appearance=}"; shift ;;
    --serial) serial="$2"; shift 2 ;;
    --scenario) scenario="$2"; shift 2 ;;
    --no-build) build=""; shift ;;
    --frame) frame=1; shift ;;
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
    *) echo "unknown argument $1"; exit 2 ;;
  esac
done
for a in $(echo "$appearances" | tr ',' ' '); do
  case "$a" in light|dark) ;; *) echo "--appearance: light, dark or light,dark (not $a)"; exit 2 ;; esac
done
[ ${#ios_devices[@]} -eq 0 ] && ios_devices=("iPhone 17 Pro Max" "iPad Pro 13-inch (M5)")
[ ${#android_profiles[@]} -eq 0 ] && android_profiles=(phone tablet7 tablet10)
want_ios=""; want_android=""
case "$platform" in ios) want_ios=1 ;; android) want_android=1 ;; all) want_ios=1; want_android=1 ;; esac

scenario_file="tools/testsshd/scenarios/$scenario.json"
[ -f "$scenario_file" ] || { echo "no scenario $scenario_file"; exit 1; }
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

# The agent whose chat transcript is shot: STORE_CHAT_AGENT, else the scenario's first blocked
# terminal with a Claude session (a transcript, with one-tap answers under it), else its first
# with a session, else its first blocked one, else t1.
chat_agent="${STORE_CHAT_AGENT:-$(python3 -I - "$scenario_file" <<'PY' || echo t1
import json, sys
try:
    terms = [t for t in json.load(open(sys.argv[1])).get("hc", {}).get("terminals", []) if isinstance(t, dict) and t.get("address")]
except Exception:
    terms = []
def blocked(t):
    s = t.get("status")
    return (s.get("state") if isinstance(s, dict) else s) == "blocked"
def session(t):
    return "claude.session" in (t.get("labels") or {})
pick = next((t for t in terms if blocked(t) and session(t)), None) or next((t for t in terms if session(t)), None) \
    or next((t for t in terms if blocked(t)), None)
print(pick["address"] if pick else "t1")
PY
)}"
host_name="${STORE_HOST_NAME:-devbox}"
echo "scenario $scenario, chat agent $chat_agent, appearances $appearances"

guard() { "$root/scripts/loadguard.sh"; }

work=$(mktemp -d "${TMPDIR:-/tmp}/donut-store-shots.XXXXXX")
pids=()
booted=()
overridden=()
demo_on=""
demo_prev=""
wm_changed=""
snoozed=()
cleanup() {
  set +e
  for p in "${pids[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done
  for d in "${overridden[@]:-}"; do [ -n "$d" ] && xcrun simctl status_bar "$d" clear 2>/dev/null; done
  # Only the simulators this script booted.
  for d in "${booted[@]:-}"; do [ -n "$d" ] && xcrun simctl shutdown "$d" 2>/dev/null; done
  if [ -n "$wm_changed" ]; then "$adb" shell wm size reset >/dev/null 2>&1; "$adb" shell wm density reset >/dev/null 2>&1; fi
  for k in "${snoozed[@]:-}"; do [ -n "$k" ] && "$adb" shell "cmd notification unsnooze '$k'" >/dev/null 2>&1; done
  if [ -n "$demo_on" ]; then
    "$adb" shell am broadcast -a com.android.systemui.demo -e command exit >/dev/null 2>&1
    "$adb" shell settings put global sysui_demo_allowed "${demo_prev:-0}" >/dev/null 2>&1
  fi
  if [ -n "${DONUT_UI_LOGS:-}" ]; then mkdir -p "$DONUT_UI_LOGS" && cp "$work"/*.log "$DONUT_UI_LOGS"/ 2>/dev/null; fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

guard
nice -n 10 cargo build -q -j"$jobs" -p donut-testsshd

# testsshd on a fixed port (STORE_SSHD_PORT, default 47022) so the host's address is the same on
# every run; a busy port falls back to any free one.
port_free() { python3 -I -c 'import socket,sys; s=socket.socket(); s.bind(("127.0.0.1", int(sys.argv[1])))' "$1" 2>/dev/null; }
want_port="${STORE_SSHD_PORT:-47022}"
port_free "$want_port" || { echo "port $want_port is busy: testsshd takes any free port (the host row's address will differ)"; want_port=0; }
mkdir -p "$work/sandbox"
nice -n 10 target/debug/donut-testsshd --port "$want_port" --scenario "$scenario" --sandbox "$work/sandbox" >"$work/sshd.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q '^pin ' "$work/sshd.log" 2>/dev/null && break; sleep 0.1; done
pin=$(sed -n 's/^pin //p' "$work/sshd.log")
port=$(sed -n 's/^listening .*://p' "$work/sshd.log")
[ -n "$pin" ] || { echo "testsshd did not start"; cat "$work/sshd.log"; exit 1; }
# The sandbox as testsshd and its SFTP server see it (canonical: /private/var/... on macOS).
sandbox_real=$(cd "$work/sandbox" && pwd -P)
echo "testsshd: $scenario on port $port"

failed=()
raw="$root/store/screenshots/raw"

# ---------------------------------------------------------------- iOS

# A simulator by name, as scripts/ios-ui-tests.sh: an available one whose name starts with NAME
# (newest OS first), or a new one of the first device type that matches.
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

# Only this build may answer donut:// links (scripts/ios-ui-tests.sh explains).
app_id=$(sed -nE 's/^ *PRODUCT_BUNDLE_IDENTIFIER: (co\.[a-z.]*donut)$/\1/p' ios/project.yml | head -1)
drop_other_donut_apps() {
  local d="$1" p id
  for p in "$HOME/Library/Developer/CoreSimulator/Devices/$d/data/Containers/Bundle/Application"/*/*.app; do
    [ -f "$p/Info.plist" ] || continue
    grep -q '"donut"' <<<"$(plutil -extract CFBundleURLTypes json -o - "$p/Info.plist" 2>/dev/null)" || continue
    id=$(plutil -extract CFBundleIdentifier raw -o - "$p/Info.plist")
    [ "$id" = "$app_id" ] && continue
    echo "uninstalling $id from $d: it also claims donut:// and would take the tests' links"
    xcrun simctl uninstall "$d" "$id" || true
  done
}

# "iPad Pro 13-inch (M5)" → iPad-Pro-13-inch-M5 (the raw folder; store-frame.py picks the store
# size from it: iPad → 13", anything else → iPhone 6.9").
slug() { echo "$1" | sed -E 's/[^A-Za-z0-9]+/-/g; s/^-+//; s/-+$//'; }

# The attachments of one result bundle (store.<appearance>.<NN-name>) into raw/ios/<device>/.
extract_attachments() {
  local bundle="$1" dest="$2" out
  out="$work/attachments-$(basename "$dest")"
  rm -rf "$out" && mkdir -p "$out"
  xcrun xcresulttool export attachments --path "$bundle" --output-path "$out" >"$work/xcresult-$(basename "$dest").log" 2>&1 || return 1
  python3 -I - "$out" "$dest" <<'PY'
import json, os, re, shutil, sys
out, dest = sys.argv[1], sys.argv[2]
n = 0
for test in json.load(open(os.path.join(out, "manifest.json"))):
    for a in test.get("attachments", []):
        # Xcode puts "_<n>_<UUID>" after the first dot: store.dark_0_<UUID>.01-needs-you.
        m = re.search(r"store\.(light|dark)(?:_\d+_[0-9A-Fa-f-]+)?\.(\d\d-[a-z0-9-]+)", a.get("suggestedHumanReadableName", ""))
        if not m:
            continue
        d = os.path.join(dest, m.group(1))
        os.makedirs(d, exist_ok=True)
        shutil.copyfile(os.path.join(out, a["exportedFileName"]), os.path.join(d, m.group(2) + ".png"))
        n += 1
print(n)
PY
}

run_ios() {
  [ -n "$build" ] && { guard; nice -n 10 scripts/build-ios.sh >/dev/null; }
  local only=()
  while read -r t; do only+=("-only-testing:DonutUITests/DonutUITests/$t"); done \
    < <(grep -ho 'func testStore[A-Za-z0-9_]*' ios/DonutUITests/*.swift | sed 's/^func //' | sort -u)
  [ ${#only[@]} -gt 0 ] || { echo "no testStore tests in ios/DonutUITests"; failed+=("ios(no tests)"); return; }
  (cd ios && xcodegen generate -q)
  guard
  nice -n 10 xcodebuild build-for-testing -project ios/Donut.xcodeproj -scheme Donut \
    -destination "generic/platform=iOS Simulator" -derivedDataPath ios/build ${XCODEBUILD_EXTRA:-} >"$work/ios-build.log" 2>&1 \
    || { grep -E "error:" "$work/ios-build.log" | head -20; echo "iOS build failed"; failed+=("ios(build)"); return; }

  local name udid label bundle direct dest n
  for name in "${ios_devices[@]}"; do
    udid=$(resolve_device "$name") || { echo "no simulator for \"$name\" (xcrun simctl list devicetypes)"; failed+=("ios:$name(no simulator)"); continue; }
    label=$(slug "$name")
    echo "== iOS $name ($udid)"
    guard
    local we_booted=""
    if ! grep -q "$udid" <<<"$(xcrun simctl list devices booted)"; then
      xcrun simctl boot "$udid" && booted+=("$udid") && we_booted=1
      xcrun simctl bootstatus "$udid" >/dev/null
    fi
    # The full software keyboard (the terminal's key bar is its accessory), as ios-ui-tests.sh.
    xcrun simctl spawn "$udid" defaults write com.apple.keyboard.preferences AutomaticMinimizationEnabled -bool false || true
    xcrun simctl spawn "$udid" defaults write com.apple.keyboard.preferences HardwareKeyboardLastSeen -bool false || true
    # No first-run "slide to type" tip over the keyboard (the terminal shot keeps the keyboard up).
    xcrun simctl spawn "$udid" defaults write com.apple.keyboard.preferences DidShowContinuousPathIntroduction -bool true || true
    drop_other_donut_apps "$udid"
    # The store's clean status bar.
    xcrun simctl status_bar "$udid" override --time 9:41 --dataNetwork wifi --wifiMode active --wifiBars 3 \
      --cellularMode active --cellularBars 4 --batteryState charged --batteryLevel 100 2>/dev/null && overridden+=("$udid") || true

    bundle="$work/ios-$label.xcresult"
    direct="$work/direct-$label"
    dest="$raw/ios/$label"
    rm -rf "$bundle" "$direct" "$dest"
    guard
    TEST_RUNNER_DONUT_TEST_PORT="$port" TEST_RUNNER_DONUT_TEST_PIN="$pin" TEST_RUNNER_DONUT_SCENARIO="$scenario" \
    TEST_RUNNER_DONUT_TEST_SANDBOX="$sandbox_real" TEST_RUNNER_STORE_SHOTS=1 TEST_RUNNER_STORE_APPEARANCES="$appearances" \
    TEST_RUNNER_STORE_CHAT_AGENT="$chat_agent" TEST_RUNNER_STORE_HOST_NAME="$host_name" TEST_RUNNER_STORE_SHOTS_OUT="$direct" \
    nice -n 10 xcodebuild test-without-building -project ios/Donut.xcodeproj -scheme Donut -destination "id=$udid" \
      -derivedDataPath ios/build -resultBundlePath "$bundle" "${only[@]}" ${XCODEBUILD_EXTRA:-} >"$work/ios-test-$label.log" 2>&1 || true
    grep -E "Test Case .*(passed|failed|skipped)|error:" "$work/ios-test-$label.log" || true
    grep -qE '\*\* TEST (EXECUTE )?SUCCEEDED' "$work/ios-test-$label.log" || failed+=("ios:$name")

    # The attachments from the result bundle; what it lacks (an older xcresulttool), from the
    # PNGs the test also wrote directly.
    mkdir -p "$dest"
    n=$(extract_attachments "$bundle" "$dest" || echo 0)
    if [ -d "$direct" ]; then
      (cd "$direct" && find . -name '*.png' | while read -r f; do
        [ -f "$dest/$f" ] || { mkdir -p "$dest/$(dirname "$f")"; cp "$f" "$dest/$f"; }
      done)
    fi
    echo "   $(find "$dest" -name '*.png' | grep -c . || true) shots in store/screenshots/raw/ios/$label ($n from the result bundle)"

    if [ -n "$we_booted" ]; then
      xcrun simctl status_bar "$udid" clear 2>/dev/null || true
      xcrun simctl shutdown "$udid" 2>/dev/null || true
    fi
  done
}

# ---------------------------------------------------------------- Android

dev_out=/data/local/tmp/donut-store-shots # StoreScreenshotsUITests.DEVICE_OUT

# The display of a profile: "<width>x<height> <density>" in pixels / dpi, or "" for the
# emulator as it is. 7" is a sw600dp tablet, 10" a sw800dp one, both portrait.
profile_display() {
  case "$1" in
    phone) echo "" ;;
    tablet7) echo "1200x1920 320" ;;
    tablet10) echo "1600x2560 320" ;;
  esac
}

run_android() {
  if [ -z "$serial" ]; then
    serial=$("$adb" devices | awk 'NR > 1 && $2 == "device" { print $1 }')
    [ "$(echo "$serial" | grep -c .)" = 1 ] || { echo "pick a device with --serial (adb devices: ${serial:-none})"; failed+=("android(no device)"); return; }
  fi
  "$adb" -s "$serial" get-state >/dev/null 2>&1 || { echo "no device $serial (boot the emulator first)"; failed+=("android(no device)"); return; }
  export ANDROID_SERIAL="$serial"

  if [ -n "$build" ]; then guard; nice -n 10 scripts/build-android.sh >/dev/null; fi
  guard
  (cd android && nice -n 10 ./gradlew -q --max-workers="$jobs" assembleDebug assembleDebugAndroidTest) \
    || { echo "Android build failed"; failed+=("android(build)"); return; }

  # A clean status bar: SystemUI demo mode (only turned off again if this script turned it on).
  demo_prev=$("$adb" shell settings get global sysui_demo_allowed | tr -d '\r')
  [ "$demo_prev" = null ] && demo_prev=0
  "$adb" shell settings put global sysui_demo_allowed 1
  demo_on=1
  # Applied again after a display change. SystemUI re-inflates its status bar then, and in demo
  # mode every re-inflation adds another demo wifi icon (two at one resize, three at two), which
  # sending the state again doesn't remove: leaving demo mode and entering it afresh does.
  demo_status() {
    local demo="am broadcast -a com.android.systemui.demo -e command"
    "$adb" shell "$demo exit" >/dev/null
    "$adb" shell "$demo enter" >/dev/null
    "$adb" shell "$demo clock -e hhmm 0941" >/dev/null
    "$adb" shell "$demo battery -e level 100 -e plugged false" >/dev/null
    # "fully": no "!" for a wifi without internet. The emulator's mobile network shows as a
    # half-full 3G whatever level is asked, so it is hidden.
    "$adb" shell "$demo network -e wifi show -e level 4 -e fully true" >/dev/null
    "$adb" shell "$demo network -e mobile hide" >/dev/null
    "$adb" shell "$demo notifications -e visible false" >/dev/null
  }
  demo_status
  # Android 16+ ignores the demo "notifications" command: snooze what is posted now (e.g. Safety
  # Center's "no screen lock" shield) for an hour; unsnoozed again on exit.
  local key
  while read -r key; do
    case "$key" in "" | *"'"*) continue ;; esac
    "$adb" shell "cmd notification snooze --for 3600000 '$key'" >/dev/null 2>&1 && snoozed+=("$key")
  done < <("$adb" shell dumpsys notification --noredact | tr -d '\r' | sed -n 's/.*NotificationRecord(.* key=\([^:]*\): Notification.*/\1/p' | sort -u)

  local profile disp dest log
  for profile in "${android_profiles[@]}"; do
    disp=$(profile_display "$profile")
    echo "== Android $profile on $serial${disp:+ (display $disp)}"
    if [ -n "$disp" ]; then
      "$adb" shell wm size "${disp% *}"
      "$adb" shell wm density "${disp#* }"
      wm_changed=1
      sleep 3 # the launcher and SystemUI relayout
      demo_status
    fi
    "$adb" shell rm -rf "$dev_out"
    log="$work/android-$profile.log"
    guard
    (cd android && nice -n 10 ./gradlew --max-workers="$jobs" connectedDebugAndroidTest \
      "-Pandroid.testInstrumentationRunnerArguments.class=dev.donut.StoreScreenshotsUITests" \
      "-Pandroid.testInstrumentationRunnerArguments.donutScenario=$scenario" \
      "-Pandroid.testInstrumentationRunnerArguments.donutStoreShots=1" \
      "-Pandroid.testInstrumentationRunnerArguments.donutStoreAppearances=$appearances" \
      "-Pandroid.testInstrumentationRunnerArguments.donutStoreChatAgent=$chat_agent" \
      "-Pandroid.testInstrumentationRunnerArguments.donutStoreHostName=$host_name" \
      "-Pandroid.testInstrumentationRunnerArguments.donutHost=10.0.2.2" \
      "-Pandroid.testInstrumentationRunnerArguments.donutPort=$port" \
      "-Pandroid.testInstrumentationRunnerArguments.donutPin=$pin" \
      "-Pandroid.testInstrumentationRunnerArguments.donutSandbox=$sandbox_real") >"$log" 2>&1 \
      || { grep -E "FAILED|AssertionError|store screenshots|not reached" "$log" | head -30; failed+=("android:$profile"); }
    dest="$raw/android/$profile"
    rm -rf "$dest" && mkdir -p "$dest"
    "$adb" pull "$dev_out/." "$dest" >/dev/null 2>&1 || true
    "$adb" shell rm -rf "$dev_out"
    echo "   $(find "$dest" -name '*.png' | grep -c . || true) shots in store/screenshots/raw/android/$profile"
    if [ -n "$disp" ]; then
      "$adb" shell wm size reset
      "$adb" shell wm density reset
      wm_changed=""
    fi
  done
}

[ -n "$want_ios" ] && run_ios
[ -n "$want_android" ] && run_android

if [ -n "$frame" ]; then
  py=python3
  [ -x store/.venv/bin/python ] && py=store/.venv/bin/python
  "$py" -I scripts/store-frame.py || failed+=("frame")
fi

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED: ${failed[*]} (DONUT_UI_LOGS=DIR keeps the logs)"
  exit 1
fi
echo "raw shots: store/screenshots/raw (scripts/store-frame.py frames them)"
