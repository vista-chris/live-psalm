import { describe, expect, it, vi } from 'vitest';
import {
  AudioInputGraph,
  MAX_AUDIO_DELAY_MS,
  clampAudioDelayMs,
  normalizeAudioInputOptions,
  retryDelayForAttempt
} from '../src/services/audioInputGraph';

/* ── Web Audio fakes ──────────────────────────────────────────────────────
 * Only the small surface AudioInputGraph touches is implemented.  The fakes
 * record connections so the tests can assert gain/delay wiring and that the
 * destination track survives a device replacement.
 */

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
    setTargetAtTime: (value: number) => {
      this.gain.value = value;
    }
  };
}

class FakeDelay extends FakeNode {
  delayTime = {
    value: 0,
    setTargetAtTime: (value: number) => {
      this.delayTime.value = value;
    }
  };
  constructor(readonly maxDelaySeconds: number) {
    super();
  }
}

function makeTrack() {
  const listeners = new Map<string, Set<() => void>>();
  return {
    kind: 'audio',
    readyState: 'live' as MediaStreamTrackState,
    stop: vi.fn(function (this: { readyState: MediaStreamTrackState }) {
      this.readyState = 'ended';
    }),
    addEventListener(type: string, callback: () => void) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type)?.add(callback);
    },
    removeEventListener(type: string, callback: () => void) {
      listeners.get(type)?.delete(callback);
    },
    emit(type: string) {
      listeners.get(type)?.forEach((callback) => callback());
    },
    end() {
      this.readyState = 'ended';
      this.emit('ended');
    }
  };
}

type FakeTrack = ReturnType<typeof makeTrack>;

function makeStream(track: FakeTrack) {
  return {
    getAudioTracks: () => [track as unknown as MediaStreamTrack],
    getTracks: () => [track as unknown as MediaStreamTrack]
  } as unknown as MediaStream;
}

class FakeDestination extends FakeNode {
  channelCount = 2;
  track = makeTrack();
  stream = { getAudioTracks: () => [this.track as unknown as MediaStreamTrack] };
}

class FakeContext {
  state = 'running';
  currentTime = 0;
  gains: FakeGain[] = [];
  delays: FakeDelay[] = [];
  destinations: FakeDestination[] = [];
  sourceStreams: MediaStream[] = [];
  constantSources: FakeNode[] = [];
  closed = false;
  createGain() {
    const gain = new FakeGain();
    this.gains.push(gain);
    return gain;
  }
  createConstantSource() {
    const node = Object.assign(new FakeNode(), {
      offset: { value: 0 },
      start: vi.fn(),
      stop: vi.fn()
    });
    this.constantSources.push(node);
    return node;
  }
  createDelay(maxDelaySeconds: number) {
    const delay = new FakeDelay(maxDelaySeconds);
    this.delays.push(delay);
    return delay;
  }
  createMediaStreamDestination() {
    const destination = new FakeDestination();
    this.destinations.push(destination);
    return destination;
  }
  createMediaStreamSource(stream: MediaStream) {
    this.sourceStreams.push(stream);
    return new FakeNode();
  }
  async resume() {}
  async close() {
    this.closed = true;
    this.state = 'closed';
  }
}

function setupGraph(
  options: ConstructorParameters<typeof AudioInputGraph>[0],
  overrides: Partial<{
    streams: Array<MediaStream | Error>;
    retryDelaysMs: number[];
  }> = {}
) {
  const context = new FakeContext();
  const streams = overrides.streams ? [...overrides.streams] : [];
  const getUserMedia = vi.fn(async () => {
    const next = streams.length > 0 ? streams.shift()! : makeStream(makeTrack());
    if (next instanceof Error) throw next;
    return next;
  });
  let deviceChangeListener: (() => void) | null = null;
  const unsubscribe = vi.fn();
  const graph = new AudioInputGraph(options, {
    createContext: () => context as unknown as AudioContext,
    getUserMedia: getUserMedia as unknown as (
      constraints: MediaStreamConstraints
    ) => Promise<MediaStream>,
    subscribeDeviceChange: (listener) => {
      deviceChangeListener = listener;
      return unsubscribe;
    },
    retryDelaysMs: overrides.retryDelaysMs || [0]
  });
  return {
    graph,
    context,
    getUserMedia,
    unsubscribe,
    triggerDeviceChange: () => deviceChangeListener?.(),
    statuses: [] as string[]
  };
}

