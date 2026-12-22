import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AudioMonitor } from '../src/services/audioMonitor';

class FakeNode {
  connections: FakeNode[] = [];
  connect(target: FakeNode) {
    this.connections.push(target);
    return target;
  }
  disconnect() {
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

class FakeAnalyser extends FakeNode {
  fftSize = 2048;
  smoothingTimeConstant = 0.5;
  getFloatTimeDomainData() {}
  getByteTimeDomainData() {}
}

class FakeContext {
  static instances: FakeContext[] = [];
  state = 'running';
  currentTime = 0;
  destination = new FakeNode();
  nodes: FakeNode[] = [];
  sources: MediaStream[] = [];

  constructor() {
    FakeContext.instances.push(this);
  }

  createChannelSplitter() {
    const node = new FakeNode();
    this.nodes.push(node);
    return node;
  }
  createAnalyser() {
    const node = new FakeAnalyser();
    this.nodes.push(node);
    return node;
  }
  createGain() {
    const node = new FakeGain();
    this.nodes.push(node);
    return node;
  }
  createMediaStreamSource(stream: MediaStream) {
    this.sources.push(stream);
    const node = new FakeNode();
    this.nodes.push(node);
    return node;
  }
  resume = vi.fn(async () => {});
  close = vi.fn(async () => {});
}

describe('AudioMonitor meter isolation', () => {
  beforeEach(() => {
    FakeContext.instances = [];
    vi.stubGlobal('window', { AudioContext: FakeContext });
    vi.stubGlobal('requestAnimationFrame', () => 1);
    vi.stubGlobal('cancelAnimationFrame', () => {});
    vi.stubGlobal('navigator', {
      mediaDevices: {
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        getUserMedia: vi.fn()
      }
    });
    vi.stubGlobal('localStorage', {
      getItem: () => null,
      setItem: () => {},
      removeItem: () => {}
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('meters programme audio without connecting the graph to the speakers', async () => {
    const monitor = new AudioMonitor();
    const track = { readyState: 'live' };
    const sceneStream = {
      getAudioTracks: () => [track]
    } as unknown as MediaStream;
    monitor.setSceneStream(sceneStream);
    monitor.updateSettings({
      source: 'program',
      programmeGain: 1,
      programmeMuted: false
    });
    monitor.retain();

    await vi.waitFor(() => expect(FakeContext.instances).toHaveLength(1));
    const context = FakeContext.instances[0];
    expect(context.sources).toContain(sceneStream);
    // Measuring is allowed; audible playback is exclusively the confidence
    // monitor's job when its separate enable switch is on.
    expect(context.nodes.some(node => node.connections.includes(context.destination))).toBe(false);
    expect(context.destination.connections).toHaveLength(0);
    expect(context.nodes.some(node => node.connections.length > 0)).toBe(true);

    monitor.release();
    monitor.setSceneStream(null);
    monitor.updateSettings({ source: 'silent' });
  });
});
