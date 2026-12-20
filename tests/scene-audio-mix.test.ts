import { describe, expect, it, vi } from 'vitest';
import { SceneAudioMixer } from '../src/scene/sceneAudioMix';
import {
  createMediaElement,
  normaliseMediaVolume,
  normaliseScene
} from '../src/scene/types';
import {
  getSceneAudioTracks,
  sceneAudioInputOptions,
  setSceneAudioTracks,
  subscribeSceneAudio
} from '../src/scene/sceneAudio';
import { audioMonitor } from '../src/services/audioMonitor';

class FakeNode {
  connections: FakeNode[] = [];
  disconnected = false;

  connect(target: FakeNode) {
    this.connections.push(target);
    return target;
  }

  disconnect() {
    this.disconnected = true;
    this.connections = [];
  }
}

class FakeGain extends FakeNode {
  gain = {
    value: 1,
    setTargetAtTime: vi.fn((value: number) => {
      this.gain.value = value;
    })
  };
}

class FakeDestination extends FakeNode {
  channelCount = 2;
  track = {};
  stream = { getAudioTracks: () => [this.track as MediaStreamTrack] };
}

class FakeContext {
  currentTime = 0;
  gains: FakeGain[] = [];
  destinations: FakeDestination[] = [];
  elementSources: Array<FakeNode & { mediaElement: HTMLVideoElement }> = [];
  streamSources: Array<{ node: FakeNode; stream: MediaStream }> = [];
  closed = false;

  createGain() {
    const gain = new FakeGain();
    this.gains.push(gain);
    return gain;
  }

  createMediaStreamDestination() {
    const destination = new FakeDestination();
    this.destinations.push(destination);
    return destination;
  }

  createMediaElementSource(mediaElement: HTMLVideoElement) {
    const node = Object.assign(new FakeNode(), { mediaElement });
    this.elementSources.push(node);
    return node;
  }

  createMediaStreamSource(stream: MediaStream) {
    const node = new FakeNode();
    this.streamSources.push({ node, stream });
    return node;
  }

  async close() {
    this.closed = true;
  }
}

function makeVideo() {
  return {
    muted: true,
    paused: true,
    play: vi.fn(async function (this: { paused: boolean }) {
      this.paused = false;
    })
  };
}

function setup() {
  const context = new FakeContext();
  const mixer = new SceneAudioMixer(context as unknown as AudioContext);
  return { context, mixer, destination: context.destinations[0] };
}

describe('media audio normalisation', () => {
  it('defaults missing volume to full scale and clamps numeric values', () => {
    expect(normaliseMediaVolume(undefined)).toBe(1);
    expect(normaliseMediaVolume(null)).toBe(1);
    expect(normaliseMediaVolume('')).toBe(1);
    expect(normaliseMediaVolume(Number.NaN)).toBe(1);
    expect(normaliseMediaVolume('not-a-number')).toBe(1);
    expect(normaliseMediaVolume(-0.5)).toBe(0);
    expect(normaliseMediaVolume(2)).toBe(1);
    expect(normaliseMediaVolume(0.35)).toBe(0.35);
    expect(normaliseMediaVolume('0.25')).toBe(0.25);
  });

  it('migrates old media elements with audio disabled and full volume', () => {
    const legacy = { ...createMediaElement({ id: 'legacy' }) } as Record<string, unknown>;
    delete legacy.audioEnabled;
    delete legacy.volume;
    const scene = normaliseScene({ name: 'Old scene', elements: [legacy] as never });
    const element = scene.elements[0];
    expect(element.type).toBe('media');
    if (element.type !== 'media') throw new Error('expected media element');
    expect(element.audioEnabled).toBe(false);
    expect(element.volume).toBe(1);
  });

  it('clamps stored volume while loading a scene', () => {
    const source = createMediaElement({ id: 'media', audioEnabled: true, volume: 4 });
    const scene = normaliseScene({ name: 'Loud', elements: [source] });
    const element = scene.elements[0];
    if (element.type !== 'media') throw new Error('expected media element');
    expect(element.audioEnabled).toBe(true);
    expect(element.volume).toBe(1);
  });
});

