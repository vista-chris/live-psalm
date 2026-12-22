/**
 * Persistent browser-source frames.
 *
 * OBS keeps one browser/CEF source per logical source, sends it visibility
 * changes, and does not recreate it when a scene is merely selected or shown
 * in another monitor.  We do the same here: one hidden webview (or native
 * MJPEG/NDI consumer) per URL, one capture loop, and one shared frame canvas
 * that every SceneCanvas reads.  Selecting a scene, opening the editor or
 * changing multiview layout therefore never reloads the underlying page.
 *
 * An entry stays alive while any scene in the library still references it;
 * deleting/changing the source in the library releases the webview.  This is
 * the default OBS "shutdown source when not visible" = off behaviour.
 */

import { getElectronIpc } from '../services/electronBridge';
import { isNativeProjectorOpen } from '../services/nativeProjectorClient';
import { acquireMjpegStream, resolveDirectMjpegUrls } from './mjpegStreams';
import { getActiveScene, sceneLibrary } from './store';

interface WebviewImage {
  toDataURL: () => string;
  toJPEG?: (quality: number) => Uint8Array;
  getSize?: () => { width: number; height: number };
}

interface WebviewElement extends HTMLElement {
  src: string;
  capturePage?: () => Promise<WebviewImage>;
  invalidate?: () => void;
}

interface BrowserSourceEntry {
  url: string;
  refs: number;
  frame: HTMLImageElement | ImageBitmap | HTMLCanvasElement | null;
  error: string | null;
  frameRate: number;
  listeners: Set<() => void>;
  disposeBackend: (() => void) | null;
  backendStarted: boolean;
  disposed: boolean;
}

let nativePublishCanvas: HTMLCanvasElement | null = null;

function publishNativeBrowserFrame(url: string, bitmap: ImageBitmap) {
  if (!isNativeProjectorOpen()) return;
  const activeScene = getActiveScene(sceneLibrary.get());
  if (!activeScene?.elements.some(
    element => element.type === 'browser' && element.visible && element.url === url
  )) return;
  const ipc = getElectronIpc();
  if (!ipc) return;
  try {
    const canvas = nativePublishCanvas || (nativePublishCanvas = document.createElement('canvas'));
    if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) {
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
    }
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) return;
    context.drawImage(bitmap, 0, 0);
    const pixels = context.getImageData(0, 0, bitmap.width, bitmap.height).data;
    ipc.send('native-browser-source-frame', {
      url,
      width: bitmap.width,
      height: bitmap.height,
      data: pixels
    });
  } catch {
    /* native browser texture is best-effort; Chromium still draws the source */
  }
}

export interface BrowserSourceLease {
  /** Latest shared frame, or null until the source has painted its first frame. */
  getFrame: () => HTMLImageElement | ImageBitmap | HTMLCanvasElement | null;
  getError: () => string | null;
  subscribe: (listener: () => void) => () => void;
  release: () => void;
}

const entries = new Map<string, BrowserSourceEntry>();
let referencedUrls = new Set<string>();
let libraryHooked = false;
let hiddenHost: HTMLDivElement | null = null;

/** Extract every browser URL that is still part of the saved scene library. */
export function collectBrowserUrls(scenes: { elements: { type: string; url?: string }[] }[]): Set<string> {
  const urls = new Set<string>();
  for (const scene of scenes) {
    for (const element of scene.elements) {
      if (element.type === 'browser' && element.url && element.url !== 'https://') {
        urls.add(element.url.trim());
      }
    }
  }
  return urls;
}

function ensureLibraryHook() {
  if (libraryHooked) return;
  libraryHooked = true;
  sceneLibrary.subscribe(library => {
    referencedUrls = collectBrowserUrls(library.scenes);
    for (const entry of [...entries.values()]) {
      if (entry.refs === 0 && !referencedUrls.has(entry.url)) disposeEntry(entry);
    }
  });
}