describe('audio delay helpers', () => {
  it('clamps the delay to the engine limit', () => {
    expect(clampAudioDelayMs(undefined)).toBe(0);
    expect(clampAudioDelayMs(Number.NaN)).toBe(0);
    expect(clampAudioDelayMs(-50)).toBe(0);
    expect(clampAudioDelayMs(1234)).toBe(1234);
    expect(clampAudioDelayMs(99_999)).toBe(MAX_AUDIO_DELAY_MS);
  });

  it('repeats the last retry delay and never returns a negative value', () => {
    const delays = [250, 500, 1000];
    expect(retryDelayForAttempt(0, delays)).toBe(250);
    expect(retryDelayForAttempt(1, delays)).toBe(500);
    expect(retryDelayForAttempt(2, delays)).toBe(1000);
    expect(retryDelayForAttempt(9, delays)).toBe(1000);
    expect(retryDelayForAttempt(0, [-5])).toBe(0);
    expect(retryDelayForAttempt(0, [])).toBe(1000);
  });

  it('normalizes gain and mute without accepting NaN', () => {
    expect(normalizeAudioInputOptions({ source: 'device', gain: Number.NaN }).gain).toBe(1);
    expect(normalizeAudioInputOptions({ source: 'device', gain: -3 }).gain).toBe(0);
    expect(normalizeAudioInputOptions({ source: 'device', gain: 9 }).gain).toBe(2);
    expect(normalizeAudioInputOptions({ source: 'device', muted: true }).muted).toBe(true);
  });
});

