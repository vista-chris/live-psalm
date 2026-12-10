/**
 * Zero-JS-per-frame MJPEG stream client for IP Webcam / HTTP MJPEG browser sources.
 * On Linux, spawns the native C loopback HTTP fan-out server (live_psalms_engine --mjpeg-http)
 * so the phone only serves ONE TCP socket while Preview, Program, and Audience canvases
 * read directly from a shared native Chromium <img> decoded in C++ on the GPU.
 * On Windows/web, connects directly via <img crossOrigin="anonymous"> (with LAN CORS headers
 * injected by electron/main.cjs).
 */

import { getElectronIpc as getElectronIpcBridge } from '../services/electronBridge';

interface Subscriber {
  onFrame: (source: HTMLImageElement | ImageBitmap) => void;
  onError: (message?: string) => void;
}

interface SharedMjpegStream {
  key: string;
  refCount: number;
  subscribers: Set<Subscriber>;
  img: HTMLImageElement | null;
  loaded: boolean;
  errored: boolean;
  errorMessage?: string;
  disposed: boolean;
  nativeActive: boolean;
}

const activeStreams = new Map<string, SharedMjpegStream>();

function getElectronIpc(): any {
  return getElectronIpcBridge();
}

function mountNativeMjpegImage(entry: SharedMjpegStream, candidateUrls: string[], index = 0) {
  if (entry.disposed) return;
  if (index >= candidateUrls.length) {
    entry.errored = true;
    entry.errorMessage = 'MJPEG stream unavailable.';
    entry.subscribers.forEach(sub => sub.onError(entry.errorMessage));
    return;
  }

  if (entry.img) {
    entry.img.onload = null;
    entry.img.onerror = null;
    entry.img.src = '';
    entry.img.remove();
    entry.img = null;
  }

  const img = document.createElement('img');
  img.crossOrigin = 'anonymous';
  img.decoding = 'async';
  // Keep inside viewport with non-zero opacity and no negative z-index so Chromium's
  // native C++ MJPEG decoder never occlusion-culls or throttles frame updates.
  img.style.cssText =
    'position:fixed;left:0;top:0;width:2px;height:2px;opacity:0.01;pointer-events:none;';

  img.onload = () => {
    if (entry.disposed) {
      img.src = '';
      img.remove();
      return;
    }
    entry.loaded = true;
    entry.subscribers.forEach(sub => sub.onFrame(img));
  };

  img.onerror = () => {
    if (entry.disposed) return;
    img.src = '';
    img.remove();
    if (entry.img === img) entry.img = null;
    mountNativeMjpegImage(entry, candidateUrls, index + 1);
  };

  entry.img = img;
  document.body.appendChild(img);
  img.src = candidateUrls[index];
}

export function resolveDirectMjpegUrls(rawUrl: string): string[] {
  // NDI sources are synthetic URLs resolved by the Electron main process into a
  // local MJPEG stream; hand them to the shared stream registry unchanged.
  if (/^ndi:\/\//i.test(rawUrl)) return [rawUrl];
  try {
    const parsed = new URL(rawUrl);
    if (/\/browserfs\.html$/i.test(parsed.pathname)) {
      const base = parsed.pathname;
      parsed.search = '';
      parsed.hash = '';
      const videoUrl = new URL(parsed.toString());
      videoUrl.pathname = base.replace(/\/browserfs\.html$/i, '/video');
      const feedUrl = new URL(parsed.toString());
      feedUrl.pathname = base.replace(/\/browserfs\.html$/i, '/videofeed');
      return [videoUrl.toString(), feedUrl.toString()];
    }
    if (/(\/video|\/videofeed|\/mjpeg|\/mjpegfeed|\.mjpg|\.mjpeg)$/i.test(parsed.pathname)) {
      return [parsed.toString()];
    }
    // Camera viewer pages wrap the real stream: "/c/<key>" returns HTML whose
    // <img> points at "/video?k=<key>".  Resolving it here keeps the frame on
    // the native MJPEG path instead of a captured webview, which crashes the
    // renderer while the stream repaints.
    const viewer = /^\/c\/([^/]+)\/?$/i.exec(parsed.pathname);
    if (viewer) {
      const streamUrl = new URL(parsed.toString());
      streamUrl.pathname = '/video';
      streamUrl.search = `?k=${encodeURIComponent(decodeURIComponent(viewer[1]))}`;
      streamUrl.hash = '';
      return [streamUrl.toString()];
    }
  } catch {
    /* ignore malformed URLs */
  }
  return [];
}

export function acquireMjpegStream(
  urls: string[],
  onFrame: (source: HTMLImageElement | ImageBitmap) => void,
  onError: (message?: string) => void
): () => void {
  const key = urls[0];
  const isNdi = urls.some(url => /^ndi:\/\//i.test(url));
  const httpUrls = urls.filter(url => !/^ndi:\/\//i.test(url));
  let entry = activeStreams.get(key);
  const ipc = getElectronIpc();

  const failNdi = (current: SharedMjpegStream, message?: string) => {
    current.nativeActive = false;
    current.errored = true;
    current.errorMessage = message || 'NDI source unavailable.';
    current.subscribers.forEach(sub => sub.onError(current.errorMessage));
  };

  if (!entry) {
    entry = {
      key,
      refCount: 0,
      subscribers: new Set(),
      img: null,
      loaded: false,
      errored: false,
      disposed: false,
      nativeActive: false
    };
    activeStreams.set(key, entry);

    if (ipc) {
      entry.nativeActive = true;
      void ipc
        .invoke('mjpeg-start', { key, urls })
        .then((res: { native?: boolean; streamUrl?: string; error?: string } | null) => {
          const current = activeStreams.get(key);
          if (!current || current.disposed) return;
          if (res?.native && res.streamUrl) {
            mountNativeMjpegImage(current, [res.streamUrl, ...httpUrls]);
          } else if (isNdi && httpUrls.length === 0) {
            failNdi(current, res?.error);
          } else {
            current.nativeActive = false;
            mountNativeMjpegImage(current, httpUrls.length ? httpUrls : urls);
          }
        })
        .catch((error: unknown) => {
          const current = activeStreams.get(key);
          if (!current || current.disposed) return;
          if (isNdi && httpUrls.length === 0) {
            failNdi(current, error instanceof Error ? error.message : undefined);
          } else {
            current.nativeActive = false;
            mountNativeMjpegImage(current, httpUrls.length ? httpUrls : urls);
          }
        });
    } else if (isNdi) {
      entry.errored = true;
      entry.errorMessage = 'NDI input requires the desktop app.';
    } else {
      mountNativeMjpegImage(entry, urls);
    }
  }

  const sub: Subscriber = { onFrame, onError };
  entry.refCount += 1;
  entry.subscribers.add(sub);

  if (entry.loaded && entry.img) {
    onFrame(entry.img);
  } else if (entry.errored) {
    onError(entry.errorMessage);
  }

  return () => {
    const current = activeStreams.get(key);
    if (!current) return;
    current.subscribers.delete(sub);
    current.refCount -= 1;
    if (current.refCount <= 0) {
      current.disposed = true;
      if (current.img) {
        current.img.onload = null;
        current.img.onerror = null;
        current.img.src = '';
        current.img.remove();
        current.img = null;
      }
      if (current.nativeActive && ipc) {
        current.nativeActive = false;
        ipc.send('mjpeg-stop', { key });
      }
      activeStreams.delete(key);
    }
  };
}
