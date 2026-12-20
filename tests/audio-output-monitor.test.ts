import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { audioOutputMonitor, DEFAULT_MONITOR } from '../src/services/audioMonitorOut';

class FakeTrack {
  readyState: MediaStreamTrackState = 'live';
  stop = vi.fn(() => {
    this.readyState = 'ended';
  });
}

function fakeStream(track: FakeTrack) {
  return {
    getAudioTracks: () => [track as unknown as MediaStreamTrack],
    getTracks: () => [track as unknown as MediaStreamTrack]
  } as unknown as MediaStream;
}

class FakeNode {
  connections: unknown[] = [];
  connect(target: unknown) {
    this.connections.push(target);
    return target;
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

class FakeContext {
  static instances: FakeContext[] = [];
  state = 'running';
  currentTime = 0;
  destination = new FakeNode();
  sources: MediaStream[] = [];
  gains: FakeGain[] = [];
  sinkIds: string[] = [];

  constructor() {
    FakeContext.instances.push(this);
  }

  async setSinkId(id: string) {
    this.sinkIds.push(id);
  }

  createMediaStreamSource(stream: MediaStream) {
    this.sources.push(stream);
    return new FakeNode();
  }

  createGain() {
    const gain = new FakeGain();
    this.gains.push(gain);
    return gain;
  }

  async resume() {}

  async close() {}
}

const settings = (patch: Partial<typeof DEFAULT_MONITOR> = {}) => ({
  enabled: true,
  outputDeviceId: 'speakers',
  volume: 0.5,
  ...patch
});

describe('audio confidence monitor', () => {
  let getUserMedia: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    FakeContext.instances = [];
    getUserMedia = vi.fn(async () => fakeStream(new FakeTrack()));
    vi.stubGlobal('AudioContext', FakeContext);
    vi.stubGlobal('navigator', { mediaDevices: { getUserMedia } });
    audioOutputMonitor.stop();
    audioOutputMonitor.setSceneStream(null);
  });

  afterEach(() => {
    audioOutputMonitor.stop();
    audioOutputMonitor.setSceneStream(null);
    vi.unstubAllGlobals();
  });

  it('monitors the selected microphone when no scene audio is active', async () => {
    await audioOutputMonitor.apply(settings(), 'mic-1', 1, false, 'device');

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    const context = FakeContext.instances[0];
    expect(context.sinkIds).toEqual(['speakers']);
    expect(context.sources).toHaveLength(1);
    expect(context.gains[0].gain.value).toBe(0.5);
    expect(context.gains[0].connections).toContain(context.destination);
  });

  it('switches the monitor to scene audio without opening another microphone', async () => {
    await audioOutputMonitor.apply(settings(), 'mic-1', 1, false, 'program');
    expect(getUserMedia).toHaveBeenCalledTimes(1);
    const micTrack = (FakeContext.instances[0].sources[0] as unknown as { getAudioTracks: () => FakeTrack[] })
      .getAudioTracks()[0];

    const sceneTrack = new FakeTrack();
    audioOutputMonitor.setSceneStream(fakeStream(sceneTrack));
    await vi.waitFor(() => {
      expect(FakeContext.instances).toHaveLength(2);
      expect(FakeContext.instances[1].sources[0]).toBeDefined();
    });

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(micTrack.stop).toHaveBeenCalled();
    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(FakeContext.instances[1].gains[0].gain.value).toBe(0.5);

    await audioOutputMonitor.apply(settings({ volume: 0.9 }), 'mic-1', 1, false, 'program');
    expect(FakeContext.instances).toHaveLength(2);
    expect(FakeContext.instances[1].gains[0].gain.value).toBe(0.9);

    audioOutputMonitor.stop();
    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(sceneTrack.readyState).toBe('live');
  });

  it('falls back to the microphone when scene audio disappears', async () => {
    const sceneTrack = new FakeTrack();
    await audioOutputMonitor.apply(settings(), 'mic-1', 1, false, 'program');
    audioOutputMonitor.setSceneStream(fakeStream(sceneTrack));
    await vi.waitFor(() => expect(FakeContext.instances).toHaveLength(2));

    audioOutputMonitor.setSceneStream(null);
    await vi.waitFor(() => {
      expect(getUserMedia).toHaveBeenCalledTimes(2);
      expect(FakeContext.instances).toHaveLength(3);
    });

    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(sceneTrack.readyState).toBe('live');
  });

  it('keeps monitoring the selected microphone when a scene audio stream exists', async () => {
    const sceneTrack = new FakeTrack();
    await audioOutputMonitor.apply(settings(), 'mic-1', 1, false, 'device');
    audioOutputMonitor.setSceneStream(fakeStream(sceneTrack));

    await vi.waitFor(() => expect(FakeContext.instances).toHaveLength(1));
    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(getUserMedia.mock.calls[0][0].audio.deviceId).toEqual({ exact: 'mic-1' });
    expect(FakeContext.instances[0].sources).toHaveLength(1);
    expect(sceneTrack.stop).not.toHaveBeenCalled();
  });

  it('monitors microphone and programme audio together in combined mode', async () => {
    const sceneTrack = new FakeTrack();
    audioOutputMonitor.setSceneStream(fakeStream(sceneTrack));
    await audioOutputMonitor.apply(settings(), 'mic-1', 0.8, false, 'mix', 0.4, false);

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    const context = FakeContext.instances[0];
    expect(context.sources).toHaveLength(2);
    expect(context.gains[0].gain.value).toBe(0.5);
    expect(context.gains[1].gain.value).toBe(0.8);
    expect(context.gains[2].gain.value).toBe(0.4);
    expect(context.gains[1].connections).toContain(context.gains[0]);
    expect(context.gains[2].connections).toContain(context.gains[0]);

    await audioOutputMonitor.apply(settings(), 'mic-1', 0.8, false, 'mix', 0.4, true);
    expect(FakeContext.instances).toHaveLength(1);
    expect(context.gains[2].gain.value).toBe(0);
    expect(context.gains[1].gain.value).toBe(0.8);
  });

  it('does not start or touch the microphone while the monitor is disabled', async () => {
    const sceneTrack = new FakeTrack();
    await audioOutputMonitor.apply(settings({ enabled: false }), 'mic-1', 1, false);
    audioOutputMonitor.setSceneStream(fakeStream(sceneTrack));

    expect(getUserMedia).not.toHaveBeenCalled();
    expect(FakeContext.instances).toHaveLength(0);
    expect(sceneTrack.stop).not.toHaveBeenCalled();
  });
});
