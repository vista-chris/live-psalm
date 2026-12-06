import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/**
 * Regression: the preload bridge forwards payload arguments only (it strips
 * Electron's event). BroadcastService used to read its payload from the second
 * argument, so every IPC broadcast command was silently dropped.
 */
const hoisted = vi.hoisted(() => {
  const listeners = new Map<string, Set<(...args: unknown[]) => void>>();
  const ipc = {
    send: vi.fn(),
    invoke: vi.fn(),
    on: (channel: string, listener: (...args: unknown[]) => void) => {
      if (!listeners.has(channel)) listeners.set(channel, new Set());
      listeners.get(channel)!.add(listener);
    },
    removeListener: (channel: string, listener: (...args: unknown[]) => void) => {
      listeners.get(channel)?.delete(listener);
    }
  };
  return { listeners, ipc };
});

vi.mock('../src/services/electronBridge', () => ({
  getElectronIpc: () => hoisted.ipc,
  isElectron: () => true
}));

class FakeBroadcastChannel {
  addEventListener() {}
  removeEventListener() {}
  postMessage() {}
  close() {}
}

describe('BroadcastService IPC delivery', () => {
  let BroadcastService: typeof import('../src/services/broadcast').BroadcastService;

  beforeEach(async () => {
    (globalThis as unknown as { BroadcastChannel: typeof FakeBroadcastChannel }).BroadcastChannel = FakeBroadcastChannel;
    (globalThis as unknown as { localStorage: Storage }).localStorage = {
      getItem: () => null,
      setItem: () => {},
      removeItem: () => {}
    } as unknown as Storage;
    (globalThis as unknown as { window: any }).window = {
      addEventListener: () => {},
      removeEventListener: () => {},
      location: { search: '' }
    };
    ({ BroadcastService } = await import('../src/services/broadcast'));
    hoisted.listeners.clear();
  });

  afterEach(() => {
    hoisted.listeners.clear();
  });

  it('invokes the subscriber for a payload-only IPC message', () => {
    const received: unknown[] = [];
    BroadcastService.subscribe((payload) => received.push(payload));
    const handlers = [...(hoisted.listeners.get('broadcast-payload') || [])];
    expect(handlers).toHaveLength(1);

    // The preload passes the payload as the first argument (no IpcRendererEvent).
    handlers[0]({ type: 'LOWER_THIRD_TRIGGER', lowerThirdText: { content: 'hello' } });
    expect(received).toEqual([{ type: 'LOWER_THIRD_TRIGGER', lowerThirdText: { content: 'hello' } }]);
  });

  it('removes its IPC listener when unsubscribed', () => {
    const unsubscribe = BroadcastService.subscribe(() => {});
    expect(hoisted.listeners.get('broadcast-payload')?.size).toBe(1);
    unsubscribe();
    expect(hoisted.listeners.get('broadcast-payload')?.size).toBe(0);
  });
});
