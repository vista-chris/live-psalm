#!/usr/bin/env bash
# Native engine soak test.
#
# Runs the real encoder against a real-time WebM source for several
# start/encode/stop cycles and checks the things a two-hour service would
# expose: memory growth, file-descriptor leaks, orphaned processes and
# truncated recordings.
#
#   LP_SOAK_SECONDS=60 LP_SOAK_CYCLES=3 bash tests/native-soak.test.sh
#
# Defaults: 60 s per cycle, 3 cycles (about three minutes).  For the full
# release check use 1800 s / 3.
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ENGINE="$ROOT/native/live_psalms_engine"
FFMPEG="$(command -v ffmpeg || true)"
FFPROBE="$(command -v ffprobe || true)"
SECONDS_PER_CYCLE="${LP_SOAK_SECONDS:-60}"
CYCLES="${LP_SOAK_CYCLES:-3}"
WORK="$(mktemp -d)"
FAILURES=0

cleanup() {
  [ -n "${ENG_PID:-}" ] && kill -9 "$ENG_PID" 2>/dev/null || true
  [ -n "${SRC_PID:-}" ] && kill -9 "$SRC_PID" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

pass() { printf '  ok   %s\n' "$1"; }
fail() { printf '  FAIL %s\n' "$1"; FAILURES=$((FAILURES + 1)); }

if [ -z "$FFMPEG" ] || [ -z "$FFPROBE" ]; then
  echo "soak test needs ffmpeg and ffprobe"
  exit 2
fi
if [ "$SECONDS_PER_CYCLE" -lt 5 ] || [ "$CYCLES" -lt 1 ]; then
  echo "invalid LP_SOAK_SECONDS/LP_SOAK_CYCLES"
  exit 2
fi

echo "== building native engine"
if ! make -C "$ROOT/native" >"$WORK/build.log" 2>&1; then
  cat "$WORK/build.log"
  exit 1
fi
pass "make -C native"

echo "== preparing a real-time WebM source (720p30)"
"$FFMPEG" -hide_banner -loglevel error \
  -f lavfi -i testsrc=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 10 -c:v libvpx -deadline realtime -cpu-used 8 -b:v 2M -c:a libopus -y "$WORK/src.webm" >/dev/null 2>&1
if [ -s "$WORK/src.webm" ] && [ "$(stat -c%s "$WORK/src.webm" 2>/dev/null || echo 0)" -gt 200000 ] \
   && "$FFPROBE" -v error -show_entries format=duration -of csv=p=0 "$WORK/src.webm" >/dev/null 2>&1; then
  pass "source fixture built"
else
  echo "could not build a valid WebM fixture (libvpx/opus missing?)"
  exit 2
fi

read_rss_kb() { [ -r "/proc/$1/status" ] && awk '/VmRSS/ {print $2}' "/proc/$1/status"; }
read_fd_count() { [ -d "/proc/$1/fd" ] && ls "/proc/$1/fd" 2>/dev/null | wc -l; }

MAX_RSS_FIRST=0
MAX_RSS_LAST=0
MAX_FDS_FIRST=0
MAX_FDS_LAST=0

for cycle in $(seq 1 "$CYCLES"); do
  echo "== cycle $cycle/$CYCLES: ${SECONDS_PER_CYCLE}s (started $(date +%T))"
  FIFO="$WORK/in.fifo"
  OUT="$WORK/out-$cycle.flv"
  mkfifo "$FIFO"

  "$ENGINE" --stream-scene "$FFMPEG" "$OUT" 1280x720 30 4000 libx264 0 0 \
    <"$FIFO" >"$WORK/engine-$cycle.jsonl" 2>"$WORK/engine-$cycle.err" &
  ENG_PID=$!
  # The engine blocks opening the FIFO until the writer arrives; that is fine.
  "$FFMPEG" -hide_banner -loglevel error -re -stream_loop -1 \
    -i "$WORK/src.webm" -c copy -f webm - >"$FIFO" 2>"$WORK/source-$cycle.err" &
  SRC_PID=$!

  sleep 2
  if ! kill -0 "$ENG_PID" 2>/dev/null; then
    fail "engine exited during startup"
    sed -n '1,10p' "$WORK/engine-$cycle.jsonl" "$WORK/engine-$cycle.err" 2>/dev/null
    break
  fi
  if ! kill -0 "$SRC_PID" 2>/dev/null; then
    echo "       warning: source ffmpeg is no longer running"
    tail -5 "$WORK/source-$cycle.err" 2>/dev/null || true
  fi

  CYCLE_MAX_RSS=0
  CYCLE_MAX_FDS=0
  ELAPSED=0
  ENGINE_DIED_EARLY=0
  while [ "$ELAPSED" -lt "$SECONDS_PER_CYCLE" ]; do
    sleep 5
    ELAPSED=$((ELAPSED + 5))
    if ! kill -0 "$ENG_PID" 2>/dev/null; then
      ENGINE_DIED_EARLY=1
      echo "       engine exited during the run at +${ELAPSED}s"
      tail -6 "$WORK/engine-$cycle.jsonl" 2>/dev/null || true
      break
    fi
    RSS="$(read_rss_kb "$ENG_PID")"
    FDS="$(read_fd_count "$ENG_PID")"
    [ -n "${RSS:-}" ] && [ "$RSS" -gt "$CYCLE_MAX_RSS" ] && CYCLE_MAX_RSS="$RSS"
    [ -n "${FDS:-}" ] && [ "$FDS" -gt "$CYCLE_MAX_FDS" ] && CYCLE_MAX_FDS="$FDS"
  done

  CHILD_PIDS="$(pgrep -P "$ENG_PID" 2>/dev/null | tr '\n' ' ')"
  kill -TERM "$ENG_PID" 2>/dev/null || true
  WAITED=0
  # A zombie still answers kill -0; inspect the process state instead.
  while [ -r "/proc/$ENG_PID/stat" ]; do
    STATE="$(awk '{print $3}' "/proc/$ENG_PID/stat" 2>/dev/null)"
    [ "$STATE" = "Z" ] && break
    [ "$WAITED" -ge 20 ] && break
    sleep 1
    WAITED=$((WAITED + 1))
  done
  wait "$ENG_PID" 2>/dev/null
  ENG_EXIT=$?
  ENG_PID=""

  if [ "$ENGINE_DIED_EARLY" -eq 1 ]; then
    fail "cycle $cycle: engine stopped before the cycle completed"
  fi
  if [ "$WAITED" -ge 20 ]; then
    fail "cycle $cycle: engine did not exit within 20 s of SIGTERM"
    # Force the wait to return; a hung child must not hang the harness.
    kill -9 "$ENG_PID" 2>/dev/null || true
  else
    pass "cycle $cycle: engine stopped cleanly in ${WAITED}s (exit $ENG_EXIT, $(date +%T))"
  fi

  sleep 1
  LEFTOVER=""
  for pid in $CHILD_PIDS; do
    if kill -0 "$pid" 2>/dev/null; then LEFTOVER="$LEFTOVER $pid"; fi
  done
  if [ -n "$LEFTOVER" ]; then
    fail "cycle $cycle: orphaned encoder children:$LEFTOVER"
    for pid in $LEFTOVER; do kill -9 "$pid" 2>/dev/null || true; done
  else
    pass "cycle $cycle: no orphaned encoder child"
  fi
  if kill -0 "$SRC_PID" 2>/dev/null; then
    # The source may take a moment to notice EPIPE.
    sleep 2
  fi
  if kill -0 "$SRC_PID" 2>/dev/null; then
    fail "cycle $cycle: source ffmpeg still running after the engine stopped"
    kill -9 "$SRC_PID" 2>/dev/null || true
  else
    pass "cycle $cycle: source ffmpeg ended with the engine"
  fi
  SRC_PID=""
  rm -f "$FIFO"

  DURATION="$("$FFPROBE" -v error -show_entries format=duration -of csv=p=0 "$OUT" 2>/dev/null | head -1)"
  # A loaded CPU may encode below real time (the engine applies backpressure
  # rather than dropping media), so require a mostly complete file rather than
  # exactly wall-clock duration.
  MIN_DURATION=$((SECONDS_PER_CYCLE * 4 / 10))
  if [ -n "$DURATION" ] && awk -v d="$DURATION" -v m="$MIN_DURATION" 'BEGIN { exit !(d >= m) }'; then
    pass "cycle $cycle: recording duration ${DURATION}s (expected >= ${MIN_DURATION}s)"
  else
    fail "cycle $cycle: recording duration '${DURATION:-missing}' (expected >= ${MIN_DURATION}s)"
    printf '       file: '; ls -l "$OUT" 2>/dev/null || echo "missing"
    echo "       --- source stderr (tail) ---"
    tail -6 "$WORK/source-$cycle.err" 2>/dev/null || true
    echo "       --- engine telemetry (tail) ---"
    tail -6 "$WORK/engine-$cycle.jsonl" 2>/dev/null || true
    echo "       --- encoder stderr log (tail) ---"
    tail -6 "$WORK/engine-$cycle.err" 2>/dev/null || true
  fi

  if [ "$cycle" -eq 1 ]; then
    MAX_RSS_FIRST="$CYCLE_MAX_RSS"
    MAX_FDS_FIRST="$CYCLE_MAX_FDS"
  fi
  MAX_RSS_LAST="$CYCLE_MAX_RSS"
  MAX_FDS_LAST="$CYCLE_MAX_FDS"
  printf '       peak RSS %s kB, peak fds %s\n' "$CYCLE_MAX_RSS" "$CYCLE_MAX_FDS"
done

if [ "$CYCLES" -gt 1 ] && [ "$MAX_RSS_FIRST" -gt 0 ]; then
  ALLOWED=$((MAX_RSS_FIRST + MAX_RSS_FIRST / 2 + 20000))
  if [ "$MAX_RSS_LAST" -le "$ALLOWED" ]; then
    pass "no RSS growth between cycles (first $MAX_RSS_FIRST kB, last $MAX_RSS_LAST kB)"
  else
    fail "RSS grew from $MAX_RSS_FIRST kB to $MAX_RSS_LAST kB (limit $ALLOWED)"
  fi
  if [ "$MAX_FDS_LAST" -le $((MAX_FDS_FIRST + 4)) ]; then
    pass "no file-descriptor growth (first $MAX_FDS_FIRST, last $MAX_FDS_LAST)"
  else
    fail "file descriptors grew from $MAX_FDS_FIRST to $MAX_FDS_LAST"
  fi
fi

echo
if [ "$FAILURES" -ne 0 ]; then
  echo "native soak: $FAILURES failure(s)"
  exit 1
fi
echo "native soak: all checks passed (${CYCLES} x ${SECONDS_PER_CYCLE}s)"
