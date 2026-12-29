#!/usr/bin/env bash
# Native engine smoke/regression tests.
#
# These exercise the real binaries with the real ffmpeg on this machine.  They
# cover the failures that used to take the broadcast down:
#   * a wedged encoder must never deadlock the relay (the stdin/stderr deadlock)
#   * a stalled encoder is detected, killed and reaped
#   * SIGTERM shuts the whole process group down (no orphaned ffmpeg)
#   * the selected resolution and frame rate are actually applied
#   * encoder probing reports availability with a reason
#
# Usage: bash tests/native-engine.test.sh
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ENGINE="$ROOT/native/live_psalms_engine"
FFMPEG="$(command -v ffmpeg || true)"
FFPROBE="$(command -v ffprobe || true)"
WORK="$(mktemp -d)"
FAILURES=0
TMP_PIDS=()

cleanup() {
  for pid in "${TMP_PIDS[@]:-}"; do
    [ -n "$pid" ] && kill -9 "$pid" 2>/dev/null || true
  done
  rm -rf "$WORK"
}
trap cleanup EXIT

pass() { printf '  ok   %s\n' "$1"; }
fail() {
  printf '  FAIL %s\n' "$1"
  FAILURES=$((FAILURES + 1))
}
assert_contains() {
  if printf '%s' "$2" | grep -q -- "$3"; then pass "$1"; else fail "$1 (expected '$3')"; fi
}
assert_file_contains() {
  if grep -q -- "$3" "$2"; then pass "$1"; else fail "$1 (expected '$3' in $2)"; fi
}

echo "== building native engine"
if ! make -C "$ROOT/native" >"$WORK/build.log" 2>&1; then
  cat "$WORK/build.log"
  echo "native build failed"
  exit 1
fi
pass "make -C native"

if [ ! -x "$ENGINE" ]; then
  echo "engine binary missing"
  exit 1
fi

echo "== status and version"
STATUS="$("$ENGINE" --status)"
assert_contains "status reports version 2.x" "$STATUS" '"version":"2.'
assert_contains "status reports the protocol version" "$STATUS" '"protocolVersion":1'
VERSION="$("$ENGINE" --version)"
assert_contains "--version works" "$VERSION" '"protocolVersion":1'

echo "== compositor self-test"
SELFTEST="$("$ENGINE" --selftest)"
assert_contains "scalar and vectorised compositor agree" "$SELFTEST" '"ok":true'
assert_contains "self-test reports its backend" "$SELFTEST" '"backend":"'

echo "== NDI raw receiver self-test"
NDI_RECEIVER="$ROOT/native/ndi_receiver"
if NDI_SELFTEST="$("$NDI_RECEIVER" --selftest 1 320 180)"; then
  pass "ndi_receiver conversion and zero-copy self-test exits 0"
else
  fail "ndi_receiver self-test failed"
fi
assert_contains "receiver reports zero-copy raw publishing" "$NDI_SELFTEST" '"zeroCopy":true'
assert_contains "receiver publishes raw frames" "$NDI_SELFTEST" '"rawPublished":'

if [ -n "$FFMPEG" ]; then
  echo "== encoder probing"
  PROBE="$("$ENGINE" --probe-encoder "$FFMPEG" libx264 || true)"
  assert_contains "libx264 probe succeeds" "$PROBE" '"available":true'
  HWV="$("$ENGINE" --probe-encoder "$FFMPEG" h264_nvenc || true)"
  assert_contains "unavailable hardware reports a reason" "$HWV" '"reason":"'

  DETECT="$("$ENGINE" --detect-encoders "$FFMPEG")"
  assert_contains "detect lists libx264" "$DETECT" '"libx264"'
  assert_contains "detect includes per-encoder details" "$DETECT" '"encoderDetails"'
  assert_contains "detect reports the ffmpeg version" "$DETECT" '"version":"ffmpeg'
fi

if [ -n "$FFMPEG" ] && [ -n "$FFPROBE" ]; then
  echo "== resolution, frame rate and clean EOF"
  "$FFMPEG" -hide_banner -loglevel error \
    -f lavfi -i testsrc=size=640x360:rate=30 \
    -f lavfi -i sine=frequency=440:sample_rate=48000 \
    -t 2 -c:v libvpx -b:v 1M -c:a libopus -y "$WORK/src.webm" >/dev/null 2>&1
  if [ -s "$WORK/src.webm" ]; then
    timeout 90 "$ENGINE" --stream-scene "$FFMPEG" "$WORK/out.flv" 1280x720 25 4000 libx264 0 0 \
      <"$WORK/src.webm" >"$WORK/encode.jsonl" 2>/dev/null
    ENCODE_EXIT=$?
    if [ "$ENCODE_EXIT" -eq 0 ]; then pass "encode exits 0 after EOF"; else fail "encode exited $ENCODE_EXIT"; fi
    assert_file_contains "config event reports the applied size" "$WORK/encode.jsonl" '"width":1280'
    assert_file_contains "config event reports the applied fps" "$WORK/encode.jsonl" '"fps":25'
    PROBE_OUT="$("$FFPROBE" -v error -select_streams v:0 -show_entries stream=width,height,r_frame_rate -of csv=p=0 "$WORK/out.flv" 2>/dev/null)"
    if [ "$PROBE_OUT" = "1280,720,25/1" ]; then
      pass "file is actually 1280x720 at 25 fps"
    else
      fail "file geometry is '$PROBE_OUT' (expected 1280,720,25/1)"
    fi
  else
    fail "could not build the WebM fixture (libvpx/opus missing?)"
  fi
