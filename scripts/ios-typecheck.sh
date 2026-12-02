#!/usr/bin/env bash
# Typechecks the iOS app against the iOS Simulator SDK using host-generated bindings.
# Needs only Xcode: no Rust iOS targets (those are for linking, see build-ios.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p donut-ffi
out=target/swift-bindings; mkdir -p "$out"
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib --language swift --out-dir "$out"
swiftc -typecheck -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" -target arm64-apple-ios17.0-simulator \
  -module-name Donut -Xcc -fmodule-map-file="$out/donut_ffiFFI.modulemap" -I "$out" \
  "$out/donut_ffi.swift" $(find ios/Donut -name '*.swift')
echo "ios typecheck ok"
