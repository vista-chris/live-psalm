import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  acquireBrowserSource,
  collectBrowserUrls,
  getBrowserSourceCounts
} from '../src/scene/browserSources';
import { sceneLibrary } from '../src/scene/store';
import { createBrowserElement, createScene } from '../src/scene/types';

describe('persistent browser source pool', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    for (const scene of sceneLibrary.get().scenes) {
      if (scene.id.startsWith('browser-pool-test-')) sceneLibrary.deleteScene(scene.id);
    }
  });

  it('reuses one hidden webview while a scene references the URL, even after monitors release it', () => {
    const webviews: Array<{ remove: ReturnType<typeof vi.fn> }> = [];
    const documentStub = {
      body: { appendChild: vi.fn() },
      createElement(tag: string) {
        if (tag === 'canvas') {
          return {
            width: 300,
            height: 150,
            getContext: () => ({ drawImage: vi.fn() })
          };
        }
        if (tag === 'div') {
          return {
            isConnected: true,
            style: {},
            setAttribute: vi.fn(),
            appendChild: vi.fn()
          };
        }
        const webview = {
          src: '',
          style: {},
          setAttribute: vi.fn(),
          addEventListener: vi.fn(),
          removeEventListener: vi.fn(),
          remove: vi.fn()
        };
        webviews.push(webview);
        return webview;
      }
    };
    vi.stubGlobal('document', documentStub);
    vi.stubGlobal('window', {
      setTimeout: globalThis.setTimeout,
      clearTimeout: globalThis.clearTimeout
    });

    const url = 'https://example.com/overlay';
    const scene = createScene('Browser pool test', {
      id: `browser-pool-test-${Date.now()}`,
      elements: [createBrowserElement({ url })]
    });
    sceneLibrary.addScene(scene);

    const previewLease = acquireBrowserSource(url, 30);
    expect(getBrowserSourceCounts()).toEqual({ sources: 1, leases: 1 });
    previewLease.release();
    // The preview may stop showing the scene, but the library still references
    // the source: keep the page loaded just like OBS' default browser source.
    expect(getBrowserSourceCounts()).toEqual({ sources: 1, leases: 0 });

    const editorLease = acquireBrowserSource(url, 30);
    expect(webviews).toHaveLength(1);
    expect(getBrowserSourceCounts()).toEqual({ sources: 1, leases: 1 });
    editorLease.release();

    sceneLibrary.deleteScene(scene.id);
    expect(getBrowserSourceCounts()).toEqual({ sources: 0, leases: 0 });
    expect(webviews[0].remove).toHaveBeenCalledOnce();
  });

  it('collects unique browser source URLs from the saved scene library', () => {
    const first = createScene('One', {
      elements: [
        createBrowserElement({ url: 'https://example.com/a' }),
        createBrowserElement({ url: 'https://example.com/a' })
      ]
    });
    const second = createScene('Two', {
      elements: [createBrowserElement({ url: 'https://example.com/b' })]
    });
    expect([...collectBrowserUrls([first, second])].sort()).toEqual([
      'https://example.com/a',
      'https://example.com/b'
    ]);
  });

  it('reads the intrinsic source size from an MJPEG image used as a small decoder', async () => {
    const documentStub = {
      body: { appendChild: vi.fn() },
      createElement(tag: string) {
        if (tag === 'canvas') {
          return {
            width: 300,
            height: 150,
            getContext: () => ({ drawImage: vi.fn() })
          };
        }
        if (tag === 'img') {
          const img = {
            crossOrigin: '',
            decoding: '',
            style: {},
            width: 2,
            height: 2,
            naturalWidth: 1280,
            naturalHeight: 720,
            onload: null as (() => void) | null,
            onerror: null as (() => void) | null,
            remove: vi.fn(),
            _src: '',
            get src() {
              return this._src;
            },
            set src(value: string) {
              this._src = value;
              if (value) Promise.resolve().then(() => this.onload?.());
            }
          };
          return img;
        }
        return {
          isConnected: true,
          style: {},
          setAttribute: vi.fn(),
          appendChild: vi.fn()
        };
      }
    };
    vi.stubGlobal('document', documentStub);
    vi.stubGlobal('window', {
      setTimeout: globalThis.setTimeout,
      clearTimeout: globalThis.clearTimeout
    });

    const url = 'http://cam.local:8080/mjpegfeed';
    const scene = createScene('MJPEG pool test', {
      id: `browser-pool-test-mjpeg-${Date.now()}`,
      elements: [createBrowserElement({ url })]
    });
    sceneLibrary.addScene(scene);

    const lease = acquireBrowserSource(url, 30);
    await vi.waitFor(() => expect(lease.getFrame()).not.toBeNull());
    expect((lease.getFrame() as HTMLImageElement).naturalWidth).toBe(1280);
    expect((lease.getFrame() as HTMLImageElement).naturalHeight).toBe(720);
    // The decoder image itself stays at its tiny CSS size.
    expect(lease.getFrame()?.width).toBe(2);
    lease.release();
    sceneLibrary.deleteScene(scene.id);
  });

  it('keeps replacing the shared frame while a browser page is animating', async () => {
    vi.useFakeTimers();
    const listeners = new Map<string, () => void>();
    class FakeBitmap {
      width = 1280;
      height = 720;
      close = vi.fn();
    }
    let frameNumber = 0;
    const webview = {
      src: '',
      style: {},
      setAttribute: vi.fn(),
      addEventListener: vi.fn((event: string, listener: () => void) => listeners.set(event, listener)),
      removeEventListener: vi.fn(),
      remove: vi.fn(),
      invalidate: vi.fn(),
      capturePage: vi.fn(async () => ({
        toJPEG: () => new Uint8Array([++frameNumber, 2, 3])
      }))
    };
    const documentStub = {
      body: { appendChild: vi.fn() },
      createElement(tag: string) {
        if (tag === 'webview') return webview;
        return { isConnected: true, style: {}, setAttribute: vi.fn(), appendChild: vi.fn() };
      }
    };
    vi.stubGlobal('document', documentStub);
    vi.stubGlobal('window', {
      setTimeout: globalThis.setTimeout,
      clearTimeout: globalThis.clearTimeout,
      setInterval: globalThis.setInterval,
      clearInterval: globalThis.clearInterval
    });
    vi.stubGlobal('ImageBitmap', FakeBitmap);
    vi.stubGlobal(
      'createImageBitmap',
      vi.fn(async () => new FakeBitmap())
    );

    const url = 'https://example.com/animated';
    const scene = createScene('Animated browser test', {
      id: `browser-pool-test-animated-${Date.now()}`,
      elements: [createBrowserElement({ url })]
    });
    sceneLibrary.addScene(scene);

    const lease = acquireBrowserSource(url, 30);
    listeners.get('dom-ready')?.();
    await vi.advanceTimersByTimeAsync(1);
    const first = lease.getFrame();
    expect(first).not.toBeNull();
    const callsAfterFirst = webview.capturePage.mock.calls.length;

    await vi.advanceTimersByTimeAsync(75);
    expect(webview.capturePage.mock.calls.length).toBeGreaterThan(callsAfterFirst);
    expect(lease.getFrame()).not.toBe(first);
    expect(lease.getFrame()).not.toBeNull();

    lease.release();
    sceneLibrary.deleteScene(scene.id);
    vi.useRealTimers();
  });
});
