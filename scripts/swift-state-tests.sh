#!/usr/bin/env bash
# The iOS app's stored state and push routing, on macOS (#26): HostStore loads every saved
# format (ios/StateTests/fixtures), push taps for deleted hosts go nowhere, and the device key
# recovers from a missing or corrupted Keychain item. Compiles the app's own sources.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p donut-ffi
out=target/swift-state; rm -rf "$out"; mkdir -p "$out"
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib --language swift --out-dir "$out"
swiftc -D DEBUG -module-name DonutState -Xcc -fmodule-map-file="$out/donut_ffiFFI.modulemap" -I "$out" \
  "$out/donut_ffi.swift" ios/Donut/Hosts/HostStore.swift ios/Donut/Core/DeviceKey.swift ios/Donut/Core/PushRoute.swift \
  ios/StateTests/main.swift -L target/debug -ldonut_ffi -o "$out/state"
DYLD_LIBRARY_PATH=target/debug "$out/state" ios/StateTests/fixtures
