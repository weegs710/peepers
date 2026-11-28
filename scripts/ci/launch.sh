#!/usr/bin/env bash
# Use the CPU renderer so this also checks machines without a GPU.
set -euo pipefail
export XDG_RUNTIME_DIR=/tmp/peepers-runtime
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export DISPLAY=:99 ICED_BACKEND=tiny-skia
unset WAYLAND_DISPLAY
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp > /tmp/xvfb.log 2>&1 &
display_pid=$!
app_pid=
cleanup() {
    if [[ -n "$app_pid" ]]; then kill "$app_pid" 2>/dev/null || true; fi
    kill "$display_pid" 2>/dev/null || true
    cat /tmp/xvfb.log /tmp/peepers-window.log
}
trap cleanup EXIT
touch /tmp/peepers-window.log
for _ in {1..50}; do
    if [[ -S /tmp/.X11-unix/X99 ]]; then break; fi
    kill -0 "$display_pid"
    sleep 0.1
done
test -S /tmp/.X11-unix/X99
peepers > /tmp/peepers-window.log 2>&1 &
app_pid=$!
ready=false
for _ in {1..50}; do
    kill -0 "$app_pid"
    if peepers --pause >/dev/null 2>&1; then ready=true; break; fi
    sleep 0.2
done
"$ready"
# Give the first window time to render before exercising the command door.
sleep 3
kill -0 "$app_pid"
peepers --page performance
peepers --quit discard
wait "$app_pid"
app_pid=