fi

# Hardware encode is machine-dependent: run it only when the probe says the
# device actually initialises (the old VA-API probe always said no).
if [ -n "$FFMPEG" ] && [ -n "$FFPROBE" ] && [ -s "$WORK/src.webm" ]; then
  VAAPI_JSON="$("$ENGINE" --probe-encoder "$FFMPEG" h264_vaapi || true)"
  if printf '%s' "$VAAPI_JSON" | grep -q '"available":true'; then
    echo "== hardware encode (h264_vaapi)"
    rm -f "$WORK/vaapi.flv"
    timeout 90 "$ENGINE" --stream-scene "$FFMPEG" "$WORK/vaapi.flv" 1280x720 30 4000 h264_vaapi 0 0 \
      <"$WORK/src.webm" >"$WORK/vaapi.jsonl" 2>/dev/null
    VAAPI_EXIT=$?
    if [ "$VAAPI_EXIT" -eq 0 ]; then pass "VA-API encode exits 0"; else fail "VA-API encode exited $VAAPI_EXIT"; fi
    assert_file_contains "config reports the VA-API encoder" "$WORK/vaapi.jsonl" '"encoder":"h264_vaapi"'
    VAAPI_PROBE="$("$FFPROBE" -v error -select_streams v:0 -show_entries stream=codec_name,width,height -of csv=p=0 "$WORK/vaapi.flv" 2>/dev/null)"
    if [ "$VAAPI_PROBE" = "h264,1280,720" ]; then
      pass "VA-API output is h264 1280x720"
    else
      fail "VA-API output is '$VAAPI_PROBE' (expected h264,1280,720)"
    fi
  else
    echo "== hardware encode (h264_vaapi): skipped, probe reports unavailable"
  fi
fi

echo "== wedged encoder: bounded relay, no deadlock"
cat >"$WORK/fake_encoder.sh" <<'FAKE'
#!/bin/sh
# Never reads stdin, floods stderr, writes its own pid, then sleeps.
trap 'exit 0' INT TERM
echo $$ > "$LP_FAKE_PIDFILE"
i=0
while [ $i -lt 400 ]; do
  echo "frame=   $i fps=30.0 bitrate=6000.0kbits/s speed=1x padding" >&2
  i=$((i + 1))
done
sleep 60
FAKE
chmod +x "$WORK/fake_encoder.sh"
START=$(date +%s)
yes 2>/dev/null | LP_FAKE_PIDFILE="$WORK/fake.pid" timeout 40 "$ENGINE" \
  --stream-scene "$WORK/fake_encoder.sh" "$WORK/never.flv" 1280x720 30 4000 libx264 0 0 \
  >"$WORK/stall.jsonl" 2>/dev/null
STALL_EXIT=$?
ELAPSED=$(($(date +%s) - START))
if [ "$STALL_EXIT" -eq 124 ]; then
  fail "engine hit the 40 s timeout instead of detecting the stall (deadlock)"
else
  pass "engine returned without hanging (${ELAPSED}s)"
fi
if [ "$ELAPSED" -lt 35 ]; then pass "stall detected within the bounded timeout"; else fail "stall detection took ${ELAPSED}s"; fi
assert_file_contains "stall is reported as an error" "$WORK/stall.jsonl" '"stalled":true'
assert_file_contains "backpressure is logged" "$WORK/stall.jsonl" 'backpressure'
if [ -f "$WORK/fake.pid" ]; then
  FAKE_PID="$(cat "$WORK/fake.pid")"
  sleep 1
  if kill -0 "$FAKE_PID" 2>/dev/null; then
    fail "wedged encoder was left running (orphan pid $FAKE_PID)"
    kill -9 "$FAKE_PID" 2>/dev/null || true
  else
    pass "wedged encoder was reaped"
  fi
fi

echo "== SIGTERM tears down the child process group"
cat >"$WORK/term_test.sh" <<'TERM'
#!/bin/bash
yes 2>/dev/null | LP_FAKE_PIDFILE="$2" "$1" --stream-scene "$3" "$4" 1280x720 30 4000 libx264 0 0 \
  >"$5" 2>/dev/null &
# In bash, $! for a pipeline is the pid of its last process (the engine).
ENGINE_PID=$!
sleep 2
kill -TERM "$ENGINE_PID" 2>/dev/null || true
wait "$ENGINE_PID" 2>/dev/null
sleep 1
exit 0
TERM
chmod +x "$WORK/term_test.sh"
bash "$WORK/term_test.sh" "$ENGINE" "$WORK/fake2.pid" "$WORK/fake_encoder.sh" "$WORK/never2.flv" "$WORK/term.jsonl"
sleep 1
if [ -f "$WORK/fake2.pid" ]; then
  FAKE2="$(cat "$WORK/fake2.pid")"
  if kill -0 "$FAKE2" 2>/dev/null; then
    fail "SIGTERM left the encoder running (orphan pid $FAKE2)"
    kill -9 "$FAKE2" 2>/dev/null || true
  else
    pass "SIGTERM reaped the encoder"
  fi
else
  fail "SIGTERM test could not observe the fake encoder"
fi
assert_file_contains "shutdown is reported as ended" "$WORK/term.jsonl" '"state":"ended"'

echo
if [ "$FAILURES" -ne 0 ]; then
  echo "native engine tests: $FAILURES failure(s)"
  exit 1
fi
echo "native engine tests: all passed"
