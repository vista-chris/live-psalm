/**
 * Closed-loop stream recovery primitives.
 *
 * - AdaptiveBitrateController reacts to transport backpressure/dropped video
 *   packets and adjusts the live WebCodecs encoder bitrate, like OBS's dynamic
 *   bitrate (DBR). It steps down quickly, holds, then probes upward gradually.
 * - reconnectDelayMs adds exponential backoff + jitter to the reconnect loop so
 *   a transient ISP/ingest outage does not exhaust a handful of retries in half
 *   a minute.
 */

export const MAX_RECONNECT_ATTEMPTS = 20;
export const RECONNECT_BASE_MS = 1000;
export const RECONNECT_MAX_MS = 60_000;
export const RECONNECT_FACTOR = 1.7;

export function reconnectDelayMs(attempt: number, random: () => number = Math.random): number {
  const n = Math.max(1, Math.floor(attempt));
  const base = Math.min(RECONNECT_MAX_MS, RECONNECT_BASE_MS * Math.pow(RECONNECT_FACTOR, n - 1));
  const jitter = 0.85 + Math.max(0, Math.min(1, random())) * 0.3;
  return Math.max(250, Math.round(Math.min(RECONNECT_MAX_MS, base * jitter)));
}

export interface AdaptiveTransportStats {
  lastLatencyMs: number;
  averageLatencyMs: number;
  queuedBytes: number;
  maxQueuedBytes: number;
  awaitingKeyframe: boolean;
  packetsDropped: number;
  bytesDropped: number;
}

export interface AdaptiveBitrateSample {
  nowMs: number;
  video: AdaptiveTransportStats;
  encoderQueueSize?: number;
}

export interface AdaptiveBitrateDecision {
  kbps: number;
  reason: 'congestion' | 'probe-up';
  detail: string;
}

export interface AdaptiveBitrateOptions {
  initialKbps: number;
  maxKbps: number;
  minKbps?: number;
  stepDownRatio?: number;
  stepUpRatio?: number;
  /** Minimum interval between downward steps. */
  downHoldMs?: number;
  /** Minimum interval between upward probes. */
  upHoldMs?: number;
  queuePressureRatio?: number;
  latencyPressureMs?: number;
}

/**
 * Pure controller (no timers/DOM) so it can be unit tested deterministically.
 * Call sample() with the latest transport stats; when a decision is returned,
 * apply it asynchronously then call markApplied().
 */
export class AdaptiveBitrateController {
  private readonly minKbps: number;
  private readonly maxKbps: number;
  private currentKbps: number;
  private readonly stepDownRatio: number;
  private readonly stepUpRatio: number;
  private readonly downHoldMs: number;
  private readonly upHoldMs: number;
  private readonly queuePressureRatio: number;
  private readonly latencyPressureMs: number;
  private lastDecisionAt = -Infinity;
  private pending = false;
  private previousDroppedPackets = 0;
  private previousDroppedBytes = 0;
  private previousAwaitingKeyframe = false;

  constructor(options: AdaptiveBitrateOptions) {
    const max = Math.max(400, Math.round(options.maxKbps));
    this.maxKbps = max;
    this.minKbps = Math.max(
      300,
      Math.min(
        max,
        Math.round(options.minKbps ?? Math.max(400, Math.min(800, options.initialKbps * 0.3)))
      )
    );
    this.currentKbps = Math.max(this.minKbps, Math.min(max, Math.round(options.initialKbps)));
    this.stepDownRatio = options.stepDownRatio ?? 0.8;
    this.stepUpRatio = options.stepUpRatio ?? 1.1;
    this.downHoldMs = options.downHoldMs ?? 2500;
    this.upHoldMs = options.upHoldMs ?? 10_000;
    this.queuePressureRatio = options.queuePressureRatio ?? 0.55;
    this.latencyPressureMs = options.latencyPressureMs ?? 700;
  }

  get current(): number {
    return this.currentKbps;
  }

  get max(): number {
    return this.maxKbps;
  }

  get min(): number {
    return this.minKbps;
  }

  /** Returns a new bitrate if the current congestion/cooldown state warrants one. */
  sample(sample: AdaptiveBitrateSample): AdaptiveBitrateDecision | null {
    const { video, nowMs } = sample;
    const droppedPacketsDelta = Math.max(0, video.packetsDropped - this.previousDroppedPackets);
    const droppedBytesDelta = Math.max(0, video.bytesDropped - this.previousDroppedBytes);
    this.previousDroppedPackets = video.packetsDropped;
    this.previousDroppedBytes = video.bytesDropped;
    const awaitingStarted = video.awaitingKeyframe && !this.previousAwaitingKeyframe;
    this.previousAwaitingKeyframe = video.awaitingKeyframe;

    if (this.pending) return null;

    const maxQueue = Math.max(1, video.maxQueuedBytes || 1);
    const queueRatio = video.queuedBytes / maxQueue;
    const latency = Math.max(video.lastLatencyMs || 0, video.averageLatencyMs || 0);
    const congested =
      awaitingStarted ||
      droppedPacketsDelta > 0 ||
      droppedBytesDelta > 0 ||
      queueRatio >= this.queuePressureRatio ||
      latency >= this.latencyPressureMs;
    const elapsedSinceDecision = nowMs - this.lastDecisionAt;

    if (congested && this.currentKbps > this.minKbps && elapsedSinceDecision >= this.downHoldMs) {
      const next = Math.max(
        this.minKbps,
        Math.floor((this.currentKbps * this.stepDownRatio) / 50) * 50
      );
      const kbps = Math.min(this.currentKbps - 50, next);
      if (kbps >= this.minKbps) {
        this.pending = true;
        return {
          kbps,
          reason: 'congestion',
          detail: `queue ${Math.round(queueRatio * 100)}%, latency ${Math.round(latency)}ms`
        };
      }
    }

    if (
      !congested &&
      this.currentKbps < this.maxKbps &&
      elapsedSinceDecision >= this.upHoldMs
    ) {
      const next = Math.min(
        this.maxKbps,
        Math.max(this.currentKbps + 50, Math.round((this.currentKbps * this.stepUpRatio) / 50) * 50)
      );
      if (next > this.currentKbps) {
        this.pending = true;
        return {
          kbps: next,
          reason: 'probe-up',
          detail: `stable for ${Math.round(elapsedSinceDecision / 1000)}s`
        };
      }
    }
    return null;
  }

  /** Completes the async encoder reconfigure requested by sample(). */
  markApplied(kbps: number, success: boolean, nowMs: number = typeof performance !== 'undefined' ? performance.now() : Date.now()) {
    this.pending = false;
    this.lastDecisionAt = nowMs;
    if (success) this.currentKbps = Math.max(this.minKbps, Math.min(this.maxKbps, Math.round(kbps)));
  }
}
