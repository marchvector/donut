#!/usr/bin/env bash
# Fuzz every parser of untrusted input (#28): cargo-fuzz targets in fuzz/, drivers in tools/fuzz.
#
# Usage: scripts/fuzz.sh [--seconds N] [--keep] [TARGET...]
#   --seconds N  how long each target runs (default 60; the nightly job uses more)
#   --keep       merge the new interesting inputs into fuzz/corpus/<target>/ (minimised) to commit
#   TARGET       only these (default: every target in fuzz/fuzz_targets/)
# Needs nightly + cargo-fuzz (`rustup toolchain install nightly && cargo install cargo-fuzz`).
# Without them it runs the stable equivalent instead: corpus replay + proptest mutations
# (`cargo test -p donut-fuzz`, PROPTEST_CASES scaled to the time asked for).
# A crash, a failed invariant, a >10 s input or >2 GiB RSS fails the run; the reproducer is in
# fuzz/artifacts/<target>/ (re-run: cargo +nightly fuzz run <target> <file>).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"

secs=60
keep=""
targets=()
while [ $# -gt 0 ]; do
  case "$1" in
    --seconds) secs="$2"; shift 2 ;;
    --seconds=*) secs="${1#--seconds=}"; shift ;;
    --keep) keep=1; shift ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
    -*) echo "unknown flag $1"; exit 2 ;;
    *) targets+=("$1"); shift ;;
  esac
done
if [ ${#targets[@]} -eq 0 ]; then
  for f in fuzz/fuzz_targets/*.rs; do targets+=("$(basename "$f" .rs)"); done
fi

if ! cargo +nightly fuzz --version >/dev/null 2>&1; then
  echo "cargo-fuzz on nightly not found: running the stable equivalent (corpus replay + proptest)"
  PROPTEST_CASES="$((secs * 200))" cargo test -p donut-fuzz --release
  exit
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# No -O: the default build keeps debug assertions and overflow checks, which fuzzing wants.
(cd fuzz && cargo +nightly fuzz build >/dev/null)

failed=()
for t in "${targets[@]}"; do
  [ -f "fuzz/fuzz_targets/$t.rs" ] || { echo "no fuzz target $t"; exit 2; }
  mkdir -p "$work/$t" "fuzz/artifacts/$t"
  echo "== $t (${secs}s)"
  # New inputs go to the scratch dir (first); the committed corpus is read-only seed input.
  if (cd fuzz && cargo +nightly fuzz run "$t" "$work/$t" "corpus/$t" -- \
        -max_total_time="$secs" -timeout=10 -rss_limit_mb=2048 -print_final_stats=1 \
        >"$work/$t.log" 2>&1); then
    grep -E "^(stat::number_of_executed_units|stat::new_units_added|stat::peak_rss_mb)" "$work/$t.log" | tr '\n' ' '; echo
  else
    failed+=("$t")
    grep -E "panicked|ERROR: libFuzzer|SUMMARY|Test unit written|timeout|out-of-memory" "$work/$t.log" | head -20
  fi
  if [ -n "$keep" ] && [ -n "$(ls -A "$work/$t")" ]; then
    (cd fuzz && cargo +nightly fuzz cmin "$t" "$work/$t" >/dev/null 2>&1) || true
    for f in "$work/$t"/*; do cp "$f" "fuzz/corpus/$t/$(basename "$f")"; done
    echo "   kept $(ls "$work/$t" | wc -l | tr -d ' ') new inputs in fuzz/corpus/$t/"
  fi
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED: ${failed[*]} (reproducers in fuzz/artifacts/)"
  exit 1
fi
echo "fuzzed ${#targets[@]} targets for ${secs}s each: no crashes"
