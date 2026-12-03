#!/usr/bin/env bash
# Compiles the generated Swift bindings + ios/Donut/Core on macOS and drives tools/testsshd.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p donut-ffi -p donut-testsshd
out=target/swift-smoke; rm -rf "$out"; mkdir -p "$out"
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib --language swift --out-dir "$out"
port=$((20000 + RANDOM % 10000))
target/debug/donut-testsshd "$port" > "$out/sshd.log" 2>&1 &
pid=$!
# A host whose TCP connections die after 2 s (#23: what a long background does to them).
target/debug/donut-testsshd --port 0 --drop-after 2 --sandbox "$out/drop-sandbox" > "$out/sshd-drop.log" 2>&1 &
dpid=$!; trap 'kill $pid $dpid 2>/dev/null' EXIT
sleep 0.5
pin=$(sed -n 's/^pin //p' "$out/sshd.log")
for _ in $(seq 50); do grep -q '^pin ' "$out/sshd-drop.log" && break; sleep 0.1; done
dport=$(sed -n 's/^listening 127.0.0.1://p' "$out/sshd-drop.log")
dpin=$(sed -n 's/^pin //p' "$out/sshd-drop.log")
swiftc -O -module-name DonutSmoke -Xcc -fmodule-map-file="$out/donut_ffiFFI.modulemap" -I "$out" \
  "$out/donut_ffi.swift" ios/Donut/Core/DeviceKey.swift ios/CoreSmoke/main.swift \
  -L target/debug -ldonut_ffi -o "$out/smoke" 2>&1 | grep -v "^$" || true
DYLD_LIBRARY_PATH=target/debug "$out/smoke" "$port" "$pin" "$dport" "$dpin"
scripts/snapshot-diff-check.sh