describe('SceneAudioMixer', () => {
  it('routes enabled media through its gain into the destination track', () => {
    const { context, mixer, destination } = setup();
    const video = makeVideo();
    mixer.syncMedia([
      { id: 'media', video: video as unknown as HTMLVideoElement, audioEnabled: true, volume: 0.4 }
    ]);

    expect(context.elementSources).toHaveLength(1);
    expect(context.gains).toHaveLength(1);
    expect(context.elementSources[0].connections).toContain(context.gains[0]);
    expect(context.gains[0].connections).toContain(destination);
    expect(context.gains[0].gain.value).toBeCloseTo(0.4);
    expect(video.muted).toBe(false);
    expect(video.play).toHaveBeenCalledTimes(1);
    expect(mixer.hasSources()).toBe(true);
    expect(mixer.track).toBe(destination.track);
  });

  it('updates volume and reuses the same media source node', () => {
    const { context, mixer } = setup();
    const video = makeVideo();
    const element = {
      id: 'media',
      video: video as unknown as HTMLVideoElement,
      audioEnabled: true,
      volume: 0.4
    };
    mixer.syncMedia([element]);
    mixer.syncMedia([{ ...element, volume: 0.8 }]);

    expect(context.elementSources).toHaveLength(1);
    expect(context.gains[0].gain.value).toBeCloseTo(0.8);
    expect(mixer.hasSources()).toBe(true);
  });

  it('mutes disabled media but keeps its route for later re-enabling', () => {
    const { context, mixer } = setup();
    const video = makeVideo();
    const element = {
      id: 'media',
      video: video as unknown as HTMLVideoElement,
      audioEnabled: true,
      volume: 0.6
    };
    mixer.syncMedia([element]);
    mixer.syncMedia([{ ...element, audioEnabled: false }]);

    expect(context.gains[0].gain.value).toBe(0);
    expect(video.muted).toBe(true);
    expect(mixer.hasSources()).toBe(false);

    video.paused = true;
    mixer.syncMedia([element]);
    expect(context.gains[0].gain.value).toBeCloseTo(0.6);
    expect(video.muted).toBe(false);
    expect(context.elementSources).toHaveLength(1);
    expect(mixer.hasSources()).toBe(true);
  });

  it('disconnects removed routes and replaces a route when its video changes', () => {
    const { context, mixer } = setup();
    const first = makeVideo();
    const second = makeVideo();
    mixer.syncMedia([
      { id: 'media', video: first as unknown as HTMLVideoElement, audioEnabled: true, volume: 1 }
    ]);
    mixer.syncMedia([
      { id: 'media', video: second as unknown as HTMLVideoElement, audioEnabled: true, volume: 0.5 }
    ]);

    expect(context.elementSources).toHaveLength(2);
    expect(context.elementSources[0].disconnected).toBe(true);
    expect(first.muted).toBe(true);
    expect(context.gains[0].gain.value).toBe(0);
    expect(second.muted).toBe(false);
    expect(context.gains[1].gain.value).toBeCloseTo(0.5);

    mixer.syncMedia([]);
    expect(context.elementSources[1].disconnected).toBe(true);
    expect(second.muted).toBe(true);
    expect(mixer.hasSources()).toBe(false);
  });

  it('mixes audio-input streams and removes them independently of media', () => {
    const { context, mixer } = setup();
    const video = makeVideo();
    const stream = { getAudioTracks: () => [] } as unknown as MediaStream;

    mixer.addInput('mic', stream);
    expect(context.streamSources).toHaveLength(1);
    expect(context.streamSources[0].stream).toBe(stream);
    expect(mixer.hasSources()).toBe(true);

    mixer.syncMedia([
      { id: 'media', video: video as unknown as HTMLVideoElement, audioEnabled: true, volume: 1 }
    ]);
    mixer.removeInput('mic');
    expect(context.streamSources[0].node.disconnected).toBe(true);
    expect(mixer.hasSources()).toBe(true);
  });

  it('disconnects every node and closes the context on dispose', () => {
    const { context, mixer } = setup();
    const video = makeVideo();
    const stream = {} as MediaStream;
    mixer.addInput('mic', stream);
    mixer.syncMedia([
      { id: 'media', video: video as unknown as HTMLVideoElement, audioEnabled: true, volume: 1 }
    ]);

    mixer.dispose();
    expect(context.streamSources[0].node.disconnected).toBe(true);
    expect(context.elementSources[0].disconnected).toBe(true);
    expect(mixer.hasSources()).toBe(false);
    expect(context.closed).toBe(true);
  });
});

