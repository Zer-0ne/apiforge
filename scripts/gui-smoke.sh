#!/usr/bin/env bash
# Headless GUI smoke test: launch ApiForge under Xvfb, wait for its window, verify the
# process stays alive for a moment, optionally capture a screenshot, then clean up.
# Usage: scripts/gui-smoke.sh [path-to-binary]   (APIFORGE_QA_ARTIFACTS=dir saves a PNG)
set -euo pipefail
BIN="${1:-target/release/apiforge}"
DISP="${APIFORGE_QA_DISPLAY:-:96}"
HOME_DIR="$(mktemp -d)"
APP_LOG="$(mktemp)"
Xvfb "$DISP" -screen 0 1400x900x24 -nolisten tcp +extension GLX +extension RANDR +render +extension XTEST >/dev/null 2>&1 &
XVFB_PID=$!
APP_PID=""
cleanup() {
  [ -n "$APP_PID" ] && kill "$APP_PID" 2>/dev/null || true
  kill "$XVFB_PID" 2>/dev/null || true
  rm -rf "$HOME_DIR" "$APP_LOG"
}
trap cleanup EXIT
sleep 0.6
APIFORGE_HOME="$HOME_DIR" DISPLAY="$DISP" LIBGL_ALWAYS_SOFTWARE=1 "$BIN" >"$APP_LOG" 2>&1 &
APP_PID=$!
ok=0
for _ in $(seq 1 200); do
  if xwininfo -root -tree -display "$DISP" 2>/dev/null | grep -qi "ApiForge"; then ok=1; break; fi
  if ! kill -0 "$APP_PID" 2>/dev/null; then
    echo "FAIL: app exited before the window appeared"
    cat "$APP_LOG" || true
    exit 1
  fi
  sleep 0.025
done
if [ "$ok" != 1 ]; then
  echo "FAIL: window did not appear within 5s"
  cat "$APP_LOG" || true
  exit 1
fi
sleep 1.0
if ! kill -0 "$APP_PID" 2>/dev/null; then
  echo "FAIL: app crashed after opening the window"
  cat "$APP_LOG" || true
  exit 1
fi
if [ -n "${APIFORGE_QA_ARTIFACTS:-}" ] && command -v import >/dev/null 2>&1; then
  mkdir -p "$APIFORGE_QA_ARTIFACTS"
  import -display "$DISP" -window root "$APIFORGE_QA_ARTIFACTS/gui-smoke.png" 2>/dev/null || true
fi
echo "PASS: window mapped and app alive after 1s (fresh profile startup ok)"
