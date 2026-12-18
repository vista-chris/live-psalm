/**
 * Zero-JS-per-frame MJPEG stream client for IP Webcam / HTTP MJPEG browser sources.
 * On Linux, spawns the native C loopback HTTP fan-out server (live_psalms_engine --mjpeg-http)
 * so the phone only serves ONE TCP socket while Preview, Program, and Audience canvases
 * read directly from a shared native Chromium <img> decoded in C++ on the GPU.
 * On Windows/web, connects directly via <img crossOrigin="anonymous"> (with LAN CORS headers
 * injected by electron/main.cjs).
 */

import { getElectronIpc as getElectronIpcBridge } from '../services/electronBridge';
import { StorageService } from '../services/storage';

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
  clearTimer: ReturnType<typeof setTimeout> | null;
}

const activeStreams = new Map<string, SharedMjpegStream>();

export interface NdiAudioPacket {
  key: string;
  sampleRate: number;
  channels: number;
  samples: number;
  timestamp?: number;
  timecode?: number;
  pcm: string;
}

const ndiAudioListeners = new Map<string, Set<(packet: NdiAudioPacket) => void>>();

export function subscribeNdiAudio(
  key: string,
  listener: (packet: NdiAudioPacket) => void
): () => void {
  let listeners = ndiAudioListeners.get(key);
  if (!listeners) {
    listeners = new Set();
    ndiAudioListeners.set(key, listeners);
  }
  listeners.add(listener);
  return () => {
    listeners!.delete(listener);
    if (listeners!.size === 0) ndiAudioListeners.delete(key);
  };
}

function getElectronIpc(): any {
  return getElectronIpcBridge();
}

function clearStreamImage(entry: SharedMjpegStream) {
  if (!entry.img) return;
  entry.img.onload = null;
  entry.img.onerror = null;
  entry.img.src = '';
  entry.img.remove();
  entry.img = null;
  entry.loaded = false;
}

function failNdiStream(current: SharedMjpegStream, message?: string) {
  current.nativeActive = false;
  current.errored = true;
  current.errorMessage = message || 'NDI source unavailable.';
  current.subscribers.forEach(sub => sub.onError(current.errorMessage));
}

function cancelNdiClearTimer(entry: SharedMjpegStream) {
  if (entry.clearTimer === null) return;
  clearTimeout(entry.clearTimer);
  entry.clearTimer = null;
}

function scheduleNdiClear(entry: SharedMjpegStream) {
  if (entry.clearTimer !== null) return;
  // "Keep last received content" leaves the last decoded frame on screen.
  // "Clear/reset ... (3sec)" removes it only after three seconds without a
  // recovered frame, matching the OBS NDI timeout option.
  let timeout: string = 'frame';
  try {
    timeout = StorageService.getSettings().ndiTimeout ?? 'frame';
  } catch {}
  if (timeout !== 'clear3s') return;
  entry.clearTimer = setTimeout(() => {
    entry.clearTimer = null;
    if (entry.disposed) return;
    clearStreamImage(entry);
    failNdiStream(entry, 'NDI source timed out.');
  }, 3000);
}

function configuredNdiOptions() {
  try {
    const settings = StorageService.getSettings();
    return {
      quality: settings.ndiQuality ?? 80,
      fps: settings.ndiFps ?? 30,
      maxWidth: settings.ndiMaxWidth ?? 1280,
      behavior: settings.ndiBehavior ?? 'pause',
      timeout: settings.ndiTimeout ?? 'frame',
      bandwidth: settings.ndiBandwidth ?? 'highest',
      avSync: settings.ndiAvSync ?? 'source_timing',
      hardwareAcceleration: Boolean(settings.ndiHardwareAcceleration),
      framesync: Boolean(settings.ndiFramesync),
      fixAlphaBlending: Boolean(settings.ndiFixAlphaBlending),
      latencyMode: settings.ndiLatencyMode ?? 'normal',
      enableAudio: settings.ndiEnableAudio !== false
    };
  } catch {
    return undefined;
  }
}

/** Push the current NDI options to main so active receivers restart in place. */
export function syncNdiSettingsToReceivers() {
  const ipc = getElectronIpc();
  if (!ipc) return;
  try {
    ipc.send('ndi-reconfigure', { options: configuredNdiOptions() });
  } catch {
    /* IPC unavailable while a window is closing */
  }
}

