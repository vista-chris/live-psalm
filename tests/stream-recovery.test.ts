import { describe, expect, it } from 'vitest';
import {
  AdaptiveBitrateController,
  MAX_RECONNECT_ATTEMPTS,
  reconnectDelayMs,
  type AdaptiveTransportStats
} from '../src/services/streamRecovery';

const quiet: AdaptiveTransportStats = {
  lastLatencyMs: 40,
  averageLatencyMs: 35,
  queuedBytes: 0,
  maxQueuedBytes: 4 * 1024 * 1024,
  awaitingKeyframe: false,
  packetsDropped: 0,
  bytesDropped: 0
};

describe('stream recovery', () => {
  it('backs off exponentially with bounded jitter', () => {
    expect(reconnectDelayMs(1, () => 0.5)).toBe(1000);
    expect(reconnectDelayMs(2, () => 0.5)).toBe(1700);
    expect(reconnectDelayMs(3, () => 0.5)).toBe(2890);
    expect(reconnectDelayMs(40, () => 0.5)).toBeLessThanOrEqual(60_000);
    expect(reconnectDelayMs(1, () => 0)).toBe(850);
    expect(reconnectDelayMs(1, () => 1)).toBe(1150);
    expect(MAX_RECONNECT_ATTEMPTS).toBeGreaterThanOrEqual(20);
  });

  it('steps down on transport pressure, holds, then probes back up', () => {
    const controller = new AdaptiveBitrateController({
      initialKbps: 4000,
      maxKbps: 4000,
      downHoldMs: 2000,
      upHoldMs: 10_000
    });
    expect(controller.sample({ nowMs: 1000, video: quiet })).toBeNull();

    const first = controller.sample({
      nowMs: 2000,
      video: { ...quiet, queuedBytes: 3 * 1024 * 1024 }
    });
    expect(first).toMatchObject({ kbps: 3200, reason: 'congestion' });
    controller.markApplied(3200, true, 2000);
    expect(controller.current).toBe(3200);

    // Cooldown prevents reacting to every telemetry sample.
    expect(
      controller.sample({
        nowMs: 2500,
        video: { ...quiet, queuedBytes: 3 * 1024 * 1024 }
      })
    ).toBeNull();

    const second = controller.sample({
      nowMs: 4500,
      video: { ...quiet, queuedBytes: 3 * 1024 * 1024 }
    });
    expect(second).toMatchObject({ kbps: 2550, reason: 'congestion' });
    controller.markApplied(2550, true, 4500);

    // Stable network: wait for the upward hold window, then probe up.
    expect(controller.sample({ nowMs: 5000, video: quiet })).toBeNull();
    const up = controller.sample({ nowMs: 15000, video: quiet });
    expect(up).toMatchObject({ reason: 'probe-up' });
    expect(up!.kbps).toBeGreaterThan(2550);
    expect(up!.kbps).toBeLessThanOrEqual(4000);
  });

  it('reacts to dropped packets and a newly entered keyframe-recovery state', () => {
    const controller = new AdaptiveBitrateController({
      initialKbps: 4000,
      maxKbps: 4000,
      downHoldMs: 1000
    });
    controller.sample({ nowMs: 1000, video: quiet });
    const dropped = controller.sample({
      nowMs: 2500,
      video: { ...quiet, packetsDropped: 1, bytesDropped: 200_000 }
    });
    expect(dropped).toMatchObject({ reason: 'congestion' });
    controller.markApplied(dropped!.kbps, true, 2500);

    const another = new AdaptiveBitrateController({
      initialKbps: 4000,
      maxKbps: 4000,
      downHoldMs: 1000
    });
    another.sample({ nowMs: 1000, video: quiet });
    expect(
      another.sample({
        nowMs: 2100,
        video: { ...quiet, awaitingKeyframe: true }
      })
    ).toMatchObject({ reason: 'congestion' });
  });

  it('does not go below the floor and stays unchanged when reconfigure fails', () => {
    const controller = new AdaptiveBitrateController({
      initialKbps: 700,
      maxKbps: 4000,
      minKbps: 500,
      downHoldMs: 0
    });
    const decision = controller.sample({
      nowMs: 1000,
      video: { ...quiet, lastLatencyMs: 2000 }
    });
    expect(decision?.kbps).toBeGreaterThanOrEqual(500);
    controller.markApplied(decision!.kbps, false, 1000);
    expect(controller.current).toBe(700);
    expect(
      controller.sample({
        nowMs: 1001,
        video: { ...quiet, lastLatencyMs: 2000 }
      })
    ).not.toBeNull();
  });
});
