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
  onFrame: (source: HTMLImageElement | ImageBitmap | HTMLCanvasElement) => void;
  onError: (message?: string) => void;
}

interface SharedMjpegStream {
  key: string;
  refCount: number;
  subscribers: Set<Subscriber>;
  img: HTMLImageElement | null;
  frame: HTMLImageElement | ImageBitmap | HTMLCanvasElement | null;
  rawAbort: AbortController | null;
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
  if (entry.rawAbort) {
    entry.rawAbort.abort();
    entry.rawAbort = null;
  }
  if (entry.img) {
    entry.img.onload = null;
    entry.img.onerror = null;
    entry.img.src = '';
    entry.img.remove();
    entry.img = null;
  }
  entry.frame = null;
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
      mountNativeRawStream(entry, payload.streamUrl);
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
      if (entry.frame) {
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
    entry.frame = img;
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

function rawStreamUrl(streamUrl: string): string {
  try {
    const url = new URL(streamUrl);
    url.pathname = url.pathname.replace(/\/videofeed\/?$/i, '/raw');
    return url.toString();
  } catch {
    return streamUrl.replace(/\/videofeed(?=$|\?)/i, '/raw');
  }
}

const RAW_RETRY_BASE_MS = 250;
const RAW_RETRY_MAX_MS = 5000;

function rawRetryDelayMs(attempt: number): number {
  const exponent = Math.max(0, Math.min(attempt, 5));
  return Math.min(RAW_RETRY_MAX_MS, RAW_RETRY_BASE_MS * (1 << exponent));
}

function waitForRawRetry(signal: AbortSignal, ms: number): Promise<void> {
  return new Promise(resolve => {
    if (signal.aborted) {
      resolve();
      return;
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    const finish = () => {
      if (timer !== undefined) clearTimeout(timer);
      signal.removeEventListener('abort', onAbort);
      resolve();
    };
    const onAbort = () => finish();
    signal.addEventListener('abort', onAbort, { once: true });
    timer = setTimeout(finish, ms);
  });
}

/**
 * NDI display path (OBS-like): receive raw RGBA8 frames from the native
 * receiver over its loopback binary stream. This bypasses JPEG encoding and
 * decoding entirely. Frames are painted into one shared offscreen canvas;
 * SceneCanvas instances draw that canvas as their browser frame.
 *
 * The pump reuses its 24-byte header, payload/ImageData buffer and copies
 * ReadableStream chunks directly into the destination. Transient fetch errors
 * and clean EOF retry /raw with bounded backoff; only definitive failures
 * (4xx or an invalid raw protocol header) fall back to legacy MJPEG.
 */
function mountNativeRawStream(entry: SharedMjpegStream, streamUrl: string) {
  if (entry.disposed) return;
  clearStreamImage(entry);
  cancelNdiClearTimer(entry);

  const controller = new AbortController();
  entry.rawAbort = controller;
  const canvas = document.createElement('canvas');
  const context = canvas.getContext('2d', { alpha: true });
  if (!context) {
    entry.rawAbort = null;
    mountNativeMjpegImage(entry, [streamUrl]);
    return;
  }

  const header = new Uint8Array(24);
  let frameWidth = 0;
  let frameHeight = 0;
  let framePixels: Uint8ClampedArray<ArrayBuffer> | null = null;
  let frameImageData: ImageData | null = null;
  let retryAttempt = 0;

  const isCurrent = () => !entry.disposed && entry.rawAbort === controller;

  const pump = async () => {
    try {
      while (isCurrent()) {
        let reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
        let pendingChunk: Uint8Array | null = null;
        let pendingOffset = 0;
        let fallbackToMjpeg = false;

        const readInto = async (
          destination: Uint8Array | Uint8ClampedArray,
          length: number
        ): Promise<boolean> => {
          let offset = 0;
          while (offset < length) {
            if (pendingChunk && pendingOffset < pendingChunk.byteLength) {
              const take = Math.min(pendingChunk.byteLength - pendingOffset, length - offset);
              destination.set(pendingChunk.subarray(pendingOffset, pendingOffset + take), offset);
              pendingOffset += take;
              offset += take;
              if (pendingOffset >= pendingChunk.byteLength) {
                pendingChunk = null;
                pendingOffset = 0;
              }
              continue;
            }
            const { done, value } = await reader!.read();
            if (done) return false;
            if (!value || value.byteLength === 0) continue;
            const take = Math.min(value.byteLength, length - offset);
            destination.set(value.subarray(0, take), offset);
            offset += take;
            if (take < value.byteLength) {
              pendingChunk = value;
              pendingOffset = take;
            }
          }
          return true;
        };

        try {
          const response = await fetch(rawStreamUrl(streamUrl), {
            signal: controller.signal,
            cache: 'no-store'
          });
          if (!isCurrent()) return;
          if (!response.ok) {
            fallbackToMjpeg = response.status >= 400 && response.status < 500;
            throw new Error(`NDI raw stream unavailable (${response.status})`);
          }
          if (!response.body) {
            fallbackToMjpeg = true;
            throw new Error('NDI raw stream has no body.');
          }
          reader = response.body.getReader();

          while (isCurrent()) {
            if (!(await readInto(header, 24))) break;
            if (!isCurrent()) return;
            const data = new DataView(header.buffer, header.byteOffset, header.byteLength);
            const magic = data.getUint32(0, true);
            const width = data.getUint32(4, true);
            const height = data.getUint32(8, true);
            const format = data.getUint32(12, true);
            const payloadLength = data.getUint32(16, true);
            if (magic !== 0x3152504c || format !== 1 || width < 1 || height < 1) {
              fallbackToMjpeg = true;
              throw new Error('Invalid NDI raw frame header.');
            }
            if (width > 7680 || height > 4320 || payloadLength !== width * height * 4) {
              fallbackToMjpeg = true;
              throw new Error('Unsupported NDI raw frame size.');
            }
            if (
              width !== frameWidth ||
              height !== frameHeight ||
              !framePixels ||
              !frameImageData
            ) {
              frameWidth = width;
              frameHeight = height;
              canvas.width = width;
              canvas.height = height;
              framePixels = new Uint8ClampedArray(payloadLength);
              frameImageData = new ImageData(framePixels, width, height);
            }
            if (!(await readInto(framePixels, payloadLength))) break;
            if (!isCurrent()) return;
            context.putImageData(frameImageData, 0, 0);
            retryAttempt = 0;
            entry.frame = canvas;
            entry.loaded = true;
            entry.errored = false;
            entry.errorMessage = undefined;
            entry.nativeActive = true;
            cancelNdiClearTimer(entry);
            entry.subscribers.forEach(subscriber => {
              try {
                subscriber.onFrame(canvas);
              } catch {
                /* one canvas consumer must not stop the raw-frame pump */
              }
            });
          }
        } catch {
          if (controller.signal.aborted || !isCurrent()) return;
          if (fallbackToMjpeg) {
            // Only a definitive incompatibility falls back to legacy MJPEG.
            // A transient disconnect keeps retrying /raw below.
            entry.rawAbort = null;
            controller.abort();
            mountNativeMjpegImage(entry, [streamUrl]);
            return;
          }
        } finally {
          try {
            await reader?.cancel();
          } catch {
            /* stream already closed */
          }
        }

        if (!isCurrent()) return;
        const delay = rawRetryDelayMs(retryAttempt);
        retryAttempt = Math.min(retryAttempt + 1, 6);
        await waitForRawRetry(controller.signal, delay);
      }
    } finally {
      if (entry.rawAbort === controller) entry.rawAbort = null;
    }
  };

  void pump();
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
  onFrame: (source: HTMLImageElement | ImageBitmap | HTMLCanvasElement) => void,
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
      frame: null,
      rawAbort: null,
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
            if (isNdi) mountNativeRawStream(current, res.streamUrl);
            else mountNativeMjpegImage(current, [res.streamUrl, ...httpUrls]);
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

  if (entry.loaded && entry.frame) {
    onFrame(entry.frame);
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