describe('AudioInputGraph', () => {
  it('mix source sums microphone and scene channels into one destination track', async () => {
    const deviceTrack = makeTrack();
    const deviceStream = makeStream(deviceTrack);
    const sceneTrack = makeTrack();
    const sceneStream = makeStream(sceneTrack);
    const { graph, context, getUserMedia } = setupGraph(
      {
        source: 'mix',
        deviceId: 'usb-mic',
        gain: 0.8,
        muted: false,
        sceneGain: 0.4,
        sceneMuted: false,
        sceneStream,
        delayMs: 0
      },
      { streams: [deviceStream] }
    );

    await graph.start();

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(context.sourceStreams).toContain(deviceStream);
    expect(context.sourceStreams).toContain(sceneStream);
    expect(context.gains[0].gain.value).toBe(0.8);
    expect(context.gains[1].gain.value).toBe(0.4);
    expect(context.gains[0].connections).toContain(context.delays[0]);
    expect(context.gains[1].connections).toContain(context.delays[0]);
    expect(graph.status.active).toBe(true);
    expect(graph.status.source).toBe('mix');

    graph.setOptions({ sceneMuted: true });
    expect(context.gains[1].gain.value).toBe(0);
    graph.setOptions({ muted: true });
    expect(context.gains[0].gain.value).toBe(0);

    await graph.dispose();
    expect(deviceTrack.readyState).toBe('ended');
    expect(sceneTrack.readyState).toBe('live');
  });

  it('builds device → gain → delay → destination and returns the destination track', async () => {
    const stream = makeStream(makeTrack());
    const { graph, context, getUserMedia } = setupGraph(
      { source: 'device', deviceId: 'usb-mic', gain: 0.5, muted: false, delayMs: 250 },
      { streams: [stream] }
    );

    await graph.start();

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    const constraints = getUserMedia.mock.calls[0][0] as MediaStreamConstraints;
    expect((constraints.audio as MediaTrackConstraints).deviceId).toEqual({ exact: 'usb-mic' });
    expect(context.sourceStreams).toHaveLength(1);
    expect(context.gains[0].connections).toContain(context.delays[0]);
    // The silent source keeps the destination producing frames before a mic exists.
    expect(context.constantSources).toHaveLength(1);
    expect(context.constantSources[0].connections).toContain(context.gains[0]);
    expect(context.delays[0].connections).toContain(context.destinations[0]);
    expect(context.delays[0].delayTime.value).toBe(0.25);
    expect(context.gains[0].gain.value).toBe(0.5);
    expect(graph.track).toBe(context.destinations[0].track);
    expect(graph.status.active).toBe(true);
    await graph.dispose();
  });

  it('applies mute and delay changes live without reacquiring the device', async () => {
    const { graph, context, getUserMedia } = setupGraph(
      { source: 'device', gain: 1, muted: false, delayMs: 0 },
      { streams: [makeStream(makeTrack())] }
    );
    await graph.start();
    const callsAfterStart = getUserMedia.mock.calls.length;

    graph.setOptions({ muted: true, delayMs: 1500 });
    expect(context.gains[0].gain.value).toBe(0);
    expect(context.delays[0].delayTime.value).toBe(1.5);
    expect(getUserMedia.mock.calls.length).toBe(callsAfterStart);
    await graph.dispose();
  });

  it('keeps the destination track and recovers when the device disappears', async () => {
    const firstTrack = makeTrack();
    const replacementTrack = makeTrack();
    const { graph, context, getUserMedia } = setupGraph(
      { source: 'device' },
      { streams: [makeStream(firstTrack), makeStream(replacementTrack)] }
    );
    await graph.start();
    const destinationTrack = graph.track;
    expect(destinationTrack).toBe(context.destinations[0].track);

    firstTrack.end();
    await vi.waitFor(() => {
      expect(getUserMedia).toHaveBeenCalledTimes(2);
      expect(graph.status.active).toBe(true);
    });

    expect(graph.status.restarts).toBe(1);
    expect(graph.track).toBe(destinationTrack);
    expect(context.sourceStreams).toHaveLength(2);
    await graph.dispose();
  });

  it('falls back to the default device when the saved device is gone', async () => {
    const getUserMedia = vi.fn(async (constraints: MediaStreamConstraints) => {
      if ((constraints.audio as MediaTrackConstraints).deviceId) {
        throw new Error('Requested device not found');
      }
      return makeStream(makeTrack());
    });
    const context = new FakeContext();
    const graph = new AudioInputGraph(
      { source: 'device', deviceId: 'missing' },
      {
        createContext: () => context as unknown as AudioContext,
        getUserMedia: getUserMedia as unknown as (
          constraints: MediaStreamConstraints
        ) => Promise<MediaStream>,
        subscribeDeviceChange: () => () => {},
        retryDelaysMs: [0]
      }
    );

    await graph.start();

    expect(getUserMedia).toHaveBeenCalledTimes(2);
    expect((getUserMedia.mock.calls[1][0].audio as MediaTrackConstraints).deviceId).toBeUndefined();
    expect(graph.status.active).toBe(true);
    await graph.dispose();
  });

  it('retries after a failed initial capture and stays usable', async () => {
    const { graph, getUserMedia } = setupGraph(
      { source: 'device' },
      { streams: [new Error('NotReadableError'), makeStream(makeTrack())], retryDelaysMs: [10] }
    );

    await graph.start();
    expect(graph.status.active).toBe(false);
    expect(graph.status.error).toMatch(/NotReadableError/);

    await vi.waitFor(() => {
      expect(graph.status.active).toBe(true);
      expect(graph.status.restarts).toBe(1);
    });
    expect(getUserMedia).toHaveBeenCalledTimes(2);
    await graph.dispose();
  });

  it('uses scene audio without opening a microphone', async () => {
    const sceneTrack = makeTrack();
    const { graph, getUserMedia } = setupGraph(
      { source: 'scene', sceneStream: makeStream(sceneTrack) },
      { streams: [] }
    );

    await graph.start();

    expect(getUserMedia).not.toHaveBeenCalled();
    expect(graph.status.active).toBe(true);
    expect(graph.status.source).toBe('scene');
    await graph.dispose();
  });

  it('does not stop scene tracks it does not own', async () => {
    const sceneTrack = makeTrack();
    const sceneStream = makeStream(sceneTrack);
    const { graph } = setupGraph({ source: 'scene', sceneStream: sceneStream });

    await graph.start();
    await graph.dispose();

    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(sceneTrack.readyState).toBe('live');
  });

  it('keeps a shared scene track alive when a new stream wrapper is applied', async () => {
    const sceneTrack = makeTrack();
    const { graph, context } = setupGraph({
      source: 'scene',
      sceneStream: makeStream(sceneTrack)
    });
    await graph.start();

    // Calling setOptions with another MediaStream around the same destination
    // track is what the live volume/edit path does. It must reconnect without
    // stopping the track owned by the scene mixer.
    graph.setOptions({ sceneStream: makeStream(sceneTrack) });
    await vi.waitFor(() => {
      expect(context.sourceStreams).toHaveLength(2);
      expect(graph.status.active).toBe(true);
    });

    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(sceneTrack.readyState).toBe('live');
    expect(graph.status.error).toBeUndefined();
    await graph.dispose();
    expect(sceneTrack.stop).not.toHaveBeenCalled();
  });

  it('falls back to the microphone and returns to scene audio without stopping the scene track', async () => {
    const sceneTrack = makeTrack();
    const microphone = makeTrack();
    const { graph, getUserMedia, context } = setupGraph(
      { source: 'scene', sceneStream: makeStream(sceneTrack) },
      { streams: [makeStream(microphone)] }
    );
    await graph.start();
    expect(getUserMedia).not.toHaveBeenCalled();

    graph.setOptions({ source: 'device', sceneStream: null, deviceId: 'default' });
    await vi.waitFor(() => {
      expect(getUserMedia).toHaveBeenCalledTimes(1);
      expect(graph.status.source).toBe('device');
      expect(graph.status.active).toBe(true);
    });
    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(sceneTrack.readyState).toBe('live');

    graph.setOptions({ source: 'scene', sceneStream: makeStream(sceneTrack) });
    await vi.waitFor(() => {
      expect(graph.status.source).toBe('scene');
      expect(graph.status.active).toBe(true);
    });

    expect(microphone.stop).toHaveBeenCalled();
    expect(sceneTrack.stop).not.toHaveBeenCalled();
    expect(context.sourceStreams).toHaveLength(3);
    await graph.dispose();
  });

  it('stops the microphone and closes the context on dispose', async () => {
    const track = makeTrack();
    const { graph, context, unsubscribe } = setupGraph(
      { source: 'device' },
      { streams: [makeStream(track)] }
    );
    await graph.start();
    const destinationTrack = graph.track;

    await graph.dispose();

    expect(track.stop).toHaveBeenCalled();
    expect(context.closed).toBe(true);
    expect(unsubscribe).toHaveBeenCalled();
    expect(destinationTrack).toBeTruthy();
  });

  it('does not reacquire or retry after dispose', async () => {
    const track = makeTrack();
    const { graph, getUserMedia } = setupGraph(
      { source: 'device' },
      { streams: [makeStream(track), makeStream(makeTrack())], retryDelaysMs: [5] }
    );
    await graph.start();
    await graph.dispose();
    track.end();
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(getUserMedia).toHaveBeenCalledTimes(1);
  });

  it('reacquires from a device-change event only when the input is gone', async () => {
    const track = makeTrack();
    const { graph, getUserMedia, triggerDeviceChange } = setupGraph(
      { source: 'device' },
      { streams: [makeStream(track), makeStream(makeTrack())] }
    );
    await graph.start();

    triggerDeviceChange();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(getUserMedia).toHaveBeenCalledTimes(1);

    track.end();
    await vi.waitFor(() => {
      expect(graph.status.active).toBe(true);
      expect(getUserMedia).toHaveBeenCalledTimes(2);
    });
    await graph.dispose();
  });
});
