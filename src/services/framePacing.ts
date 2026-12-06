/**
 * Frame pacing helpers for the WebCodecs streamer.
 *
 * Kept as pure functions so the timing rules can be unit-tested without a
 * browser: the encoder timestamps must sit on an exact rational grid, and the
 * drop decision must be predictable when the encoder falls behind.
 */

export const KEYFRAME_INTERVAL_SECONDS = 2;
export const MAX_VIDEO_QUEUE = 3;

/** Microseconds per frame for a requested frame rate (rounded once). */
export function frameIntervalUs(fps: number): number {
  const rounded = Math.round(Number(fps));
  // 0, negatives and NaN fall back to 30 fps; above 120 is clamped.
  const safeFps = Number.isFinite(rounded) && rounded >= 1 ? Math.min(120, rounded) : 30;
  return Math.round(1_000_000 / safeFps);
}

/**
 * Timestamp for frame `index`, anchored at `startUs`.  Using index × interval
 * (instead of "now") keeps the stream CFR and free of cumulative drift even
 * when a timer tick is late or a frame is dropped.
 */
export function frameTimestampUs(startUs: number, index: number, intervalUs: number): number {
  return startUs + index * intervalUs;
}

/** True when the encoder queue is deep enough that the next frame should be dropped. */
export function shouldDropForBackpressure(queueSize: number, maxQueue = MAX_VIDEO_QUEUE): boolean {
  return queueSize >= maxQueue;
}

/**
 * True when this frame must be encoded as a keyframe: an explicit request, or
 * the periodic GOP boundary.  A dropped frame still advances the index, so the
 * GOP stays regular in stream time.
 */
export function keyframeDue(
  index: number,
  fps: number,
  requested: boolean,
  intervalSeconds = KEYFRAME_INTERVAL_SECONDS
): boolean {
  if (requested) return true;
  const perKeyframe = Math.max(1, Math.round(Math.max(1, fps) * intervalSeconds));
  return index % perKeyframe === 0;
}
