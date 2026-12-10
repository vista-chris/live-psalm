import { EventEmitter } from 'node:events';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { ObsService } from '../electron/obs-service.cjs';

/**
 * A stand-in for electron/obs-bridge.cjs that keeps an OBS-like input list.
 * It lets us test the service's provisioning policy (create once, never
 * duplicate, push only to existing sources) without a network or an OBS
 * installation. The protocol client itself is covered by
 * tests/obs-bridge.test.cjs.
 */
class FakeBridge extends EventEmitter {
  constructor(options = {}) {
    super();
    this.options = options;
    this.state = 'disconnected';
    this.inputs = [];
    this.requests = [];
    this.connectResult = { ok: true };
    this.failRequests = new Set();
    this.sceneName = 'Program';
  }

  async connect() {
    if (!this.connectResult.ok) {
      this.state = 'error';
      this.emit('state', 'error');
      return this.connectResult;
    }
    this.state = 'connected';
    this.emit('state', 'connected');
    return { ok: true };
  }

  async disconnect() {
    this.state = 'disconnected';
    this.emit('state', 'disconnected');
  }

  async request(type, data = {}) {
    this.requests.push({ type, data });
    if (this.failRequests.has(type)) {
      const error = new Error('OBS request failed (600): no such input');
      throw error;
    }
    switch (type) {
      case 'GetCurrentProgramScene':
        return { currentProgramSceneName: this.sceneName };
      case 'GetInputList':
        return { inputs: this.inputs.map((input) => ({ ...input })) };
      case 'CreateInput': {
        if (this.inputs.some((input) => input.inputName === data.inputName)) {
          throw new Error('OBS request failed (601): input already exists');
        }
        this.inputs.push({ inputName: data.inputName, inputKind: data.inputKind });
        return {};
      }
      case 'SetInputSettings':
        return {};
      default:
        return {};
    }
  }

  count(type) {
    return this.requests.filter((request) => request.type === type).length;
  }
}

function makeService(bridge, overlayUrl = '') {
  return new ObsService({
    bridgeFactory: () => bridge,
    overlayUrl: () => overlayUrl
  });
}

describe('ObsService provisioning', () => {
  it('creates the three text sources exactly once', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);

    const result = await service.connect({ url: 'ws://127.0.0.1:4455', persist: false });
    expect(result.connected).toBe(true);
    expect(bridge.count('GetInputList')).toBe(1);
    expect(bridge.count('CreateInput')).toBe(3);
    expect(bridge.inputs.map((input) => input.inputName).sort()).toEqual([
      'LivePsalms_Slide',
      'LivePsalms_Ticker',
      'LivePsalms_Title'
    ]);
    // Sources are added hidden; the operator enables them in OBS.
    const creates = bridge.requests.filter((request) => request.type === 'CreateInput');
    for (const create of creates) {
      expect(create.data.sceneItemEnabled).toBe(false);
      expect(create.data.sceneName).toBe('Program');
    }
  });

  it('does not duplicate sources after a reconnect', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);

    await service.connect({ persist: false });
    expect(bridge.count('CreateInput')).toBe(3);

    await service.disconnect();
    await service.connect({ persist: false });

    // The second connection sees the existing inputs and creates nothing.
    expect(bridge.count('CreateInput')).toBe(3);
    expect(bridge.count('GetInputList')).toBe(2);
  });

  it('reuses an existing browser source instead of creating one', async () => {
    const bridge = new FakeBridge();
    bridge.inputs.push({ inputName: 'My Browser', inputKind: 'browser_source' });
    const service = makeService(bridge, 'http://192.168.1.5:8080/?output=obs&token=abc');

    await service.connect({ persist: false });

    expect(bridge.inputs.filter((input) => input.inputKind === 'browser_source')).toHaveLength(1);
    const browserUpdate = bridge.requests.find(
      (request) =>
        request.type === 'SetInputSettings' && request.data.inputName === 'My Browser'
    );
    expect(browserUpdate).toBeTruthy();
    expect(browserUpdate.data.inputSettings.url).toBe(
      'http://192.168.1.5:8080/?output=obs&token=abc'
    );
  });

  it('explains a missing program scene', async () => {
    const bridge = new FakeBridge();
    bridge.failRequests.add('GetCurrentProgramScene');
    const service = makeService(bridge);

    const result = await service.connect({ persist: false });
    // The connection itself succeeds; provisioning reports the actionable reason.
    expect(result.connected).toBe(true);
    await expect(service.provision()).rejects.toThrow(/no program scene/i);
  });

  it('reports an authentication failure without pretending to be connected', async () => {
    const bridge = new FakeBridge();
    bridge.connectResult = { ok: false, error: 'OBS requires a WebSocket password.' };
    const service = makeService(bridge);

    const result = await service.connect({ persist: false });
    expect(result.connected).toBe(false);
    expect(result.error).toContain('password');
    expect(service.status().state).toBe('error');
  });
});

