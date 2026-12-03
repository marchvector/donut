#!/usr/bin/env bash
# End-to-end UI tests: the real app in an iOS simulator against tools/testsshd (fake hc, SFTP
# sandbox, real mosh-server) and a tiny local web server for port forwarding.
# Usage: scripts/ios-ui-tests.sh [simulator-udid]   (default: first booted iPhone)
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"
dev="${1:-$(xcrun simctl list devices booted | grep -E 'iPhone' | grep -oE '[0-9A-F-]{36}' | head -1)}"
[ -n "$dev" ] || { echo "boot an iPhone simulator first"; exit 1; }
command -v mosh-server >/dev/null || { echo "needs mosh-server (brew install mosh)"; exit 1; }

scripts/build-ios.sh >/dev/null
cargo build -q -p donut-testsshd

work=$(mktemp -d)
pids=()
cleanup() { for p in "${pids[@]:-}"; do kill "$p" 2>/dev/null || true; done; rm -rf "$work"; }
trap cleanup EXIT

port=$((30000 + RANDOM % 20000))
target/debug/donut-testsshd "$port" >"$work/sshd.log" 2>&1 & pids+=($!)
mkdir -p "$work/www" && echo '<h1>donut tunnel ok</h1>' >"$work/www/index.html"
python3 -m http.server 8765 --bind 127.0.0.1 -d "$work/www" >"$work/http.log" 2>&1 & pids+=($!)
for _ in $(seq 50); do grep -q '^pin ' "$work/sshd.log" 2>/dev/null && break; sleep 0.1; done
pin=$(sed -n 's/^pin //p' "$work/sshd.log")
[ -n "$pin" ] || { echo "testsshd did not start"; cat "$work/sshd.log"; exit 1; }

(cd ios && xcodegen generate -q)
TEST_RUNNER_DONUT_TEST_PORT="$port" TEST_RUNNER_DONUT_TEST_PIN="$pin" \
xcodebuild test -project ios/Donut.xcodeproj -scheme Donut -destination "id=$dev" \
  -derivedDataPath ios/build ${XCODEBUILD_EXTRA:-} 2>&1 | tee "$work/test.log" | grep -E "Test Case .*(passed|failed)|error:|\*\* TEST" || true
grep -q '\*\* TEST SUCCEEDED' "$work/test.log"