function ensureHiddenHost(): HTMLDivElement | null {
  if (typeof document === 'undefined' || !document.body) return null;
  if (hiddenHost && hiddenHost.isConnected) return hiddenHost;
  hiddenHost = document.createElement('div');
  hiddenHost.setAttribute('aria-hidden', 'true');
  // Keep the guest above the app's stacking contexts. If Chromium considers
  // the tiny 1%-opacity webview occluded, it paints the first frame and then
  // stops producing new frames. The high z-index keeps capture live; pointer
  // input passes through and the webview itself is almost invisible.
  hiddenHost.style.cssText =
    'position:fixed;left:0;top:0;width:1280px;height:720px;overflow:hidden;pointer-events:none;z-index:2147483647;';
  document.body.appendChild(hiddenHost);
  return hiddenHost;
}

function notify(entry: BrowserSourceEntry) {
  for (const listener of [...entry.listeners]) listener();
}

function setError(entry: BrowserSourceEntry, message: string | null) {
  if (entry.error === message || entry.disposed) return;
  entry.error = message;
  notify(entry);
}

function acceptFrame(
  entry: BrowserSourceEntry,
  source: HTMLImageElement | ImageBitmap | HTMLCanvasElement
) {
  if (entry.disposed) return;
  const previous = entry.frame;
  if (previous === source) return;
  entry.frame = source;
  if (previous && typeof ImageBitmap !== 'undefined' && previous instanceof ImageBitmap) {
    previous.close();
  }
  if (entry.error !== null) setError(entry, null);
}

function mountMjpeg(entry: BrowserSourceEntry, candidates: string[]) {
  const release = acquireMjpegStream(
    candidates,
    frame => acceptFrame(entry, frame),
    message => {
      if (entry.disposed) return;
      setError(
        entry,
        message ||
          (entry.url.startsWith('ndi://')
            ? 'NDI source unavailable. Install NDI Tools (NDI 6 runtime) and make sure the source is online.'
            : 'Camera stream unavailable. Check that the camera is online.')
      );
    }
  );
  entry.disposeBackend = release;
}

function mountWebview(entry: BrowserSourceEntry) {
  const host = ensureHiddenHost();
  if (!host) {
    setError(entry, 'Browser source unavailable in this window.');
    return;
  }
  const webview = document.createElement('webview') as WebviewElement;
  webview.src = entry.url;
  webview.style.cssText =
    'position:absolute;left:0;top:0;width:1280px;height:720px;opacity:0.01;pointer-events:none;';
  webview.setAttribute('allowpopups', 'false');
  webview.setAttribute('webpreferences', 'backgroundThrottling=no');
  host.appendChild(webview);

  let stopped = false;
  let busy = false;
  let loadFailed = false;
  let timer: number | null = null;

  const grab = async () => {
    if (stopped || busy || loadFailed || entry.disposed) return;
    if (typeof webview.capturePage !== 'function') return;
    busy = true;
    try {
      // Make sure an occluded/lightly-visible page keeps generating frames.
      try {
        webview.invalidate?.();
      } catch {
        /* older Electron webview implementation */
      }
      const image = await webview.capturePage();
      if (stopped || entry.disposed) return;
      let blob: Blob;
      if (typeof image.toJPEG === 'function') {
        const bytes = image.toJPEG(80);
        const copy = new Uint8Array(bytes.byteLength);
        copy.set(bytes);
        blob = new Blob([copy], { type: 'image/jpeg' });
      } else {
        blob = await (await fetch(image.toDataURL())).blob();
      }
      const bitmap = await createImageBitmap(blob);
      if (stopped || entry.disposed) {
        bitmap.close();
        return;
      }
      // Keep the bitmap alive while canvases read it; the next capture (or
      // disposal) closes the previous bitmap after swapping the reference.
      publishNativeBrowserFrame(entry.url, bitmap);
      acceptFrame(entry, bitmap);
    } catch {
      /* capture can fail while the page loads */
    } finally {
      busy = false;
    }
  };

  const onReady = () => {
    if (stopped || loadFailed || entry.disposed) return;
    const interval = Math.max(1000 / 60, Math.round(1000 / Math.min(60, Math.max(1, entry.frameRate))));
    if (timer !== null) window.clearInterval(timer);
    void grab();
    timer = window.setInterval(() => {
      void grab();
    }, interval);
  };
  const onFail = () => {
    loadFailed = true;
    setError(entry, 'Browser source unavailable. Check the URL and network connection.');
  };
  webview.addEventListener('dom-ready', onReady);
  webview.addEventListener('did-fail-load', onFail);
  entry.disposeBackend = () => {
    stopped = true;
    if (timer !== null) window.clearInterval(timer);
    webview.removeEventListener('dom-ready', onReady);
    webview.removeEventListener('did-fail-load', onFail);
    webview.remove();
  };
}

