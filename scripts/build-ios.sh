#!/usr/bin/env bash
# Builds DonutCore.xcframework + Swift bindings into ios/Generated. Needs rustup iOS targets.
set -euo pipefail
cd "$(dirname "$0")/.."
for t in aarch64-apple-ios aarch64-apple-ios-sim; do cargo build -p donut-ffi --release --target "$t"; done
cargo build -p donut-ffi
out=ios/Generated; rm -rf "$out"; mkdir -p "$out/headers"
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib \
  --language swift --out-dir "$out/bindings"
cp "$out/bindings/donut_ffiFFI.h" "$out/headers/"
cp "$out/bindings/donut_ffiFFI.modulemap" "$out/headers/module.modulemap"
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libdonut_ffi.a -headers "$out/headers" \
  -library target/aarch64-apple-ios-sim/release/libdonut_ffi.a -headers "$out/headers" \
  -output "$out/DonutCore.xcframework"
cp "$out/bindings/donut_ffi.swift" "$out/DonutCore.swift"
echo "ios/Generated ready"
