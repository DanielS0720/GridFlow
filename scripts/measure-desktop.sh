#!/usr/bin/env bash
# Usage: measure-desktop.sh <pid> [seconds]. Samples the resident memory (VmRSS) of <pid> once a
# second for 30 s (or [seconds]) and prints the maximum and the last value, in MB (Task 33, D9).
set -euo pipefail

pid=${1:?usage: $0 <pid> [seconds]}
seconds=${2:-30}
max=0
last=0
for ((i = 0; i < seconds; i++)); do
  kb=$(awk '/^VmRSS:/ { print $2 }' "/proc/$pid/status" 2>/dev/null || true)
  if [[ -z $kb ]]; then
    echo "measure-desktop: process $pid has no VmRSS (it exited or is a zombie)" >&2
    exit 1
  fi
  last=$kb
  ((kb > max)) && max=$kb
  sleep 1
done
awk -v max="$max" -v last="$last" \
  'BEGIN { printf "rss_max_mb=%.1f\nrss_last_mb=%.1f\n", max / 1024, last / 1024 }'
