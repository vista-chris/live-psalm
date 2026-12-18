import { describe, expect, it } from 'vitest';
import { getBroadcastCanvasResolution } from '../src/services/broadcastOutput';
import { JPEG_QUALITY, MAX_FEED_FPS, MAX_FRAME_WIDTH } from '../src/services/programFeed';

describe('program feed quality', () => {
  it('keeps the stream-resolution canvas when not mirroring to Audience', () => {
    expect(getBroadcastCanvasResolution({ width: 1280, height: 720, fps: 30 }, false)).toEqual({
      width: 1280,
      height: 720,
      fps: 30
    });
  });

  it('raises the mirrored Audience canvas to at least 1080p', () => {
    expect(getBroadcastCanvasResolution({ width: 1280, height: 720, fps: 30 }, true)).toMatchObject({
      width: 1920,
      height: 1080
    });
    expect(getBroadcastCanvasResolution({ width: 1920, height: 1080, fps: 60 }, true)).toMatchObject({
      width: 1920,
      height: 1080,
      fps: 60
    });
    const sd = getBroadcastCanvasResolution({ width: 854, height: 480, fps: 30 }, true);
    expect(sd.width).toBeGreaterThanOrEqual(1920);
    expect(sd.height).toBeGreaterThanOrEqual(1080);
    expect(sd.width % 2).toBe(0);
    expect(sd.height % 2).toBe(0);
  });

  it('uses a high-quality, full-frame-rate, even-dimensioned JPEG feed', () => {
    expect(JPEG_QUALITY).toBeGreaterThanOrEqual(0.9);
    expect(MAX_FRAME_WIDTH).toBeGreaterThanOrEqual(1920);
    expect(MAX_FEED_FPS).toBeGreaterThanOrEqual(60);
  });
});
