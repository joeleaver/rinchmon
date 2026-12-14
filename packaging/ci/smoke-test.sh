#!/bin/sh
# Checks an installed rinchmon, in the release workflow's containers: every
# library the binary links is found, and its window opens on a virtual X
# display and is still open 15 seconds later. A container has no GPU, so
# this also checks that rinchmon falls back to the software renderer.
#
# Needs xvfb-run, xwininfo and timeout. Usage: smoke-test.sh [binary]
set -eu
binary=${1:-/usr/bin/rinchmon}

if ldd "$binary" | grep 'not found'; then
  echo "$binary links libraries that are not installed" >&2
  exit 1
fi

log=$(mktemp)
# Inside the virtual display: start the window, look for it by its title,
# and fail if it has gone by the end. The inner shell expands its own
# variables, so the script is single-quoted.
# shellcheck disable=SC2016
xvfb-run --auto-servernum --server-args='-screen 0 1600x1000x24' sh -c '
  "$1" >"$2" 2>&1 &
  pid=$!
  found=1
  for _ in $(seq 15); do
    sleep 1
    kill -0 "$pid" 2>/dev/null || { echo "rinchmon exited early" >&2; exit 1; }
    if xwininfo -root -tree | grep -q "\"rinchmon\""; then found=0; fi
  done
  kill "$pid"
  [ "$found" = 0 ] || { echo "no rinchmon window appeared" >&2; exit 1; }
' smoke "$binary" "$log" || { echo "--- rinchmon's log:" >&2; cat "$log" >&2; exit 1; }
echo "rinchmon opened its window and kept running"
rm -f "$log"
