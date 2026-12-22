/*
 * preload.cjs — the only bridge between the sandboxed renderer and Electron.
 *
 * The renderer used to run with nodeIntegration: true and contextIsolation:
 * false, which gave every page in the app (including remote browser sources
 * loaded in a <webview>) unrestricted filesystem and process access.  This
 * preload replaces that with an explicit, small IPC surface: the renderer can
 * call the channels listed below and nothing else.  It runs with
 * sandbox: true, so it has no Node.js runtime beyond Electron's own IPC.
 */

const { contextBridge, ipcRenderer } = require('electron');

/** Renderer -> main, fire and forget. */
const SEND_CHANNELS = new Set([
  'broadcast-payload',
  'streaming-state',
  'open-audience-window',
  'close-audience-window',
  'open-stage-window',
  'close-stage-window',
  'open-led-window',
  'close-led-window',
  'open-multiview-window',
  'close-multiview-window',
  'move-output-window',
  'write-obs-files',
  'stream-data',
  'stream-video-chunk',
  'stream-audio-chunk',
  'broadcast-diagnostics-report',
  'recording-data',
  'mjpeg-stop',
  'ndi-reconfigure',
  'program-frame',
  'program-frame-raw',
  'program-feed-unsubscribe',
  'output-mirror-program'
]);

/** Renderer -> main request/response. */
const INVOKE_CHANNELS = new Set([
  'get-connected-displays',
  'get-network-ip',
  'get-network-port',
  'get-pairing-info',
  'regenerate-pairing-tokens',
  'get-window-status',
  'get-obs-output-dir',
  'get-obs-status',
  'obs-connect',
  'obs-disconnect',
  'obs-set-enabled',
  'obs-sync',
  'check-ffmpeg',
  'browse-ffmpeg',
  'browse-lut',
  'get-desktop-sources',
  'get-native-media-devices',
  'get-native-engine-status',
  'detect-encoders',
  'probe-encoder',
  'benchmark-native-engine',
  'stream-data',
  'stream-video-chunk',
  'stream-audio-chunk',
  'recording-data',
  'test-stream-target',
  'test-rtmp-connection',
  'start-stream',
  'stop-stream',
  'start-recording',
  'stop-recording',
  'get-default-recording-dir',
  'get-system-stats',
  'get-broadcast-diagnostics',
  'ndi-list-sources',
  'mjpeg-start',
  'resolve-browser-source',
  'program-feed-subscribe',
  'program-feed-status'
]);

/** Main -> renderer events. */
const RECEIVE_CHANNELS = new Set([
  'broadcast-payload',
  'displays-changed',
  'stream-state',
  'stream-stats',
  'stream-log',
  'stream-ended',
  'recording-ended',
  'program-frame',
  'program-frame-raw',
  'program-feed-demand',
  'ndi-receiver-state'
]);

/** Listener identity map so removeListener() can find the wrapper. */
const listenerWrappers = new WeakMap();

function assertSendable(channel) {
  if (!SEND_CHANNELS.has(channel)) {
    throw new Error(`Blocked IPC send on channel "${channel}"`);
  }
}

contextBridge.exposeInMainWorld('livePsalms', {
  platform: process.platform,
  ipc: {
    send(channel, ...args) {
      assertSendable(channel);
      ipcRenderer.send(channel, ...args);
    },
    invoke(channel, ...args) {
      if (!INVOKE_CHANNELS.has(channel)) {
        return Promise.reject(new Error(`Blocked IPC invoke on channel "${channel}"`));
      }
      return ipcRenderer.invoke(channel, ...args);
    },
    on(channel, listener) {
      if (!RECEIVE_CHANNELS.has(channel) || typeof listener !== 'function') return;
      // Keep the mapping per (channel, listener) so the renderer can remove it.
      let byChannel = listenerWrappers.get(listener);
      if (!byChannel) {
        byChannel = new Map();
        listenerWrappers.set(listener, byChannel);
      }
      if (byChannel.has(channel)) return;
      // Forward payload arguments only; never expose the Electron event
      // object (it carries the sender). Renderer listeners take the payload.
      const wrapper = (_event, ...args) => listener(...args);
      byChannel.set(channel, wrapper);
      ipcRenderer.on(channel, wrapper);
    },
    removeListener(channel, listener) {
      if (!RECEIVE_CHANNELS.has(channel) || typeof listener !== 'function') return;
      const byChannel = listenerWrappers.get(listener);
      const wrapper = byChannel && byChannel.get(channel);
      if (wrapper) {
        ipcRenderer.removeListener(channel, wrapper);
        byChannel.delete(channel);
      }
    }
  }
});
