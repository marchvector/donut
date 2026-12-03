#!/usr/bin/env bash
# Regenerate donut-term's golden screens (core/donut-term/tests/golden/*.golden) from the
# committed recordings, then show what changed. Review the diff like code: every changed line
# is a pixel the app now draws differently.
#
#   scripts/golden-update.sh                 # replay the recordings, rewrite the goldens
#   scripts/golden-update.sh --record        # re-record every session first (vim, top, tmux,
#                                            #   git, less, sh, the Claude-like TUI) on this Mac
#   scripts/golden-update.sh --record vim    # re-record just these sessions
#
# Recording runs real programs on a pty (tools/golden-record/record.py) with an empty
# environment and a throwaway HOME, and refuses to write a stream that mentions a home or temp
# path. New session: add it to SESSIONS in record.py, then run with --record <name>.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$(brew --prefix rustup 2>/dev/null || echo /nonexistent)/bin:$HOME/.cargo/bin:$PATH"
dir=core/donut-term/tests/golden

if [[ "${1:-}" == "--record" ]]; then
  shift
  python3 -I tools/golden-record/record.py "$@"
fi

DONUT_GOLDEN_UPDATE=1 cargo test -q -p donut-term --test golden replays_match_goldens
# Prove the rewritten goldens pass as committed (and the chunking/prompt checks still hold).
cargo test -q -p donut-term --test golden

if git rev-parse -q --verify HEAD >/dev/null; then
  git add -N "$dir" 2>/dev/null || true
  git --no-pager diff --stat -- "$dir"
fi
echo "goldens updated in $dir"
