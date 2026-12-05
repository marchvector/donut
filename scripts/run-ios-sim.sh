#!/usr/bin/env bash
# Builds the Rust core + app, installs into a booted iPhone simulator, optionally opens a route.
# Usage: scripts/run-ios-sim.sh [donut://host/<uuid>[/shell|/agent/<addr>]]
# Team signing (project.yml) also signs simulator builds; unsigned ones get keychain error -34018.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup)/bin:$HOME/.cargo/bin:$PATH"
scripts/build-ios.sh >/dev/null
(cd ios && xcodegen generate -q && xcodebuild -project Donut.xcodeproj -scheme Donut \
  -destination 'generic/platform=iOS Simulator' -derivedDataPath build build -quiet)
dev=$(xcrun simctl list devices booted | grep -oE '[0-9A-F-]{36}' | head -1)
[ -n "$dev" ] || { echo "boot a simulator first (xcrun simctl boot <id>)"; exit 1; }
xcrun simctl terminate "$dev" com.marchvector.donut 2>/dev/null || true
xcrun simctl install "$dev" ios/build/Build/Products/Debug-iphonesimulator/Donut.app
if [ $# -gt 0 ]; then xcrun simctl launch "$dev" com.marchvector.donut --open-url "$1"; else xcrun simctl launch "$dev" com.marchvector.donut; fi
