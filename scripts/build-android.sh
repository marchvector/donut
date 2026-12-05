#!/usr/bin/env bash
# Builds jniLibs + Kotlin bindings for the Android app. Needs cargo-ndk and ANDROID_NDK_HOME.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo ndk -t arm64-v8a -t x86_64 -o android/app/src/main/jniLibs build -p donut-ffi --release
cargo build -p donut-ffi
cargo run -q -p donut-ffi --bin uniffi-bindgen -- generate --library target/debug/libdonut_ffi.dylib \
  --language kotlin --no-format --out-dir android/app/src/main/java
python3 -I scripts/patch-kotlin-bindings.py android/app/src/main/java/uniffi/donut_ffi/donut_ffi.kt
echo "android bindings ready"
