import { describe, expect, it } from 'vitest';
import { MediaClock } from '../src/services/mediaClock';

describe('MediaClock', () => {
  it('maps video timestamps through the shared origin without re-deriving them', () => {
    const clock = new MediaClock(1_000_000);
    expect(clock.mapVideoTimestampUs(1_033_333)).toBe(33_333);
    expect(clock.mapVideoTimestampUs(2_000_000)).toBe(1_000_000);
    // A video timestamp is never influenced by the current wall clock.
    expect(clock.mapVideoTimestampUs(1_000_000)).toBe(0);
  });

  it('anchors audio and video to the same session origin', () => {
    const clock = new MediaClock(1_000_000);
    expect(clock.mapVideoTimestampUs(1_033_333)).toBe(33_333);

    // AudioData timestamps may start at an arbitrary device epoch.
    const first = clock.mapAudioTimestampUs(5_000_000, 1_050_000, 20_000);
    expect(first.timestampUs).toBe(50_000);
    expect(first.discontinuity).toBe(false);

    const second = clock.mapAudioTimestampUs(5_020_000, 1_070_000, 20_000);
    expect(second.timestampUs).toBe(70_000);
    expect(second.discontinuity).toBe(false);
    expect(clock.mapVideoTimestampUs(1_050_000)).toBe(50_000);
  });

  it('keeps audio on the common clock when the audio device clock runs fast', () => {
    const clock = new MediaClock(0);
    let last = 0;
    for (let i = 0; i <= 300; i += 1) {
      // 1 % fast audio clock, 20 ms chunks.
      last = clock.mapAudioTimestampUs(i * 20_200, i * 20_000, 20_200).timestampUs;
    }
    const stats = clock.getStats();
    expect(stats.audioRate).toBeGreaterThan(1.005);
    expect(stats.audioRate).toBeLessThanOrEqual(1.015);
    expect(stats.audioDriftMs).toBeGreaterThan(40);
    // 6.06 s of audio timestamps must land close to the 6.00 s wall timeline.
    expect(last).toBeGreaterThan(5_980_000);
    expect(last).toBeLessThan(6_020_000);
  });

  it('re-anchors after a device-recovery timestamp discontinuity and stays monotonic', () => {
    const clock = new MediaClock(0);
    let previous = 0;
    let previousAudio = 10_000_000;
    for (let i = 0; i <= 100; i += 1) {
      const mapped = clock.mapAudioTimestampUs(
        previousAudio + i * 20_000,
        1_000_000 + i * 20_000,
        20_000
      );
      expect(mapped.discontinuity).toBe(false);
      expect(mapped.timestampUs).toBeGreaterThanOrEqual(previous);
      previous = mapped.timestampUs;
    }

    const wallAtJump = 1_000_000 + 101 * 20_000;
    const jumped = clock.mapAudioTimestampUs(
      previousAudio + 101 * 20_000 - 500_000,
      wallAtJump,
      20_000
    );
    expect(jumped.discontinuity).toBe(true);
    // The new segment is anchored to the wall/common clock instead of being
    // pulled 500 ms back into the already-written timeline.
    expect(jumped.timestampUs).toBeGreaterThan(previous);
    expect(jumped.timestampUs).toBeGreaterThanOrEqual(wallAtJump - 2_000);
    expect(jumped.timestampUs).toBeLessThanOrEqual(wallAtJump + 2_000);

    const after = clock.mapAudioTimestampUs(
      previousAudio + 102 * 20_000 - 500_000,
      wallAtJump + 20_000,
      20_000
    );
    expect(after.discontinuity).toBe(false);
    expect(after.timestampUs).toBeGreaterThanOrEqual(jumped.timestampUs + 19_000);
    expect(clock.getStats().audioDiscontinuities).toBe(1);
  });

  it('resets all audio timing state for a new session', () => {
    const clock = new MediaClock(0);
    clock.mapAudioTimestampUs(1_000_000, 1_000_000, 20_000);
    clock.mapAudioTimestampUs(1_020_000, 1_020_000, 20_000);
    expect(clock.getStats().audioChunks).toBe(2);
    clock.reset();
    expect(clock.getStats().audioChunks).toBe(0);
    expect(clock.getStats().audioDriftMs).toBe(0);
    const first = clock.mapAudioTimestampUs(5_000_000, 2_000_000, 20_000);
    expect(first.timestampUs).toBe(2_000_000);
  });

  it('reports the latest and peak audio-minus-video presentation offset', () => {
    const clock = new MediaClock(1_000_000);
    clock.mapVideoTimestampUs(1_033_333); // 33.333 ms
    clock.mapAudioTimestampUs(5_000_000, 1_050_000, 20_000); // 50 ms
    expect(clock.getStats().avSyncOffsetMs).toBeCloseTo(16.667, 2);
    expect(clock.getStats().avSyncPeakOffsetMs).toBeCloseTo(16.667, 2);

    clock.mapVideoTimestampUs(1_050_000); // now both streams are at 50 ms
    expect(clock.getStats().avSyncOffsetMs).toBe(0);
    expect(clock.getStats().avSyncPeakOffsetMs).toBeCloseTo(16.667, 2);
    clock.reset();
    expect(clock.getStats().avSyncOffsetMs).toBe(0);
    expect(clock.getStats().avSyncPeakOffsetMs).toBe(0);
  });
});
