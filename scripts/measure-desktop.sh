#!/usr/bin/env bash
# Measure ApiForge desktop startup (release until first window) and idle RSS under Xvfb.
set -euo pipefail
BIN="${1:-target/release/apiforge}"
DISP="${APIFORGE_QA_DISPLAY:-:97}"
HOME_DIR="$(mktemp -d)"
Xvfb "$DISP" -screen 0 1400x900x24 -nolisten tcp +extension GLX +extension RANDR +render +extension XTEST >/dev/null 2>&1 &
XVFB_PID=$!
APP_PID=""
cleanup() {
  [ -n "$APP_PID" ] && kill "$APP_PID" 2>/dev/null || true
  kill "$XVFB_PID" 2>/dev/null || true
  rm -rf "$HOME_DIR"
}
trap cleanup EXIT
sleep 0.6
export APIFORGE_HOME="$HOME_DIR"
export DISPLAY="$DISP"
export LIBGL_ALWAYS_SOFTWARE=1
start=$(date +%s%N)
"$BIN" >/dev/null 2>&1 &
APP_PID=$!
until xwininfo -root -tree -display "$DISP" 2>/dev/null | grep -qi "ApiForge"; do
  if ! kill -0 "$APP_PID" 2>/dev/null; then echo "app exited before window" >&2; exit 1; fi
  sleep 0.02
done
end=$(date +%s%N)
startup_ms=$(( (end - start) / 1000000 ))
sleep 1.5
rss_kb=$(ps -o rss= -p "$APP_PID" | tr -d ' ')
echo "startup_to_window_ms=$startup_ms"
echo "rss_after_1.5s_kb=$rss_kb"
