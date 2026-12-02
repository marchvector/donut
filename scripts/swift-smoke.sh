#!/usr/bin/env bash
# Compiles the generated Swift bindings + ios/Donut/Core on macOS and drives tools/testsshd.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p donut-ffi -p donut-testsshd
out=target/swift-smoke; rm -rf "$out"; mkdir -p "$out"
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib --language swift --out-dir "$out"
port=$((20000 + RANDOM % 10000))
target/debug/donut-testsshd "$port" > "$out/sshd.log" 2>&1 &
pid=$!; trap 'kill $pid 2>/dev/null' EXIT
sleep 0.5
pin=$(sed -n 's/^pin //p' "$out/sshd.log")
swiftc -O -module-name DonutSmoke -Xcc -fmodule-map-file="$out/donut_ffiFFI.modulemap" -I "$out" \
  "$out/donut_ffi.swift" ios/Donut/Core/DeviceKey.swift ios/CoreSmoke/main.swift \
  -L target/debug -ldonut_ffi -o "$out/smoke" 2>&1 | grep -v "^$" || true
DYLD_LIBRARY_PATH=target/debug "$out/smoke" "$port" "$pin"
