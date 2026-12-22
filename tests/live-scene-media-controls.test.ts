import { describe, expect, it, vi } from 'vitest';
import { getLiveSceneMediaElements } from '../src/components/LiveSceneMediaControls';
import {
  getRegisteredSceneMediaCount,
  getSceneMediaVideo,
  registerSceneMediaVideo,
  subscribeSceneMediaVideos
} from '../src/scene/sceneMediaRegistry';
import { createMediaElement, createScene } from '../src/scene/types';

describe('live scene media controls', () => {
  it('lists only visible media with a source for the live transport', () => {
    const visible = createMediaElement({ name: 'Welcome', src: 'https://example.com/welcome.mp4' });
    const hidden = createMediaElement({ name: 'Hidden', src: 'https://example.com/hidden.mp4', visible: false });
    const empty = createMediaElement({ name: 'Empty', src: '' });
    const scene = createScene('Media scene', { elements: [visible, hidden, empty] });
    expect(getLiveSceneMediaElements(scene)).toEqual([visible]);
    expect(getLiveSceneMediaElements(null)).toEqual([]);
  });

  it('publishes the actual broadcast video element and removes it on cleanup', () => {
    const video = {} as HTMLVideoElement;
    const listener = vi.fn();
    const unsubscribe = subscribeSceneMediaVideos(listener);
    const unregister = registerSceneMediaVideo('scene-1', 'el-1', video);
    expect(getSceneMediaVideo('scene-1', 'el-1')).toBe(video);
    expect(getRegisteredSceneMediaCount()).toBe(1);
    expect(listener).toHaveBeenCalledTimes(1);

    unregister();
    expect(getSceneMediaVideo('scene-1', 'el-1')).toBeNull();
    expect(getRegisteredSceneMediaCount()).toBe(0);
    expect(listener).toHaveBeenCalledTimes(2);
    unregister();
    expect(listener).toHaveBeenCalledTimes(2);
    unsubscribe();
  });
});
