import { afterEach, describe, expect, it, vi } from 'vitest';
import { acquireStream, getSourceStreamCounts, releaseStream } from '../src/scene/sourceStreams';
import { acquireSharedVideo, getSharedVideoCounts, releaseSharedVideo } from '../src/scene/sharedVideos';
import { sceneLibrary } from '../src/scene/store';
import { createCameraElement, createScene } from '../src/scene/types';

describe('persistent capture sources', () => {
  afterEach(() => {
    for (const scene of sceneLibrary.get().scenes) {
      if (scene.id.startsWith('capture-persist-test-')) sceneLibrary.deleteScene(scene.id);
    }
  });

  it('keeps the capture stream open while a saved scene still references the camera', async () => {
    const camera = createCameraElement({ deviceId: 'persist-cam' });
    const scene = createScene('Persistent capture test', {
      id: `capture-persist-test-${Date.now()}`,
      elements: [camera]
    });
    sceneLibrary.addScene(scene);
    const track = { stop: vi.fn() };
    const stream = { getTracks: () => [track] } as unknown as MediaStream;
    const factory = vi.fn(async () => stream);

    const first = await acquireStream('camera:persist-cam', factory);
    releaseStream('camera:persist-cam');
    expect(track.stop).not.toHaveBeenCalled();
    expect(getSourceStreamCounts()).toEqual({ streams: 1, leases: 0 });

    const second = await acquireStream('camera:persist-cam', factory);
    expect(second).toBe(first);
    expect(factory).toHaveBeenCalledOnce();
    releaseStream('camera:persist-cam');

    sceneLibrary.deleteScene(scene.id);
    expect(track.stop).toHaveBeenCalledOnce();
    expect(getSourceStreamCounts()).toEqual({ streams: 0, leases: 0 });
  });

  it('keeps the shared video decoder playing when preview switches away and back', () => {
    const camera = createCameraElement({ deviceId: 'persist-video' });
    const scene = createScene('Persistent video test', {
      id: `capture-persist-test-${Date.now()}-video`,
      elements: [camera]
    });
    sceneLibrary.addScene(scene);
    const cleanup = vi.fn();
    const factory = vi.fn(() => ({ pause: vi.fn() } as unknown as HTMLVideoElement));

    const first = acquireSharedVideo('camera:persist-video', factory, cleanup);
    releaseSharedVideo('camera:persist-video');
    expect(cleanup).not.toHaveBeenCalled();
    expect(getSharedVideoCounts()).toEqual({ videos: 1, leases: 0 });

    const second = acquireSharedVideo('camera:persist-video', factory, cleanup);
    expect(second).toBe(first);
    expect(factory).toHaveBeenCalledOnce();
    releaseSharedVideo('camera:persist-video');

    sceneLibrary.deleteScene(scene.id);
    expect(cleanup).toHaveBeenCalledOnce();
    expect(getSharedVideoCounts()).toEqual({ videos: 0, leases: 0 });
  });
});
