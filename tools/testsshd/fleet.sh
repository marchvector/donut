#!/usr/bin/env bash
# Start several testsshd servers at once (issue #18), each on a free loopback port with its own
# flags and sandbox, and print a JSON manifest of them. Runs until killed (Ctrl-C / SIGTERM),
# then stops only the servers it started.
#
# Usage: tools/testsshd/fleet.sh [--manifest FILE] [SPEC ...]
#   SPEC = NAME[:FLAG,FLAG,...]   flags are testsshd flags in --flag=value form, plus:
#          closed                 no server: a port nothing listens on ("unreachable")
#          pin-of=OTHER           the manifest's "pin" is OTHER's (what the app pinned), while
#                                 "presented" is what this server really shows (a key change)
#   With no SPEC, the standard set: good, second, keychanged, rejectkeys, nohc, nomosh,
#   unreachable, flaky, ipv6, captive, slowssh.
#
# Manifest (one JSON array, on stdout and in FILE):
#   [{"name": "good", "port": 40123, "pin": "SHA256:…", "presented": "SHA256:…", "flags": [...]}, …]
#   An unreachable entry has "pin": null and "presented": null.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$(brew --prefix rustup 2>/dev/null)/bin:$HOME/.cargo/bin:$PATH"

manifest=""
specs=()
while [ $# -gt 0 ]; do
  case "$1" in
    --manifest) manifest="$2"; shift 2 ;;
    --manifest=*) manifest="${1#--manifest=}"; shift ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    *) specs+=("$1"); shift ;;
  esac
done
if [ ${#specs[@]} -eq 0 ]; then
  specs=(
    "good"
    "second:--host-key=generate"
    "keychanged:--host-key=generate,pin-of=good"
    "rejectkeys:--reject-keys"
    "nohc:--no-hc"
    "nomosh:--no-mosh"
    "unreachable:closed"
    "flaky:--drop-after=20"
    "ipv6:--bind=::1"
    "captive:--captive=http"
    "slowssh:--handshake-delay=30"
  )
fi

bin=target/debug/donut-testsshd
cargo build -q -p donut-testsshd

work=$(mktemp -d "${TMPDIR:-/tmp}/donut-fleet.XXXXXX")
pids=(); sp=""
cleanup() { for p in "${pids[@]:-}" $sp; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done; rm -rf "$work"; }
trap cleanup EXIT
trap 'exit 0' INT TERM

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }

rows="$work/rows.tsv"; : >"$rows"
closed_names=()
for spec in "${specs[@]}"; do
  name="${spec%%:*}"
  flags=""; [ "$spec" != "$name" ] && flags="${spec#*:}"
  args=(); closed=0; of=""
  IFS=',' read -r -a parts <<<"$flags"
  for f in "${parts[@]:-}"; do
    case "$f" in
      "") ;;
      closed) closed=1 ;;
      pin-of=*) of="${f#pin-of=}" ;;
      *) args+=("$f") ;;
    esac
  done
  if [ $closed = 1 ]; then
    closed_names+=("$name")
    continue
  fi
  log="$work/$name.log"
  "$bin" --port 0 --sandbox "$work/$name-files" ${args[@]+"${args[@]}"} >"$log" 2>"$work/$name.err" & pids+=($!)
  for _ in $(seq 100); do grep -q '^pin ' "$log" 2>/dev/null && break; sleep 0.1; done
  grep -q '^pin ' "$log" || { echo "fleet: $name did not start: $(cat "$work/$name.err")" >&2; exit 1; }
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$(sed -n 's/^listening .*://p' "$log")" "$(sed -n 's/^pin //p' "$log")" "$flags" "$of" >>"$rows"
done
# Closed ports last, once every server holds its own: a free port nothing will bind.
for name in "${closed_names[@]:-}"; do
  [ -n "$name" ] && printf '%s\t%s\t\t%s\t\n' "$name" "$(free_port)" "closed" >>"$rows"
done

json=$(python3 -I -c '
import json, sys
rows = [l.rstrip("\n").split("\t") for l in open(sys.argv[1]) if l.strip()]
by = {r[0]: r[2] for r in rows}
out = []
for name, port, pin, flags, of in rows:
    presented = pin or None
    out.append({"name": name, "port": int(port), "pin": (by.get(of) or None) if of else presented,
                "presented": presented, "flags": [f for f in flags.split(",") if f]})
print(json.dumps(out))
' "$rows")
[ -n "$manifest" ] && printf '%s\n' "$json" >"$manifest.tmp" && mv "$manifest.tmp" "$manifest"
printf '%s\n' "$json"
# Serve until killed.
while :; do sleep 3600 & sp=$!; wait $sp; done
