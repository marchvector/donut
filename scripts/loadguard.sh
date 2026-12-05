#!/usr/bin/env bash
# loadguard.sh [max_load1] [min_free_pct] — block until the Mac has room for a heavy step.
# Defaults: 1-minute load under 10 (of 18 cores) and at least 30% memory free. Prints why it waits.
max=${1:-10}; minfree=${2:-30}
while :; do
  load=$(sysctl -n vm.loadavg | awk '{print $2}')
  free=$(memory_pressure 2>/dev/null | awk -F': ' '/free percentage/ {gsub("%","",$2); print $2}')
  if awk -v l="$load" -v m="$max" 'BEGIN{exit !(l<m)}' && [ "${free:-0}" -ge "$minfree" ]; then
    echo "loadguard: ok (load $load, ${free}% free)"; exit 0
  fi
  echo "loadguard: waiting (load $load >= $max or ${free}% free < ${minfree}%)"; sleep 30
done
