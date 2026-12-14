#!/bin/sh
# Checks an installed rinchmon, in the release workflow's containers: every
# library the binary links is found, and its window opens and is still open
# 15 seconds later. A container has no GPU, so this also checks that
# rinchmon falls back to the software renderer.
#
# Usage: smoke-test.sh [--wayland] [binary]
#
# By default the window opens on a virtual X display: needs xvfb-run,
# xwininfo and timeout. With --wayland it opens in a headless Wayland
# compositor, for systems with no X server to install (EL10): needs weston.
# The window is then known by the requests rinchmon sends, as the Wayland
# library logs them: a toplevel titled rinchmon, and a buffer attached to
# a surface, which is a frame drawn.
set -eu
display=x11
if [ "${1:-}" = --wayland ]; then
  display=wayland
  shift
fi
binary=${1:-/usr/bin/rinchmon}

if ldd "$binary" | grep 'not found'; then
  echo "$binary links libraries that are not installed" >&2
  exit 1
fi

work=$(mktemp -d)
log=$work/rinchmon.log
fail() {
  echo "$1" >&2
  echo "--- rinchmon's log (last 40 lines):" >&2
  tail -n 40 "$log" >&2
  exit 1
}

if [ "$display" = x11 ]; then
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
  ' smoke "$binary" "$log" || fail "rinchmon's window did not open on X11"
else
  runtime=$work/runtime
  mkdir -m 0700 "$runtime"
  export XDG_RUNTIME_DIR="$runtime"
  weston --backend=headless --socket=smoke --idle-time=0 >"$work/weston.log" 2>&1 &
  weston=$!
  for _ in $(seq 10); do
    [ -S "$runtime/smoke" ] && break
    sleep 1
  done
  [ -S "$runtime/smoke" ] || { cat "$work/weston.log" >&2; echo "weston did not start" >&2; exit 1; }
  WAYLAND_DISPLAY=smoke WAYLAND_DEBUG=client "$binary" >"$log" 2>&1 &
  pid=$!
  for _ in $(seq 15); do
    sleep 1
    kill -0 "$pid" 2>/dev/null || { kill "$weston"; fail "rinchmon exited early"; }
  done
  kill "$pid"
  kill "$weston" 2>/dev/null || echo "weston had already exited" >&2
  # libwayland writes an object as interface#id, or interface@id before 1.24.
  grep -q 'xdg_toplevel[#@][0-9]*\.set_title("rinchmon")' "$log" ||
    fail "rinchmon made no toplevel window titled rinchmon"
  grep -q 'wl_surface[#@][0-9]*\.attach(wl_buffer[#@]' "$log" ||
    fail "rinchmon drew no frame"
fi
echo "rinchmon opened its window ($display) and kept running"
rm -rf "$work"