describe('ObsService push', () => {
  it('updates the three text sources with the current slide', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);
    await service.connect({ persist: false });
    bridge.requests.length = 0;

    const result = await service.push({
      title: 'Grace',
      content: 'Amazing grace',
      subtitle: 'Verse 1',
      ticker: 'Welcome'
    });

    expect(result.connected).toBe(true);
    const updates = bridge.requests.filter((request) => request.type === 'SetInputSettings');
    expect(updates).toHaveLength(3);
    const byName = Object.fromEntries(
      updates.map((request) => [request.data.inputName, request.data.inputSettings.text])
    );
    expect(byName.LivePsalms_Title).toBe('Grace');
    expect(byName.LivePsalms_Slide).toBe('Amazing grace\nVerse 1');
    expect(byName.LivePsalms_Ticker).toBe('Welcome');
  });

  it('clears the text for a blackout', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);
    await service.connect({ persist: false });
    bridge.requests.length = 0;

    await service.push({ isBlack: true, title: 'hidden', content: 'hidden' });

    const updates = bridge.requests.filter((request) => request.type === 'SetInputSettings');
    for (const update of updates) {
      expect(update.data.inputSettings.text).toBe('');
    }
  });

  it('does not throw when a source was removed in OBS', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);
    await service.connect({ persist: false });
    bridge.failRequests.add('SetInputSettings');

    await expect(service.push({ title: 't', content: 'c' })).resolves.toEqual({ connected: true });
  });

  it('does nothing while disconnected', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);
    const result = await service.push({ title: 't' });
    expect(result).toEqual({ connected: false });
    expect(bridge.requests).toHaveLength(0);
  });
});

describe('ObsService master switch', () => {
  it('is enabled by default and exposes the switch in status', () => {
    const service = makeService(new FakeBridge());
    expect(service.status().enabled).toBe(true);
  });

  it('refuses to connect while disabled', async () => {
    const bridge = new FakeBridge();
    let factories = 0;
    const service = new ObsService({
      bridgeFactory: () => {
        factories += 1;
        return bridge;
      }
    });
    await service.setEnabled(false);

    const result = await service.connect({ persist: false });
    expect(result.connected).toBe(false);
    expect(result.error).toMatch(/disabled/i);
    expect(factories).toBe(0);
  });

  it('drops a live connection when disabled and reconnects when enabled', async () => {
    const bridge = new FakeBridge();
    const service = makeService(bridge);
    expect((await service.connect({ persist: false })).connected).toBe(true);

    await service.setEnabled(false);
    expect(service.status().connected).toBe(false);
    expect(bridge.state).toBe('disconnected');

    await service.setEnabled(true);
    expect((await service.connect({ persist: false })).connected).toBe(true);
  });

  it('does not auto-connect while disabled', async () => {
    const bridge = new FakeBridge();
    let factories = 0;
    const service = new ObsService({
      configPath: join(tmpdir(), `lp-obs-${Date.now()}.json`),
      bridgeFactory: () => {
        factories += 1;
        return bridge;
      }
    });
    await service.setEnabled(false);
    service.autoConnect();
    await new Promise(resolve => setTimeout(resolve, 10));
    expect(factories).toBe(0);
  });

  it('ignores a connection that completes after being disabled', async () => {
    let release: (() => void) | null = null;
    class SlowBridge extends FakeBridge {
      async connect() {
        await new Promise<void>(resolve => {
          release = resolve;
        });
        return super.connect();
      }
    }
    const bridge = new SlowBridge();
    const service = makeService(bridge);
    const pending = service.connect({ persist: false });
    while (!release) await new Promise(resolve => setTimeout(resolve, 0));
    await service.setEnabled(false);
    (release as () => void)();

    const result = await pending;
    expect(result.connected).toBe(false);
    expect(service.status().connected).toBe(false);
    expect(service.status().enabled).toBe(false);
  });

  it('persists the switch next to the connection settings', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'lp-obs-config-'));
    const configPath = join(dir, 'obs-connection.json');
    try {
      const first = new ObsService({ configPath, bridgeFactory: () => new FakeBridge() });
      await first.setEnabled(false);
      expect(JSON.parse(readFileSync(configPath, 'utf8')).enabled).toBe(false);

      const reloaded = new ObsService({ configPath, bridgeFactory: () => new FakeBridge() });
      expect(reloaded.status().enabled).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
