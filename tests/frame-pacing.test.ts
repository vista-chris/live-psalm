import { describe, expect, it } from 'vitest';
import {
  MAX_VIDEO_QUEUE,
  frameIntervalUs,
  frameTimestampUs,
  keyframeDue,
  shouldDropForBackpressure
} from '../src/services/framePacing';

describe('frameIntervalUs', () => {
  it('produces the correct interval for the standard broadcast rates', () => {
    expect(frameIntervalUs(30)).toBe(33333);
    expect(frameIntervalUs(25)).toBe(40000);
    expect(frameIntervalUs(24)).toBe(41667);
    expect(frameIntervalUs(50)).toBe(20000);
    expect(frameIntervalUs(60)).toBe(16667);
  });

  it('clamps nonsense frame rates instead of dividing by zero', () => {
    expect(frameIntervalUs(0)).toBe(frameIntervalUs(30));
    expect(frameIntervalUs(-5)).toBe(frameIntervalUs(30));
    expect(frameIntervalUs(1000)).toBe(frameIntervalUs(120));
  });
});

describe('frameTimestampUs', () => {
  it('sits on an exact CFR grid with no cumulative drift', () => {
    const interval = frameIntervalUs(30);
    const start = 1_000_000;
    for (let index = 0; index < 30 * 60 * 60; index += 997) {
      expect(frameTimestampUs(start, index, interval)).toBe(start + index * interval);
    }
  });

  it('keeps timestamps strictly increasing across a dropped frame', () => {
    const interval = frameIntervalUs(30);
    const start = 500_000;
    const before = frameTimestampUs(start, 10, interval);
    // frame 11 dropped; the next encoded frame is 12
    const after = frameTimestampUs(start, 12, interval);
    expect(after).toBeGreaterThan(before);
    expect(after - before).toBe(2 * interval);
  });
});

describe('shouldDropForBackpressure', () => {
  it('encodes while the queue has room and drops at the ceiling', () => {
    expect(shouldDropForBackpressure(0)).toBe(false);
    expect(shouldDropForBackpressure(MAX_VIDEO_QUEUE - 1)).toBe(false);
    expect(shouldDropForBackpressure(MAX_VIDEO_QUEUE)).toBe(true);
    expect(shouldDropForBackpressure(MAX_VIDEO_QUEUE + 5)).toBe(true);
  });

  it('honours an explicit ceiling', () => {
    expect(shouldDropForBackpressure(4, 5)).toBe(false);
    expect(shouldDropForBackpressure(5, 5)).toBe(true);
  });
});

describe('keyframeDue', () => {
  it('requests a keyframe immediately when asked', () => {
    expect(keyframeDue(1, 30, true)).toBe(true);
  });

  it('schedules keyframes every two seconds by default', () => {
    const fps = 30;
    const expected = [];
    for (let index = 0; index <= fps * 6; index += 1) {
      if (keyframeDue(index, fps, false)) expected.push(index);
    }
    expect(expected).toEqual([0, 60, 120, 180]);
  });

  it('follows the configured frame rate', () => {
    const rates = [24, 25, 30, 50, 60];
    for (const fps of rates) {
      const perKeyframe = Math.round(fps * 2);
      expect(keyframeDue(perKeyframe, fps, false)).toBe(true);
      expect(keyframeDue(perKeyframe + 1, fps, false)).toBe(false);
    }
  });
});
