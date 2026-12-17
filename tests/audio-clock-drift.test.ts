import { describe, expect, it } from 'vitest';
import { AudioClockDrift } from '../src/services/audioClockDrift';

describe('AudioClockDrift', () => {
  it('reports no drift when audio time and wall time advance together', () => {
    const drift = new AudioClockDrift(1);
    for (let i = 0; i < 100; i += 1) {
      drift.sample(i * 20_000, i * 20_000);
    }
    expect(drift.stats.driftMs).toBe(0);
    expect(drift.stats.peakDriftMs).toBe(0);
    expect(drift.isDrifting).toBe(false);
  });

  it('detects an audio clock that runs fast', () => {
    const drift = new AudioClockDrift(1);
    // Audio advances 1% faster than the wall clock over 60 seconds.
    for (let second = 0; second <= 60; second += 1) {
      drift.sample(second * 1_010_000, second * 1_000_000);
    }
    expect(drift.stats.driftMs).toBe(600);
    expect(drift.stats.peakDriftMs).toBe(600);
    expect(drift.isDrifting).toBe(true);
  });

  it('smooths packet jitter instead of alarming on one late packet', () => {
    const drift = new AudioClockDrift(0.05);
    for (let i = 0; i < 200; i += 1) {
      drift.sample(i * 20_000, i * 20_000 + (i % 2 === 0 ? 0 : 15_000));
    }
    // Alternating 15 ms jitter is averaged down, not treated as drift.
    expect(Math.abs(drift.stats.driftMs)).toBeLessThan(10);
    expect(drift.isDrifting).toBe(false);
  });

  it('ignores non-finite samples and resets cleanly', () => {
    const drift = new AudioClockDrift(1);
    drift.sample(Number.NaN, 0);
    drift.sample(0, Number.NaN);
    expect(drift.stats.samples).toBe(0);
    drift.sample(0, 0);
    drift.sample(1_000_000, 1_000_000);
    expect(drift.stats.samples).toBe(1);
    drift.reset();
    expect(drift.stats).toEqual({ driftMs: 0, peakDriftMs: 0, samples: 0 });
  });

  it('uses the first sample as the origin regardless of its absolute value', () => {
    const drift = new AudioClockDrift(1);
    drift.sample(9_000_000, 5_000_000);
    drift.sample(9_500_000, 5_500_000);
    expect(drift.stats.driftMs).toBe(0);
  });

  it('exposes the smoothed offset and clock rate used by the session clock', () => {
    const drift = new AudioClockDrift(1);
    for (let i = 0; i <= 100; i += 1) {
      drift.sample(i * 20_200, i * 20_000);
    }
    expect(drift.rate).toBeCloseTo(1.01, 3);
    expect(drift.smoothedDriftUs).toBeCloseTo(20_000, 0);
    expect(drift.stats.driftMs).toBeCloseTo(20, 0);
  });
});