let ndiReceiverListenerBound = false;
function bindNdiReceiverEvents(ipc: any) {
  if (ndiReceiverListenerBound || !ipc || typeof ipc.on !== 'function') return;
  ndiReceiverListenerBound = true;
  ipc.on('ndi-receiver-state', (payload: any) => {
    if (!payload || typeof payload.key !== 'string') return;
    if (payload.state === 'audio' && typeof payload.pcm === 'string') {
      const listeners = ndiAudioListeners.get(payload.key);
      if (listeners) {
        for (const listener of listeners) {
          try {
            listener({
              key: payload.key,
              sampleRate: Number(payload.sampleRate) || 48000,
              channels: Number(payload.channels) || 2,
              samples: Number(payload.samples) || 0,
              timestamp: typeof payload.timestamp === 'number' ? payload.timestamp : undefined,
              timecode: typeof payload.timecode === 'number' ? payload.timecode : undefined,
              pcm: payload.pcm
            });
          } catch {
            /* one audio consumer must not break the receiver state stream */
          }
        }
      }
      return;
    }
    const entry = activeStreams.get(payload.key);
    if (!entry || entry.disposed) return;

    if (payload.state === 'ready' && typeof payload.streamUrl === 'string') {
      // A recovered receiver gets a new loopback port.  Replace the <img>
      // source rather than leaving the dead MJPEG connection in place.
      cancelNdiClearTimer(entry);
      entry.nativeActive = true;
      entry.errored = false;
      entry.errorMessage = undefined;
      entry.loaded = false;
      mountNativeMjpegImage(entry, [payload.streamUrl]);
      return;
    }

    if (payload.state === 'recovering') {
      entry.nativeActive = true;
      entry.errored = false;
      entry.errorMessage = undefined;
      scheduleNdiClear(entry);
      return;
    }

    if (payload.state === 'timeout') {
      cancelNdiClearTimer(entry);
      clearStreamImage(entry);
      failNdiStream(entry, payload.error || 'NDI source timed out.');
      return;
    }

    if (payload.state === 'error') {
      if (entry.img) {
        // Keep the last successfully decoded image until the timeout setting
        // asks us to clear it, even if recovery attempts are exhausted.
        entry.nativeActive = false;
        scheduleNdiClear(entry);
      } else {
        failNdiStream(entry, payload.error);
      }
    }
  });
}

function mountNativeMjpegImage(entry: SharedMjpegStream, candidateUrls: string[], index = 0) {
  if (entry.disposed) return;
  if (index >= candidateUrls.length) {
    entry.errored = true;
    entry.errorMessage = 'MJPEG stream unavailable.';
    entry.subscribers.forEach(sub => sub.onError(entry.errorMessage));
    return;
  }

  clearStreamImage(entry);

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
    cancelNdiClearTimer(entry);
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
  if (ipc && isNdi) bindNdiReceiverEvents(ipc);

  if (!entry) {
    entry = {
      key,
      refCount: 0,
      subscribers: new Set(),
      img: null,
      loaded: false,
      errored: false,
      disposed: false,
      nativeActive: false,
      clearTimer: null
    };
    activeStreams.set(key, entry);

    if (ipc) {
      entry.nativeActive = true;
      void ipc
        .invoke('mjpeg-start', {
          key,
          urls,
          ...(isNdi ? { options: configuredNdiOptions() } : {})
        })
        .then((res: { native?: boolean; streamUrl?: string; error?: string } | null) => {
          const current = activeStreams.get(key);
          if (!current || current.disposed) return;
          if (res?.native && res.streamUrl) {
            mountNativeMjpegImage(current, [res.streamUrl, ...httpUrls]);
          } else if (isNdi && httpUrls.length === 0) {
            failNdiStream(current, res?.error);
          } else {
            current.nativeActive = false;
            mountNativeMjpegImage(current, httpUrls.length ? httpUrls : urls);
          }
        })
        .catch((error: unknown) => {
          const current = activeStreams.get(key);
          if (!current || current.disposed) return;
          if (isNdi && httpUrls.length === 0) {
            failNdiStream(current, error instanceof Error ? error.message : undefined);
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
      cancelNdiClearTimer(current);
      clearStreamImage(current);
      if (current.nativeActive && ipc) {
        current.nativeActive = false;
        ipc.send('mjpeg-stop', { key });
      }
      activeStreams.delete(key);
    }
  };
}
