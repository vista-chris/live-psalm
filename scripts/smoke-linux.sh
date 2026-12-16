#!/usr/bin/env bash
# Launch the real native window under Xvfb, let the core initialize and the
# Slint interface render, then close gracefully and verify persisted artifacts
# and structured logs. Runs against the debug binary built by CI.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
bin="${LIVE_PSALM_BIN:-$root/target/debug/live-psalm}"

if [[ ! -x "$bin" ]]; then
  echo "error: application binary not found or not executable: $bin" >&2
  echo "build it first with: cargo build -p live-psalm" >&2
  exit 1
fi

work="$(mktemp -d)"
cleanup() {
  rm -rf -- "$work"
}
trap cleanup EXIT

export LIVE_PSALM_CONFIG_DIR="$work/config"
export LIVE_PSALM_DATA_DIR="$work/data"
export LIVE_PSALM_CACHE_DIR="$work/cache"
export LIVE_PSALM_LOG_DIR="$work/logs"
export LIVE_PSALM_LOG="${LIVE_PSALM_LOG:-info}"
# The software renderer needs no OpenGL context inside Xvfb. Normal desktop
# launches use the default backend selection.
export SLINT_BACKEND=winit-software

runner=()
if command -v xvfb-run >/dev/null 2>&1; then
  runner=(xvfb-run -a -s "-screen 0 1440x900x24")
  # If the developer session exports a Wayland display, winit would otherwise
  # create the window on that compositor instead of inside Xvfb.
  unset WAYLAND_DISPLAY WAYLAND_SOCKET
elif [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]]; then
  echo "error: no display server and xvfb-run is not installed" >&2
  exit 1
fi

set +e
timeout --signal=KILL 45s "${runner[@]}" "$bin" --smoke-test \
  >"$work/stdout.log" 2>"$work/stderr.log"
status=$?
set -e

if [[ "$status" -ne 0 ]]; then
  echo "error: smoke launch exited with status $status" >&2
  echo "--- stdout ---" >&2
  sed -n '1,120p' "$work/stdout.log" >&2 || true
  echo "--- stderr ---" >&2
  sed -n '1,200p' "$work/stderr.log" >&2 || true
  if [[ -d "$work/logs" ]]; then
    echo "--- structured log tail ---" >&2
    tail -n 60 "$work"/logs/*.jsonl >&2 || true
  fi
  exit "$status"
fi

log_file="$(find "$work/logs" -maxdepth 1 -type f -name 'live-psalm.jsonl.*' | head -n 1)"
if [[ -z "$log_file" ]]; then
  echo "error: no structured JSONL log was written" >&2
  cat "$work/stderr.log" >&2 || true
  exit 1
fi

for needle in \
  "starting Live Psalm" \
  "application ready" \
  "smoke-test window has been visible" \
  "application session ended" \
  "Live Psalm stopped"; do
  if ! grep -Fq "$needle" "$log_file"; then
    echo "error: structured log is missing expected record: $needle" >&2
    tail -n 80 "$log_file" >&2 || true
    exit 1
  fi
done

for artifact in "$work/config/config.toml" "$work/data/live-psalm.db"; do
  if [[ ! -f "$artifact" ]]; then
    echo "error: expected persisted artifact was not created: $artifact" >&2
    exit 1
  fi
done

if grep -Fq "ERROR" "$log_file"; then
  echo "error: smoke launch logged an error" >&2
  grep -F "ERROR" "$log_file" >&2 || true
  exit 1
fi

echo "Native launch smoke test passed."
echo "  binary: $bin"
echo "  structured log: $(basename -- "$log_file")"
echo "  config: created and valid"
echo "  session: opened and closed in SQLite"
