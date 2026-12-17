#!/usr/bin/env bash
# Native FFmpeg supervisor regression tests.
#
# These use fake "ffmpeg" shell scripts so they can deterministically simulate
# crashes, unexpected signals, EOF with a live child, queued media during
# shutdown and a child that ignores SIGINT.  The real stream/recording tests in
# native-engine.test.sh cover the normal FFmpeg path.
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ENGINE="$ROOT/native/live_psalms_engine"
WORK="$(mktemp -d)"
FAILURES=0
TMP_PIDS=()

cleanup() {
  for pid in "${TMP_PIDS[@]:-}"; do
    [ -n "$pid" ] && kill -9 "$pid" 2>/dev/null || true
  done
  if [ -d "$WORK" ]; then
    for pidfile in "$WORK"/*.pid; do
      [ -f "$pidfile" ] || continue
      pid="$(cat "$pidfile" 2>/dev/null || true)"
      [ -n "$pid" ] || continue
      kill -9 -- "-$pid" 2>/dev/null || kill -9 "$pid" 2>/dev/null || true
    done
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

pass() { printf '  ok   %s\n' "$1"; }
fail() {
  printf '  FAIL %s\n' "$1"
  FAILURES=$((FAILURES + 1))
}
assert_file_contains() {
  if grep -q -- "$3" "$2"; then pass "$1"; else fail "$1 (expected '$3' in $2)"; fi
}
assert_file_not_contains() {
  if grep -q -- "$3" "$2"; then fail "$1 (unexpected '$3' in $2)"; else pass "$1"; fi
}
assert_size_matches() {
  local got expected
  got="$(wc -c <"$1" | tr -d ' ')"
  expected="$(wc -c <"$2" | tr -d ' ')"
  if [ "$got" = "$expected" ]; then pass "$3 ($got bytes)"; else fail "$3 (got $got, expected $expected)"; fi
}
assert_pid_gone() {
  sleep 1
  if kill -0 "$1" 2>/dev/null; then
    fail "$2 (orphan pid $1)"
    kill -9 "$1" 2>/dev/null || true
  else
    pass "$2"
  fi
}

echo "== building native engine"
if ! make -C "$ROOT/native" live_psalms_engine >"$WORK/build.log" 2>&1; then
  cat "$WORK/build.log"
  echo "native engine build failed"
  exit 1
fi
if [ ! -x "$ENGINE" ]; then
  echo "engine binary missing"
  exit 1
fi

echo "== normal termination drains stdin and exits 0"
cat >"$WORK/fake_normal.sh" <<'SH'
#!/bin/sh
cat >"$LP_COUNT_FILE"
exit 0
SH
chmod +x "$WORK/fake_normal.sh"
printf 'normal-supervisor-payload' >"$WORK/normal.in"
LP_COUNT_FILE="$WORK/normal.count" timeout 20 "$ENGINE" \
  --stream-scene "$WORK/fake_normal.sh" "$WORK/normal.flv" 1280x720 30 4000 libx264 0 0 \
  <"$WORK/normal.in" >"$WORK/normal.jsonl" 2>"$WORK/normal.err"
NORMAL_EXIT=$?
if [ "$NORMAL_EXIT" -eq 0 ]; then pass "normal encode exits 0"; else fail "normal encode exited $NORMAL_EXIT"; fi
assert_file_contains "normal termination is reported as ended" "$WORK/normal.jsonl" '"state":"ended"'
assert_file_contains "normal termination is expected" "$WORK/normal.jsonl" '"shutdownExpected":true'
assert_file_contains "normal termination is classified as input EOF" "$WORK/normal.jsonl" '"shutdownReason":"input-eof"'
assert_size_matches "$WORK/normal.count" "$WORK/normal.in" "all queued bytes reached the encoder"

echo "== recording shares the same graceful termination path"
printf 'recording-supervisor-payload' >"$WORK/record.in"
LP_COUNT_FILE="$WORK/record.count" timeout 20 "$ENGINE" \
  --record "$WORK/fake_normal.sh" "$WORK/record.mp4" 1280x720 30 4000 192 mp4 \
  <"$WORK/record.in" >"$WORK/record.jsonl" 2>"$WORK/record.err"
RECORD_EXIT=$?
if [ "$RECORD_EXIT" -eq 0 ]; then pass "normal recording exits 0"; else fail "normal recording exited $RECORD_EXIT"; fi
assert_file_contains "recording termination is reported as ended" "$WORK/record.jsonl" '"state":"ended"'
assert_file_contains "recording termination is classified as input EOF" "$WORK/record.jsonl" '"shutdownReason":"input-eof"'
assert_size_matches "$WORK/record.count" "$WORK/record.in" "recording queued bytes reached the encoder"

echo "== encoder crash is an explicit error"
cat >"$WORK/fake_crash.sh" <<'SH'
#!/bin/sh
echo "fake encoder crashed" >&2
exit 7
SH
chmod +x "$WORK/fake_crash.sh"
timeout 20 "$ENGINE" --stream-scene "$WORK/fake_crash.sh" "$WORK/crash.flv" 1280x720 30 4000 libx264 0 0 \
  </dev/zero >"$WORK/crash.jsonl" 2>"$WORK/crash.err"
CRASH_EXIT=$?
if [ "$CRASH_EXIT" -ne 0 ] && [ "$CRASH_EXIT" -ne 124 ]; then
  pass "crashed encoder returns a non-zero engine status ($CRASH_EXIT)"
else
  fail "crashed encoder returned $CRASH_EXIT"
fi
assert_file_contains "crash is reported as an error" "$WORK/crash.jsonl" '"state":"error"'
assert_file_contains "crash preserves the FFmpeg exit code" "$WORK/crash.jsonl" '"code":7'
assert_file_contains "crash is not classified as expected shutdown" "$WORK/crash.jsonl" '"shutdownExpected":false'

echo "== unexpected signal / OOM is an explicit error"
cat >"$WORK/fake_oom.sh" <<'SH'
#!/bin/sh
echo $$ >"$LP_PID_FILE"
kill -KILL $$
SH
chmod +x "$WORK/fake_oom.sh"
LP_PID_FILE="$WORK/oom.pid" timeout 20 "$ENGINE" --stream-scene "$WORK/fake_oom.sh" "$WORK/oom.flv" 1280x720 30 4000 libx264 0 0 \
  </dev/zero >"$WORK/oom.jsonl" 2>"$WORK/oom.err"
OOM_EXIT=$?
if [ "$OOM_EXIT" -ne 0 ] && [ "$OOM_EXIT" -ne 124 ]; then
  pass "SIGKILL-terminated encoder returns a non-zero engine status ($OOM_EXIT)"
else
  fail "SIGKILL-terminated encoder returned $OOM_EXIT"
fi
assert_file_contains "unexpected signal is reported as an error" "$WORK/oom.jsonl" '"state":"error"'
assert_file_contains "unexpected signal is preserved" "$WORK/oom.jsonl" '"signal":9'
assert_file_contains "unexpected signal is not treated as forced by us" "$WORK/oom.jsonl" '"forced":false'
assert_file_contains "unexpected signal is not expected shutdown" "$WORK/oom.jsonl" '"shutdownExpected":false'

echo "== stalled input is detected independently of stderr"
cat >"$WORK/fake_stall.sh" <<'SH'
#!/bin/sh
echo $$ >"$LP_PID_FILE"
i=0
while [ $i -lt 80 ]; do
  echo "frame= $i fps=30.0 bitrate=6000.0kbits/s speed=1x padding" >&2
  i=$((i + 1))
done
sleep 60
SH
chmod +x "$WORK/fake_stall.sh"
START=$(date +%s)
LP_PID_FILE="$WORK/stall.pid" timeout 45 "$ENGINE" --stream-scene "$WORK/fake_stall.sh" "$WORK/stall.flv" 1280x720 30 4000 libx264 0 0 \
  </dev/zero >"$WORK/stall.jsonl" 2>"$WORK/stall.err"
STALL_EXIT=$?
ELAPSED=$(($(date +%s) - START))
if [ "$STALL_EXIT" -ne 124 ] && [ "$STALL_EXIT" -ne 0 ]; then
  pass "stalled encoder returned an error without hanging (${ELAPSED}s, status $STALL_EXIT)"
else
  fail "stalled encoder returned status $STALL_EXIT after ${ELAPSED}s"
fi
assert_file_contains "stall is reported as an error" "$WORK/stall.jsonl" '"stalled":true'
assert_file_contains "stall is classified independently" "$WORK/stall.jsonl" '"shutdownReason":"stalled"'
assert_file_contains "stall does not become an expected shutdown" "$WORK/stall.jsonl" '"shutdownExpected":false'
if [ -f "$WORK/stall.pid" ]; then
  assert_pid_gone "$(cat "$WORK/stall.pid")" "stalled encoder process group was reaped"
else
  fail "stall test could not observe the fake encoder pid"
fi

echo "== closed stdin with a live child triggers the process-exit watchdog"
cat >"$WORK/fake_live.sh" <<'SH'
#!/bin/sh
trap 'exit 0' INT
echo $$ >"$LP_PID_FILE"
cat >"$LP_COUNT_FILE"
sleep 60
SH
chmod +x "$WORK/fake_live.sh"
printf 'live-child-payload' >"$WORK/live.in"
LP_PID_FILE="$WORK/live.pid" LP_COUNT_FILE="$WORK/live.count" timeout 25 "$ENGINE" \
  --stream-scene "$WORK/fake_live.sh" "$WORK/live.flv" 1280x720 30 4000 libx264 0 0 \
  <"$WORK/live.in" >"$WORK/live.jsonl" 2>"$WORK/live.err"
LIVE_EXIT=$?
if [ "$LIVE_EXIT" -eq 0 ]; then
  pass "and the live child can still be stopped cleanly"
else
  fail "live child shutdown returned $LIVE_EXIT"
fi
assert_file_contains "live child is reported as ended" "$WORK/live.jsonl" '"state":"ended"'
assert_file_contains "process-exit watchdog fired" "$WORK/live.jsonl" '"exitWatchdog":true'
assert_file_contains "live child shutdown remains expected" "$WORK/live.jsonl" '"shutdownExpected":true'
assert_size_matches "$WORK/live.count" "$WORK/live.in" "live child received the queued media before shutdown"
if [ -f "$WORK/live.pid" ]; then
  assert_pid_gone "$(cat "$WORK/live.pid")" "live child process group was reaped"
else
  fail "live child test could not observe the fake encoder pid"
fi

echo "== queued media is drained before FFmpeg stdin closes"
cat >"$WORK/fake_slow.sh" <<'SH'
#!/bin/sh
trap 'exit 0' INT TERM
sleep 2
cat >"$LP_COUNT_FILE"
exit 0
SH
chmod +x "$WORK/fake_slow.sh"
mkfifo "$WORK/queued.fifo"
exec 3<>"$WORK/queued.fifo"
LP_COUNT_FILE="$WORK/queued.count" "$ENGINE" \
  --stream-scene "$WORK/fake_slow.sh" "$WORK/queued.flv" 1280x720 30 4000 libx264 0 0 \
  <"$WORK/queued.fifo" >"$WORK/queued.jsonl" 2>"$WORK/queued.err" &
QUEUED_PID=$!
TMP_PIDS+=("$QUEUED_PID")
head -c 200000 /dev/zero >&3
sleep 1
kill -TERM "$QUEUED_PID" 2>/dev/null || true
wait "$QUEUED_PID"
QUEUED_EXIT=$?
TMP_PIDS=()
exec 3>&-
if [ "$QUEUED_EXIT" -eq 0 ]; then
  pass "shutdown after queued media exits 0"
else
  fail "shutdown after queued media exited $QUEUED_EXIT"
fi
assert_file_contains "queued shutdown is reported as ended" "$WORK/queued.jsonl" '"state":"ended"'
assert_file_contains "queued shutdown is an operator stop" "$WORK/queued.jsonl" '"shutdownReason":"operator-stop"'
assert_file_contains "queued media was drained without timeout" "$WORK/queued.jsonl" '"drainTimeout":false'
assert_file_contains "queued media was not force-killed" "$WORK/queued.jsonl" '"forced":false'
assert_file_contains "all queued input bytes reached the encoder" "$WORK/queued.jsonl" '"bytesToEncoder":200000'
if [ -f "$WORK/queued.count" ]; then
  QCOUNT="$(wc -c <"$WORK/queued.count" | tr -d ' ')"
  if [ "$QCOUNT" = "200000" ]; then pass "FFmpeg child received all 200000 queued bytes"; else fail "FFmpeg child received $QCOUNT queued bytes"; fi
else
  fail "slow encoder never wrote its received byte count"
fi

echo "== forced termination escalates to the child process group"
cat >"$WORK/fake_ignore_int.sh" <<'SH'
#!/bin/sh
trap '' INT TERM
echo $$ >"$LP_PID_FILE"
cat >"$LP_COUNT_FILE"
sleep 60
SH
chmod +x "$WORK/fake_ignore_int.sh"
printf 'forced-termination-payload' >"$WORK/forced.in"
LP_PID_FILE="$WORK/forced.pid" LP_COUNT_FILE="$WORK/forced.count" timeout 25 "$ENGINE" \
  --stream-scene "$WORK/fake_ignore_int.sh" "$WORK/forced.flv" 1280x720 30 4000 libx264 0 0 \
  <"$WORK/forced.in" >"$WORK/forced.jsonl" 2>"$WORK/forced.err"
FORCED_EXIT=$?
if [ "$FORCED_EXIT" -ne 0 ] && [ "$FORCED_EXIT" -ne 124 ]; then
  pass "forced encoder returns an error status ($FORCED_EXIT)"
else
  fail "forced encoder returned $FORCED_EXIT"
fi
assert_file_contains "forced termination is reported as an error" "$WORK/forced.jsonl" '"state":"error"'
assert_file_contains "forced termination is explicit" "$WORK/forced.jsonl" '"forced":true'
assert_file_contains "forced termination reports SIGKILL" "$WORK/forced.jsonl" '"signal":9'
assert_file_contains "forced termination reports the watchdog" "$WORK/forced.jsonl" '"exitWatchdog":true'
assert_file_contains "forced termination is still classified as expected shutdown" "$WORK/forced.jsonl" '"shutdownExpected":true'
if [ -f "$WORK/forced.pid" ]; then
  assert_pid_gone "$(cat "$WORK/forced.pid")" "forced encoder process group was reaped"
else
  fail "forced test could not observe the fake encoder pid"
fi

echo
if [ "$FAILURES" -ne 0 ]; then
  echo "native supervisor tests: $FAILURES failure(s)"
  exit 1
fi
echo "native supervisor tests: all passed"
