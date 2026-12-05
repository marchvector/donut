#!/usr/bin/env bash
# Overnight soak (#28): eight tabs streaming the `soak` scenario through udp-chaos for hours,
# with the process's memory, CPU and idle wakeups recorded over time into a CSV and a report.
#
# Usage: scripts/soak.sh [--ios [UDID] | --core] [--hours H | --minutes M | --seconds S | --smoke]
#                        [--chaos PROFILE] [--seed N] [--tabs N] [--interval S]
#                        [--max-growth-mb N] [--out DIR]
#   --ios      (default) the real app in a booted simulator: the XCUITest testInSoakEightStreamingTabs
#              opens 7 agents + Shell against testsshd --scenario soak --mosh-chaos PROFILE and
#              keeps switching tabs; the app process (Donut.app in that simulator) is sampled.
#   --core     no simulator: tools/soak (donut-soak) drives N real mosh-server sessions of the same
#              scenario through udp-chaos with the app's own mosh client + terminal; it is sampled.
#   --smoke    3 minutes, 5 s samples (CI). Default length: 8 hours, 30 s samples.
#   --chaos    udp-chaos profile (docs/TESTING.md), default lossy:rate=0.1
#   --max-growth-mb  fail when memory grows more than this from warm-up to the end (default 64 core, 150 ios)
#   --out      report dir (default target/soak/<mode>-<timestamp>): samples.csv, report.md, memory.svg, run.log
# Exits non-zero when the run failed, the process crashed or restarted, or memory grew past the cap.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"

mode=ios dev="" secs=$((8 * 3600)) interval=30 chaos="lossy:rate=0.1" seed=1 tabs=8 growth="" out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ios) mode=ios; shift; if [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; then dev="$1"; shift; fi ;;
    --core) mode=core; shift ;;
    --hours) secs=$(awk "BEGIN{print int($2*3600)}"); shift 2 ;;
    --minutes) secs=$(awk "BEGIN{print int($2*60)}"); shift 2 ;;
    --seconds) secs="$2"; shift 2 ;;
    --smoke) secs=180; interval=5; shift ;;
    --chaos) chaos="$2"; shift 2 ;;
    --seed) seed="$2"; shift 2 ;;
    --tabs) tabs="$2"; shift 2 ;;
    --interval) interval="$2"; shift 2 ;;
    --max-growth-mb) growth="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    *) echo "unknown argument $1"; exit 2 ;;
  esac
done
[ -n "$growth" ] || { [ "$mode" = core ] && growth=64 || growth=150; }
out="${out:-target/soak/$mode-$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$out"
csv="$out/samples.csv"
log="$out/run.log"
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

runner=""
cleanup() { [ -n "$runner" ] && kill "$runner" 2>/dev/null || true; }
trap cleanup EXIT

if [ "$mode" = core ]; then
  cargo build -q --release -p donut-soak
  target/release/donut-soak --tabs "$tabs" --seconds "$secs" --chaos "$chaos" --seed "$seed" \
    --interval "$(( interval > 10 ? interval : 10 ))" >"$log" 2>&1 & runner=$!
  find_pid() { sed -n 's/^ready pid \([0-9][0-9]*\).*/\1/p' "$log" | head -1; }
else
  dev="${dev:-$(xcrun simctl list devices booted | grep -E 'iPhone' | grep -oE '[0-9A-F-]{36}' | head -1)}"
  [ -n "$dev" ] || { echo "boot an iPhone simulator first"; exit 1; }
  # The test's own deadline; the UI runner adds setup time around it.
  TEST_RUNNER_DONUT_SOAK_SECONDS="$secs" TEST_RUNNER_DONUT_SOAK_SEED="$seed" \
  DONUT_TESTSSHD_FLAGS="--mosh-chaos $chaos --chaos-seed $seed" \
    scripts/ios-ui-tests.sh "$dev" --scenario soak --only testInSoakEightStreamingTabs >"$log" 2>&1 & runner=$!
  # The app as the simulator runs it: <device>/data/Containers/Bundle/Application/<uuid>/Donut.app/Donut.
  find_pid() { pgrep -f "Devices/$dev/data/Containers/Bundle/Application/[^ ]*/Donut.app/Donut" | head -1 || true; }
fi

# One row per interval while the runner lives. A pid that changes or vanishes mid-run is a crash.
echo "time,elapsed_s,pid,rss_kb,cpu_pct,cpu_time_s,idle_wakeups,threads" >"$csv"
t0=$(date +%s)
echo "soak: $mode for ${secs}s, chaos $chaos, seed $seed, samples every ${interval}s -> $out"
while kill -0 "$runner" 2>/dev/null; do
  next=$(( $(date +%s) + interval ))
  pid=$(find_pid)
  if [ -n "$pid" ] && ps -p "$pid" >/dev/null 2>&1; then
    read -r rss cpu ctime <<<"$(ps -o rss=,%cpu=,time= -p "$pid" | awk '{print $1, $2, $3}')"
    # cputime [[dd-]hh:]mm:ss.xx → seconds
    csec=$(echo "$ctime" | awk -F'[-:]' '{s=0; for (i=1;i<=NF;i++) s=s*60+$i; if (NF==4) s=$1*86400+$2*3600+$3*60+$4; print s}')
    idlew="" th=""
    if [ "$(uname)" = Darwin ]; then
      read -r idlew th <<<"$(top -l 2 -s 1 -pid "$pid" -stats idlew,th 2>/dev/null | tail -1 | awk '{print $1, $2}')" || true
    else
      th=$(ls "/proc/$pid/task" 2>/dev/null | wc -l | tr -d ' ')
    fi
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ),$(( $(date +%s) - t0 )),$pid,$rss,$cpu,$csec,$idlew,$th" >>"$csv"
  else
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ),$(( $(date +%s) - t0 )),,,,,," >>"$csv"
  fi
  while [ "$(date +%s)" -lt "$next" ] && kill -0 "$runner" 2>/dev/null; do sleep 1; done
done
set +e
wait "$runner"; status=$?
runner=""
set -e

python3 -I scripts/soak-report.py "$csv" --out "$out" --run-status "$status" --max-growth-mb "$growth" \
  --title "donut soak ($mode, $chaos, seed $seed, ${secs}s)" --log "$log"