describe('scene audio subscribers', () => {
  it('notifies encoders when the published track changes', () => {
    const track = {} as MediaStreamTrack;
    const listener = vi.fn();
    const unsubscribe = subscribeSceneAudio(listener);
    setSceneAudioTracks([]);
    setSceneAudioTracks([track]);
    setSceneAudioTracks([track]);
    setSceneAudioTracks([]);
    unsubscribe();
    setSceneAudioTracks([track]);

    expect(listener).toHaveBeenCalledTimes(2);
    expect(getSceneAudioTracks()).toEqual([track]);
    setSceneAudioTracks([]);
  });

  it('publishes the same scene mix to the broadcast audio meter', () => {
    const originalMediaStream = (globalThis as { MediaStream?: unknown }).MediaStream;
    class FakeMediaStream {
      private streamTracks: MediaStreamTrack[];
      constructor(streamTracks: MediaStreamTrack[] = []) {
        this.streamTracks = streamTracks;
      }
      getAudioTracks() {
        return this.streamTracks;
      }
      getTracks() {
        return this.streamTracks;
      }
    }
    (globalThis as { MediaStream?: unknown }).MediaStream = FakeMediaStream;
    const setSceneStream = vi.spyOn(audioMonitor, 'setSceneStream');
    try {
      const track = { kind: 'audio' } as MediaStreamTrack;
      setSceneAudioTracks([track]);
      expect(setSceneStream).toHaveBeenLastCalledWith(expect.any(FakeMediaStream));
      const meterStream = setSceneStream.mock.calls.at(-1)?.[0] as unknown as FakeMediaStream;
      expect(meterStream.getAudioTracks()).toEqual([track]);

      setSceneAudioTracks([]);
      expect(setSceneStream).toHaveBeenLastCalledWith(null);
    } finally {
      setSceneStream.mockRestore();
      if (originalMediaStream === undefined) {
        delete (globalThis as { MediaStream?: unknown }).MediaStream;
      } else {
        (globalThis as { MediaStream?: unknown }).MediaStream = originalMediaStream;
      }
      setSceneAudioTracks([]);
    }
  });

  it('honours the selected audio source: microphone wins, Programme uses scene audio', () => {
    const sceneStream = { getAudioTracks: () => [] } as unknown as MediaStream;
    expect(sceneAudioInputOptions(sceneStream, { source: 'mix', deviceId: 'mic-1' })).toEqual({
      source: 'mix',
      sceneStream,
      deviceId: 'mic-1'
    });
    expect(sceneAudioInputOptions(null, { source: 'mix', deviceId: 'mic-1' })).toEqual({
      source: 'mix',
      sceneStream: null,
      deviceId: 'mic-1'
    });
    expect(sceneAudioInputOptions(sceneStream, { source: 'device', deviceId: 'mic-1' })).toEqual({
      source: 'device',
      sceneStream: null,
      deviceId: 'mic-1'
    });
    expect(sceneAudioInputOptions(sceneStream, { source: 'program', deviceId: 'mic-1' })).toEqual({
      source: 'scene',
      sceneStream
    });
    expect(sceneAudioInputOptions(null, { source: 'device', deviceId: 'mic-1' })).toEqual({
      source: 'device',
      sceneStream: null,
      deviceId: 'mic-1'
    });
    expect(sceneAudioInputOptions(null, { source: 'silent', deviceId: '' })).toBeNull();
    expect(sceneAudioInputOptions(sceneStream, { source: 'silent', deviceId: '' })).toBeNull();
    expect(sceneAudioInputOptions(null, { source: 'program', deviceId: '' })).toBeNull();
  });
});
