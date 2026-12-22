import { describe, expect, it, vi } from 'vitest';
import { acquireSharedVideo, getSharedVideoCounts, releaseSharedVideo } from '../src/scene/sharedVideos';

describe('shared scene video decoders', () => {
  it('reuses one video element for every active surface and releases it with the last reader', () => {
    const cleanup = vi.fn();
    const factory = vi.fn(() => ({ paused: false } as unknown as HTMLVideoElement));
    const first = acquireSharedVideo('camera:cam-a', factory, cleanup);
    const second = acquireSharedVideo('camera:cam-a', factory, cleanup);
    expect(second).toBe(first);
    expect(factory).toHaveBeenCalledOnce();
    expect(getSharedVideoCounts()).toEqual({ videos: 1, leases: 2 });

    releaseSharedVideo('camera:cam-a');
    expect(cleanup).not.toHaveBeenCalled();
    expect(getSharedVideoCounts()).toEqual({ videos: 1, leases: 1 });

    releaseSharedVideo('camera:cam-a');
    expect(cleanup).toHaveBeenCalledOnce();
    expect(getSharedVideoCounts()).toEqual({ videos: 0, leases: 0 });

    acquireSharedVideo('camera:cam-a', factory, cleanup);
    expect(factory).toHaveBeenCalledTimes(2);
    releaseSharedVideo('camera:cam-a');
  });
});