function startBackend(entry: BrowserSourceEntry) {
  if (entry.backendStarted || entry.disposed) return;
  entry.backendStarted = true;

  const mjpegCandidates = resolveDirectMjpegUrls(entry.url);
  if (mjpegCandidates.length > 0) {
    mountMjpeg(entry, mjpegCandidates);
    return;
  }
  const ipc = getElectronIpc();
  if (ipc && /^https?:/i.test(entry.url)) {
    // Camera viewer pages can wrap a real MJPEG stream; capturing such a page
    // in a webview crashes Electron 32, so resolve to the stream first.
    void ipc
      .invoke('resolve-browser-source', entry.url)
      .then((result: { kind?: string; url?: string } | null) => {
        if (entry.disposed) return;
        if (result?.kind === 'mjpeg' && result.url) mountMjpeg(entry, [result.url]);
        else mountWebview(entry);
      })
      .catch(() => {
        if (!entry.disposed) mountWebview(entry);
      });
    return;
  }
  mountWebview(entry);
}

function disposeEntry(entry: BrowserSourceEntry) {
  if (entry.disposed) return;
  entry.disposed = true;
  entry.disposeBackend?.();
  entry.disposeBackend = null;
  entry.listeners.clear();
  if (entry.frame && typeof ImageBitmap !== 'undefined' && entry.frame instanceof ImageBitmap) {
    entry.frame.close();
  }
  entry.frame = null;
  entries.delete(entry.url);
}

/**
 * Lease the persistent frame source for a URL.  Leases are cheap: all scene
 * canvases showing the same URL share one hidden browser and one frame canvas.
 */
export function acquireBrowserSource(url: string, frameRate = 30): BrowserSourceLease {
  ensureLibraryHook();
  const normalizedUrl = url.trim();
  let entry = entries.get(normalizedUrl);
  if (!entry) {
    entry = {
      url: normalizedUrl,
      refs: 0,
      frame: null,
      error: null,
      frameRate: Math.max(1, Math.min(60, Math.round(frameRate) || 30)),
      listeners: new Set(),
      disposeBackend: null,
      backendStarted: false,
      disposed: false
    };
    entries.set(normalizedUrl, entry);
    startBackend(entry);
  } else {
    entry.frameRate = Math.max(entry.frameRate, Math.max(1, Math.min(60, Math.round(frameRate) || 30)));
  }

  entry.refs += 1;
  let released = false;
  const target = entry;
  return {
    getFrame: () => (target.disposed ? null : target.frame),
    getError: () => (target.disposed ? null : target.error),
    subscribe: listener => {
      if (target.disposed) return () => {};
      target.listeners.add(listener);
      listener();
      return () => {
        target.listeners.delete(listener);
      };
    },
    release: () => {
      if (released) return;
      released = true;
      target.refs = Math.max(0, target.refs - 1);
      if (target.refs === 0 && !referencedUrls.has(target.url)) disposeEntry(target);
    }
  };
}

/** Exposed for diagnostics/tests; normal code releases through leases. */
export function getBrowserSourceCounts() {
  return {
    sources: entries.size,
    leases: [...entries.values()].reduce((total, entry) => total + entry.refs, 0)
  };
}
