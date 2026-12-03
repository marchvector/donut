#!/usr/bin/env bash
# Builds the screenshot-golden comparison (ios/DonutUITests/SnapshotDiff.swift) for the Mac and
# runs its tests (ios/SnapshotDiffCheck). With two PNGs it compares them instead:
#   scripts/snapshot-diff-check.sh GOLDEN.png ACTUAL.png [DIFF.png]
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/snapdiff; mkdir -p "$out"
swiftc -O -module-name SnapDiff ios/DonutUITests/SnapshotDiff.swift ios/SnapshotDiffCheck/main.swift -o "$out/snapdiff"
"$out/snapdiff" "$@"
