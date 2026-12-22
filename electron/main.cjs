const { app, BrowserWindow, ipcMain, screen, Menu, dialog, session, shell, powerSaveBlocker, webContents } = require('electron');
const path = require('path');
const fs = require('fs');
const crypto = require('crypto');
const http = require('http');
const net = require('net');
const os = require('os');
const { fileURLToPath } = require('url');
const { execFile, spawn } = require('child_process');
const {
  LocalAuth,
  RateLimiter,
  extractToken,
  BROADCAST_MESSAGE_ROLES
} = require('./local-auth.cjs');
const { ObsService, parseObsEndpoint } = require('./obs-service.cjs');
const { NdiReceiverManager } = require('./ndi-receiver-manager.cjs');
const { BroadcastDiagnostics } = require('./broadcast-diagnostics.cjs');
const { attachRendererLifecycle } = require('./renderer-lifecycle.cjs');
const { SseHub } = require('./sse-hub.cjs');
const { programMirrorEnabledForOutput, programMirrorFeedQuery } = require('./output-display-mode.cjs');
const { NativeRendererHost } = require('./native-renderer-host.cjs');
const { NativeBrowserSourceServer } = require('./native-browser-source-server.cjs');
const {
  BroadcastSessionRegistry,
  raceWithCancellation,
  CancellationError
} = require('./broadcast-session.cjs');
const { MediaTransport, MediaTransportError } = require('./media-transport.cjs');
const { WebCodecsInput } = require('./webcodecs-input.cjs');
const {
  normalizeStreamSettings,
  scaleFilter,
  audioFilterArgs,
  muxerArgs,
  webcodecsFfmpegArgs,
  videoCodecArgs
} = require('./encoder-config.cjs');

/*
 * Chromium's OS sandbox needs either a setuid-root `chrome-sandbox` helper or
 * permission to create unprivileged user namespaces.  Ubuntu 23.10+ restricts
 * the latter through AppArmor, and the dev build in node_modules ships a
 * non-setuid helper, so Electron aborts before any JavaScript runs:
 *
 *   FATAL:setuid_sandbox_host.cc: The SUID sandbox helper binary was found,
 *   but is not configured correctly.
 *
 * `app.commandLine.appendSwitch('no-sandbox')` cannot fix that — the check
 * happens before this file is evaluated.  The launcher in
 * scripts/start-electron.cjs inspects the same facts and passes --no-sandbox
 * on the command line when needed, while a packaged .deb gets a 4755 helper
 * from electron-builder and keeps the sandbox.  We still append the switch
 * here as a best-effort for hosts where the check is later, and log exactly
 * what was found so the operator can act on it.
 */
function inspectLinuxSandbox() {
  if (process.platform !== 'linux') return { available: true, reason: '' };
  const helper = path.join(path.dirname(process.execPath), 'chrome-sandbox');
  try {
    if (fs.existsSync(helper)) {
      const stats = fs.statSync(helper);
      const setuidRoot = stats.uid === 0 && (stats.mode & 0o4000) !== 0;
      return setuidRoot
        ? { available: true, reason: 'chrome-sandbox is setuid root' }
        : {
            available: false,
            reason: `chrome-sandbox is not setuid root (uid=${stats.uid}, mode=${(stats.mode & 0o7777).toString(8)})`
          };
    }
  } catch (error) {
    return { available: false, reason: `could not inspect chrome-sandbox: ${error.message}` };
  }
  // No helper: Chromium falls back to unprivileged user namespaces.
  try {
    const restricted = fs
      .readFileSync('/proc/sys/kernel/apparmor_restrict_unprivileged_userns', 'utf8')
      .trim();
    if (restricted === '1') {
      return {
        available: false,
        reason: 'AppArmor restricts unprivileged user namespaces and no chrome-sandbox helper exists'
      };
    }
  } catch {
    /* kernel does not expose the setting */
  }
  return { available: true, reason: 'no helper needed' };
}

const linuxSandbox = inspectLinuxSandbox();
if (!linuxSandbox.available) {
  console.warn(
    `[security] Chromium's OS sandbox is unavailable (${linuxSandbox.reason}). ` +
      'Launch with `npm start` (which adds --no-sandbox only in this case) or install ' +
      'an AppArmor profile / package the app as a .deb so chrome-sandbox is setuid root. ' +
      'See docs/BUILD_AND_RELEASE.md. The renderer still runs with sandbox:true, ' +
      'contextIsolation:true and nodeIntegration:false.'
  );
  app.commandLine.appendSwitch('no-sandbox');
}

/** Session tokens for the LAN output/control server. */
const localAuth = new LocalAuth();
/** One OBS Studio bridge for the whole app (see electron/obs-service.cjs). */
let obsService = null;
let ndiReceivers = null;
const lanRateLimiter = new RateLimiter({ limit: 120, windowMs: 60_000 });
const broadcastRateLimiter = new RateLimiter({ limit: 60, windowMs: 60_000 });
const MAX_BROADCAST_BODY_BYTES = 512 * 1024;

/**
 * True when an IPC message comes from one of our own windows (packaged app
 * files or the Vite dev server).  Every handler goes through this gate so a
 * webview or a navigated page cannot reach privileged IPC.
 */
function isTrustedSender(event) {
  try {
    const frame = event?.senderFrame;
    if (!frame || !frame.url) return false;
    const url = frame.url;
    if (url.startsWith('file://')) {
      const distDir = path.join(__dirname, '..', 'dist');
      const filePath = fileURLToPath(url);
      const relative = path.relative(distDir, filePath);
      return relative !== '' && !relative.startsWith('..') && !path.isAbsolute(relative);
    }
    if (url.startsWith('http://localhost:3000') || url.startsWith('http://127.0.0.1:3000')) {
      return true;
    }
    return false;
  } catch {
    return false;
  }
}

/** ipcMain.handle with sender validation. */
function registerHandle(channel, handler) {
  ipcMain.handle(channel, (event, ...args) => {
    if (!isTrustedSender(event)) {
      throw new Error(`Blocked IPC request on "${channel}" from an untrusted frame.`);
    }
    return handler(event, ...args);
  });
}

/** ipcMain.on with sender validation (invalid senders are ignored). */
function registerOn(channel, handler) {
  ipcMain.on(channel, (event, ...args) => {
    if (!isTrustedSender(event)) return;
    handler(event, ...args);
  });
}

function getIconPath() {
  const file = process.platform === 'win32' ? 'icon.ico' : 'icon.png';
  const prodPath = path.join(__dirname, '../dist', file);
  const devPath = path.join(__dirname, '../public', file);
  if (fs.existsSync(prodPath)) return prodPath;
  if (fs.existsSync(devPath)) return devPath;
  const fallbackProd = path.join(__dirname, '../dist/icon.png');
  return fs.existsSync(fallbackProd) ? fallbackProd : path.join(__dirname, '../public/icon.png');
}

let mainWindow = null;
let audienceWindow = null;
let stageWindow = null;
let ledWindow = null;
let multiviewWindow = null;
/** Mirrors the "displays mirror the program feed" setting for link generation. */
let mirrorProgramEnabled = false;
/** Set once the operator confirms closing during a live stream/recording. */
let allowWindowClose = false;

/**
 * Main-process source of truth for live stream and recording ownership.
 *
 * Every encoder process, WebCodecs server/socket and renderer owner is
 * associated with a session here.  Delayed events from an old process can
 * never mutate a newer session, and renderer crash/reload, window destruction
 * and app quit all route through the same shutdown paths.
 */
const broadcastDiagnostics = new BroadcastDiagnostics();
const broadcastSessions = new BroadcastSessionRegistry({
  emit: (session, channel, payload) => {
    const enriched = broadcastDiagnostics.observeEvent(session, channel, payload);
    sendStreamEvent(channel, enriched);
  },
  onActiveChange: (active) => updateStreamPowerSave(active),
  onSessionCreated: (session) => {
    let rendererPid = null;
    try {
      rendererPid = webContents.fromId(session.ownerId)?.getOSProcessId?.() ?? null;
    } catch {
      /* a renderer may already be gone while its session is being finalized */
    }
    broadcastDiagnostics.registerSession(session, { rendererPid });
  },
  onSessionFinalized: (session, info) => broadcastDiagnostics.observeFinalized(session, info)
});

// Default directory for Direct OBS File Output (Text GDI+ Read-from-file integration)
function getObsOutputDir() {
  try {
    const docsDir = app.getPath('documents');
    return path.join(docsDir, 'LivePsalms-OBS');
  } catch (e) {
    return path.join(os.homedir(), 'LivePsalms-OBS');
  }
}

function writeObsDirectFiles(data = {}) {
  try {
    const outDir = getObsOutputDir();
    if (!fs.existsSync(outDir)) {
      fs.mkdirSync(outDir, { recursive: true });
    }
    const isHidden = data.isBlack || data.isClear;
    const slideTitle = isHidden ? '' : (data.title || '');
    const slideContent = isHidden ? '' : (data.content || '');
    const slideSubtitle = isHidden ? '' : (data.subtitle || '');
    const tickerText = isHidden ? '' : (data.ticker || '');
    const combinedSlide = [slideTitle, slideContent, slideSubtitle].filter(Boolean).join('\n');

    fs.writeFileSync(path.join(outDir, 'live_title.txt'), slideTitle, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_slide.txt'), slideContent, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_subtitle.txt'), slideSubtitle, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'live_combined.txt'), combinedSlide, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'lower_third.txt'), tickerText, 'utf-8');
    fs.writeFileSync(path.join(outDir, 'obs_state.json'), JSON.stringify({
      title: slideTitle,
      content: slideContent,
      subtitle: slideSubtitle,
      ticker: tickerText,
      updatedAt: Date.now()
    }, null, 2), 'utf-8');
    return { success: true, dir: outDir };
  } catch (err) {
    console.warn('Error writing OBS direct files:', err.message);
    return { success: false, error: err.message };
  }
}

// Bounded SSE fan-out with a replay cache for newly connected displays.
// See electron/sse-hub.cjs: a slow client can no longer grow the app's memory.
const sseHub = new SseHub({
  log: (message) => console.warn(`[sse] ${message}`)
});
sseHub.start();

function broadcastToSseClients(payload) {
  sseHub.broadcast(payload);
}

function getLocalIpAddresses() {
  const interfaces = os.networkInterfaces();
  const addresses = [];
  for (const name of Object.keys(interfaces)) {
    for (const net of interfaces[name]) {
      if (net.family === 'IPv4' && !net.internal) {
        addresses.push(net.address);
      }
    }
  }
  return addresses.length > 0 ? addresses : ['127.0.0.1'];
}

let localNetworkPort = 8080;

function sendJson(res, status, body) {
  try {
    res.writeHead(status, {
      'Content-Type': 'application/json; charset=utf-8',
      'Cache-Control': 'no-store',
      'Access-Control-Allow-Origin': '*',
      'Access-Control-Allow-Headers': 'Content-Type, X-LP-Token',
      'Access-Control-Allow-Methods': 'GET, POST, OPTIONS'
    });
    res.end(JSON.stringify(body));
  } catch {
    /* client already gone */
  }
}

/** Reads a JSON body with a hard size cap.  Calls back with (err, value). */
function readJsonBody(req, res, limitBytes, callback) {
  let body = '';
  let received = 0;
  let exceeded = false;
  req.on('data', (chunk) => {
    if (exceeded) return;
    received += chunk.length;
    if (received > limitBytes) {
      exceeded = true;
      sendJson(res, 413, { ok: false, error: 'Request body too large.' });
      req.destroy();
      return;
    }
    body += chunk.toString('utf8');
  });
  req.on('end', () => {
    if (exceeded) return;
    if (!body) return callback(null, {});
    try {
      callback(null, JSON.parse(body));
    } catch {
      sendJson(res, 400, { ok: false, error: 'Invalid JSON body.' });
    }
  });
}

/** Returns true when the request carries a token for the role; replies when not. */
function ensureRole(req, res, parsedUrl, role) {
  const auth = localAuth.verify(extractToken(req, parsedUrl), role);
  if (auth.ok) return true;
  sendJson(res, auth.reason === 'insufficient-role' ? 403 : 401, {
    ok: false,
    error:
      auth.reason === 'insufficient-role'
        ? 'This token is read-only.'
        : 'Missing or expired token.'
  });
  return false;
}

function tokenByLabel(label) {
  for (const [token, entry] of localAuth.tokens) {
    if (entry.label === label) return token;
  }
  return '';
}

/** Tokenised URLs for the operator screen (Settings -> OBS and network). */
function getPairingInfo() {
  const byLabel = tokenByLabel;
  const host = getLocalIpAddresses()[0] || '127.0.0.1';
  const base = `http://${host}:${localNetworkPort}`;
  const monitor = byLabel('Displays');
  const operator = byLabel('Remote control');
  // When displays mirror the program feed, the network links request it too so
  // tablets consume one hosted stream instead of pulling the camera each.
  const feed = mirrorProgramEnabled ? '&feed=1' : '';
  return {
    baseUrl: base,
    port: localNetworkPort,
    expiresAt: localAuth.describe().expiresAt,
    displays: {
      audience: `${base}/?output=audience${feed}&token=${encodeURIComponent(monitor)}`,
      stage: `${base}/?output=stage&token=${encodeURIComponent(monitor)}`,
      led: `${base}/?output=led${feed}&token=${encodeURIComponent(monitor)}`
    },
    remoteControl: `${base}/?output=audience&remote=1&token=${encodeURIComponent(operator)}`
  };
}

/**
 * Program feed — one composite, every output.
 *
 * The control window owns the only program compositor.  It publishes the
 * composited canvas as JPEG frames; this hub keeps the newest frame and fans it
 * out to output windows (IPC) and network displays (MJPEG).  Encoding runs
 * asynchronously off the UI thread, and only while something is watching.
 */
const PROGRAM_FEED_BOUNDARY = 'lpfeed';
const programFeed = {
  latest: null,
  latestRaw: null,
  seq: 0,
  rawSeq: 0,
  width: 0,
  height: 0,
  rawWidth: 0,
  rawHeight: 0,
  windowConsumers: new Set(),
  httpConsumers: new Set(),
  publisherReady: false,
  frames: 0
};

function programFeedHasConsumers() {
  return programFeed.windowConsumers.size > 0 || programFeed.httpConsumers.size > 0;
}

/** Tells the control window whether it should be encoding right now. */
function notifyProgramFeedDemand() {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  try {
    mainWindow.webContents.send('program-feed-demand', {
      // JPEG is far cheaper than copying 8 MB of raw RGBA per frame from the
      // control canvas. Both Electron outputs and network displays use it.
      raw: false,
      jpeg: programFeedHasConsumers()
    });
  } catch {
    /* window is going away */
  }
}

function writeProgramFeedPart(res, buffer) {
  try {
    res.write(`--${PROGRAM_FEED_BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: ${buffer.length}\r\n\r\n`);
    res.write(buffer);
    res.write('\r\n');
  } catch {
    programFeed.httpConsumers.delete(res);
  }
}

function startProgramFeedStream(res) {
  res.writeHead(200, {
    'Content-Type': `multipart/x-mixed-replace; boundary=${PROGRAM_FEED_BOUNDARY}`,
    'Cache-Control': 'no-cache, no-transform',
    Pragma: 'no-cache',
    Connection: 'keep-alive',
    'Access-Control-Allow-Origin': '*'
  });
  if (res.socket) res.socket.setNoDelay(true);
  programFeed.httpConsumers.add(res);
  notifyProgramFeedDemand();
  if (programFeed.latest) writeProgramFeedPart(res, programFeed.latest);
  const cleanup = () => {
    if (programFeed.httpConsumers.delete(res)) notifyProgramFeedDemand();
  };
  res.on('close', cleanup);
  res.on('error', cleanup);
}

function publishProgramFrame(bytes, seq, width, height) {
  const buffer = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
  if (buffer.length === 0) return;
  programFeed.latest = buffer;
  programFeed.seq = Number(seq) || programFeed.seq + 1;
  programFeed.width = Number(width) || 0;
  programFeed.height = Number(height) || 0;
  programFeed.frames += 1;

  const jpeg = new Uint8Array(buffer);
  for (const id of programFeed.windowConsumers) {
    const contents = webContents.fromId(id);
    if (!contents || contents.isDestroyed()) {
      programFeed.windowConsumers.delete(id);
      continue;
    }
    try {
      contents.send('program-frame', jpeg, programFeed.seq, programFeed.width, programFeed.height);
    } catch {
      programFeed.windowConsumers.delete(id);
    }
  }
  for (const res of programFeed.httpConsumers) writeProgramFeedPart(res, buffer);
}

function publishProgramRawFrame(bytes, seq, width, height) {
  let buffer;
  if (Buffer.isBuffer(bytes)) buffer = bytes;
  else if (ArrayBuffer.isView(bytes)) {
    buffer = Buffer.from(bytes.buffer, bytes.byteOffset || 0, bytes.byteLength || 0);
  } else if (bytes instanceof ArrayBuffer) buffer = Buffer.from(bytes);
  else buffer = Buffer.from(bytes);
  if (buffer.length === 0) return;
  programFeed.latestRaw = buffer;
  programFeed.rawSeq = Number(seq) || programFeed.rawSeq + 1;
  programFeed.rawWidth = Number(width) || 0;
  programFeed.rawHeight = Number(height) || 0;
  programFeed.frames += 1;

  for (const id of programFeed.windowConsumers) {
    const contents = webContents.fromId(id);
    if (!contents || contents.isDestroyed()) {
      programFeed.windowConsumers.delete(id);
      continue;
    }
    try {
      contents.send(
        'program-frame-raw',
        buffer,
        programFeed.rawSeq,
        programFeed.rawWidth,
        programFeed.rawHeight
      );
    } catch {
      programFeed.windowConsumers.delete(id);
    }
  }
}

registerHandle('program-feed-subscribe', (event) => {
  programFeed.windowConsumers.add(event.sender.id);
  event.sender.once('destroyed', () => {
    if (programFeed.windowConsumers.delete(event.sender.id)) notifyProgramFeedDemand();
  });
  notifyProgramFeedDemand();
  if (programFeed.latest) {
    try {
      event.sender.send(
        'program-frame',
        new Uint8Array(programFeed.latest),
        programFeed.seq,
        programFeed.width,
        programFeed.height
      );
    } catch {
      /* subscriber vanished while subscribing */
    }
  }
  return {
    ok: true,
    seq: programFeed.seq,
    width: programFeed.width,
    height: programFeed.height,
    hasFrame: Boolean(programFeed.latestRaw || programFeed.latest)
  };
});

registerOn('program-feed-unsubscribe', (event) => {
  if (programFeed.windowConsumers.delete(event.sender.id)) notifyProgramFeedDemand();
});

registerHandle('program-feed-status', () => ({
  demand: programFeedHasConsumers(),
  raw: false,
  jpeg: programFeedHasConsumers()
}));

registerOn('program-frame', (_event, bytes, seq, width, height) => {
  publishProgramFrame(bytes, seq, width, height);
});

registerOn('program-frame-raw', (_event, bytes, seq, width, height) => {
  publishProgramRawFrame(bytes, seq, width, height);
});

// The renderer owns the setting (localStorage); main only needs it to decide
// whether the network display links should ask for the feed.
registerOn('output-mirror-program', (_event, enabled) => {
  mirrorProgramEnabled = Boolean(enabled);
});

function startLocalNetworkServer() {
  const CANDIDATE_PORTS = [8080, 8081, 8082, 8090];
  let portIdx = 0;

  const server = http.createServer(async (req, res) => {
    try {
      const parsedUrl = new URL(req.url, `http://${req.headers.host || 'localhost'}`);
      const pathname = parsedUrl.pathname;
      const clientIp = (req.socket && req.socket.remoteAddress) || 'unknown';

      if (req.method === 'OPTIONS') {
        res.writeHead(204, {
          'Access-Control-Allow-Origin': '*',
          'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
          'Access-Control-Allow-Headers': 'Content-Type'
        });
        res.end();
        return;
      }

      let apiAuth = { ok: false, role: 'monitor' };
      if (pathname.startsWith('/api/')) {
        if (!lanRateLimiter.take(clientIp)) {
          sendJson(res, 429, { ok: false, error: 'Too many requests. Slow down and try again.' });
          return;
        }
        // A display needs read access; changing the service needs operator.
        const requiredRole = pathname === '/api/broadcast' ? 'operator' : 'monitor';
        apiAuth = localAuth.verify(extractToken(req, parsedUrl), requiredRole);
        if (!apiAuth.ok) {
          sendJson(res, apiAuth.reason === 'insufficient-role' ? 403 : 401, {
            ok: false,
            error:
              apiAuth.reason === 'insufficient-role'
                ? 'This link is read-only. Use the remote-control link from Live Psalms to control the service.'
                : 'Missing or expired display token. Open Settings -> OBS and network in Live Psalms and use the links shown there.'
          });
          return;
        }
        if (pathname === '/api/broadcast' && !broadcastRateLimiter.take(clientIp)) {
          sendJson(res, 429, { ok: false, error: 'Too many control requests. Slow down.' });
          return;
        }
      }

      // Shared program composite for network displays: one stream from the
      // host instead of every tablet pulling the camera itself.
      if (pathname === '/api/program-feed') {
        startProgramFeedStream(res);
        return;
      }

      // SSE endpoint for real-time wireless network display sync (Stage tablets, Audience, LED walls, OBS)
      if (pathname === '/api/events') {
        res.writeHead(200, {
          'Content-Type': 'text/event-stream',
          'Cache-Control': 'no-cache, no-transform',
          'Connection': 'keep-alive',
          'X-Accel-Buffering': 'no',
          'Access-Control-Allow-Origin': '*'
        });
        if (res.socket) res.socket.setNoDelay(true);
        const client = sseHub.addClient(res, { ip: clientIp, role: apiAuth.role });
        // Replay the latest authoritative state so a display is correct before
        // the next change arrives.
        sseHub.replay(client);
        // Also ask the main console to emit a fresh initial state snapshot.
        if (mainWindow && !mainWindow.isDestroyed()) {
          mainWindow.webContents.send('broadcast-payload', {
            type: 'REQUEST_INITIAL_STATE',
            _msgId: `sse-init-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`
          });
        }
        req.on('close', () => sseHub.removeClient(client, 'request-close'));
        return;
      }

      // Wireless client -> Main console broadcast relay (e.g. REQUEST_INITIAL_STATE)
      if (pathname === '/api/broadcast' && req.method === 'POST') {
        let body = '';
        let received = 0;
        let rejected = false;
        req.on('data', chunk => {
          if (rejected) return;
          received += chunk.length;
          if (received > MAX_BROADCAST_BODY_BYTES) {
            rejected = true;
            sendJson(res, 413, { ok: false, error: 'Broadcast payload too large.' });
            req.destroy();
            return;
          }
          body += chunk.toString('utf8');
        });
        req.on('end', () => {
          if (rejected) return;
          let payload;
          try {
            payload = JSON.parse(body);
          } catch {
            sendJson(res, 400, { ok: false, error: 'Invalid JSON body.' });
            return;
          }
          if (!payload || typeof payload.type !== 'string' || !BROADCAST_MESSAGE_ROLES[payload.type]) {
            sendJson(res, 400, { ok: false, error: 'Unknown broadcast message type.' });
            return;
          }
          const required = BROADCAST_MESSAGE_ROLES[payload.type];
          const auth = localAuth.verify(extractToken(req, parsedUrl), required);
          if (!auth.ok) {
            sendJson(res, 403, { ok: false, error: 'This token cannot send that command.' });
            return;
          }
          if (payload.type !== 'REQUEST_INITIAL_STATE') {
            broadcastToSseClients(payload);
          }
          const allWindows = [mainWindow, audienceWindow, stageWindow, ledWindow, multiviewWindow];
          for (const win of allWindows) {
            if (win && !win.isDestroyed()) {
              win.webContents.send('broadcast-payload', payload);
            }
          }
          sendJson(res, 200, { ok: true });
        });
        return;
      }

      // Direct JSON state endpoint for OBS / external integrations
      if (pathname === '/api/obs/state') {
        const outDir = getObsOutputDir();
        const statePath = path.join(outDir, 'obs_state.json');
        let jsonStr = JSON.stringify({ title: '', content: '', subtitle: '', ticker: '' });
        if (fs.existsSync(statePath)) {
          try { jsonStr = fs.readFileSync(statePath, 'utf-8'); } catch (e) {}
        }
        res.writeHead(200, {
          'Content-Type': 'application/json',
          'Cache-Control': 'no-cache',
          'Access-Control-Allow-Origin': '*'
        });
        res.end(jsonStr, 'utf-8');
        return;
      }

      if (pathname === '/api/obs/connect' && req.method === 'POST') {
        if (!ensureRole(req, res, parsedUrl, 'operator')) return;
        readJsonBody(req, res, 16 * 1024, async (_err, data = {}) => {
          if (!obsService) {
            sendJson(res, 503, { connected: false, error: 'OBS bridge is not available.' });
            return;
          }
          const url = typeof data.url === 'string' && data.url ? data.url : obsService.url;
          const password = typeof data.password === 'string' ? data.password : '';
          try {
            const result = await obsService.connect({ url, password, persist: true });
            sendJson(res, 200, result);
          } catch (error) {
            sendJson(res, 200, { connected: false, error: error.message });
          }
        });
        return;
      }

      if (pathname === '/api/obs/disconnect' && req.method === 'POST') {
        if (!ensureRole(req, res, parsedUrl, 'operator')) return;
        if (obsService) await obsService.disconnect();
        sendJson(res, 200, { connected: false });
        return;
      }

      if (pathname === '/api/obs/sync' && req.method === 'POST') {
        if (!ensureRole(req, res, parsedUrl, 'operator')) return;
        readJsonBody(req, res, MAX_BROADCAST_BODY_BYTES, async (_err, data = {}) => {
          const dir = writeObsDirectFiles(data);
          if (!obsService) {
            sendJson(res, 200, { ok: true, dir, obsConnected: false });
            return;
          }
          try {
            const result = await obsService.push(data);
            sendJson(res, 200, { ok: true, dir, obsConnected: result.connected });
          } catch (error) {
            sendJson(res, 200, { ok: false, dir, obsConnected: false, error: error.message });
          }
        });
        return;
      }

      if (pathname === '/api/obs/info' && req.method === 'GET') {
        if (!ensureRole(req, res, parsedUrl, 'monitor')) return;
        sendJson(res, 200, {
          obsOutputDir: getObsOutputDir(),
          networkIps: getLocalIpAddresses(),
          obsConnected: Boolean(obsService && obsService.status().connected),
          obsState: obsService ? obsService.status().state : 'unavailable',
          obsError: obsService ? obsService.status().error || null : null
        });
        return;
      }

      const distDir = path.join(__dirname, '../dist');
      const safeRel = pathname.replace(/^\/+/, '');
      let filePath = path.resolve(distDir, safeRel);
      // Refuse anything that resolves outside dist (encoded dot segments,
      // symlinks in a tampered install, platform separators in the path).
      const relativeToDist = path.relative(distDir, filePath);
      if (relativeToDist.startsWith('..') || path.isAbsolute(relativeToDist)) {
        res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
        res.end('Not found');
        return;
      }

      if (pathname === '/' || pathname.startsWith('/output')) {
        filePath = path.join(distDir, 'index.html');
      }

      fs.stat(filePath, (err, stats) => {
        if (err || !stats.isFile()) {
          filePath = path.join(distDir, 'index.html');
        }

        const ext = path.extname(filePath).toLowerCase();
        const mimeTypes = {
          '.html': 'text/html; charset=utf-8',
          '.js': 'text/javascript; charset=utf-8',
          '.mjs': 'text/javascript; charset=utf-8',
          '.css': 'text/css; charset=utf-8',
          '.json': 'application/json; charset=utf-8',
          '.png': 'image/png',
          '.jpg': 'image/jpeg',
          '.jpeg': 'image/jpeg',
          '.webp': 'image/webp',
          '.ico': 'image/x-icon',
          '.svg': 'image/svg+xml',
          '.woff': 'font/woff',
          '.woff2': 'font/woff2',
          '.ttf': 'font/ttf',
          '.otf': 'font/otf',
          '.mp4': 'video/mp4',
          '.webm': 'video/webm'
        };
        const contentType = mimeTypes[ext] || 'application/octet-stream';

        fs.readFile(filePath, (error, content) => {
          if (error) {
            res.writeHead(500);
            res.end('Server Error');
          } else {
            res.writeHead(200, {
              'Content-Type': contentType,
              'Cache-Control': ext === '.html' ? 'no-cache' : 'public, max-age=3600',
              'Access-Control-Allow-Origin': '*',
              'Access-Control-Allow-Methods': 'GET, POST, OPTIONS'
            });
            res.end(content);
          }
        });
      });
    } catch (e) {
      if (!res.headersSent) {
        res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' });
        res.end('Error');
      } else if (!res.writableEnded) {
        res.end();
      }
    }
  });

  server.on('error', (err) => {
    if (err.code === 'EADDRINUSE' && portIdx + 1 < CANDIDATE_PORTS.length) {
      portIdx += 1;
      const nextPort = CANDIDATE_PORTS[portIdx];
      localNetworkPort = nextPort;
      console.warn(`Port busy, retrying Local Network Output Server on port ${nextPort}`);
      server.listen(nextPort, '0.0.0.0');
      return;
    }
    console.warn('Local network server port warning:', err.message);
  });

  localNetworkPort = CANDIDATE_PORTS[0];
  server.listen(localNetworkPort, '0.0.0.0', () => {
    console.log(`Live Psalms Local Network Output Server running on http://0.0.0.0:${localNetworkPort}`);
  });
}

function loadAppOutputUrl(win, outputQuery, extraQuery) {
  const isDev = !app.isPackaged && process.env.NODE_ENV === 'development';
  const htmlPath = path.join(__dirname, '../dist/index.html');
  const query = { ...(outputQuery ? { output: outputQuery } : {}), ...(extraQuery || {}) };
  const search = new URLSearchParams(query).toString();
  if (isDev) {
    win.loadURL(`http://localhost:3000${search ? `?${search}` : ''}`);
  } else if (search) {
    win.loadFile(htmlPath, { query });
  } else {
    win.loadFile(htmlPath);
  }
}

/** Same-origin check for our own app documents. */
function isAppUrl(rawUrl) {
  try {
    const url = new URL(rawUrl);
    if (url.protocol === 'file:') {
      const distDir = path.join(__dirname, '..', 'dist');
      const relative = path.relative(distDir, fileURLToPath(url));
      return relative !== '' && !relative.startsWith('..') && !path.isAbsolute(relative);
    }
    if (url.protocol === 'http:' && (url.hostname === 'localhost' || url.hostname === '127.0.0.1')) {
      return url.port === '3000';
    }
    return false;
  } catch {
    return false;
  }
}

/**
 * Browser sources are rendered in <webview>.  Strip any node/preload access
 * they might ask for and restrict them to http(s), so a scene URL cannot turn
 * into a filesystem reader.
 */
function guardWebviewAttach(win) {
  win.webContents.on('will-attach-webview', (event, webPreferences, params) => {
    delete webPreferences.preload;
    webPreferences.nodeIntegration = false;
    webPreferences.contextIsolation = true;
    webPreferences.sandbox = true;
    webPreferences.webSecurity = true;
    // The source lives off the visible layout and is sampled by capturePage.
    // Keep animated pages painting even when the host surface is tiny/occluded.
    webPreferences.backgroundThrottling = false;
    if (!/^https?:\/\//i.test(params.src || '')) {
      event.preventDefault();
    }
  });
}

// A renderer crash used to take the whole UI down with it.  The lifecycle
// helper reloads it at most twice per minute and releases every broadcast and
// NDI receiver owned by the old document on crash, reload or destruction.
attachRendererLifecycle({
  app,
  broadcastSessions,
  releaseNdiOwner: (ownerId) => {
    if (ndiReceivers) ndiReceivers.releaseOwner(ownerId);
  }
});

function createMainWindow() {
  allowWindowClose = false;
  mainWindow = new BrowserWindow({
    width: 1400,
    height: 900,
    minWidth: 1024,
    minHeight: 700,
    title: 'Live Psalms',
    icon: getIconPath(),
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      // The renderer is sandboxed and isolated; everything privileged goes
      // through the allow-listed IPC surface in electron/preload.cjs.
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
      webSecurity: true,
      allowRunningInsecureContent: false,
      webviewTag: true,
      // The scene canvas is composed in a window; pausing it when occluded
      // would freeze the stream.
      backgroundThrottling: false
    },
    backgroundColor: '#0e0e10'
  });

  mainWindow.setMenuBarVisibility(false);
  mainWindow.setMenu(null);

  // Output windows are created through IPC, never through window.open().
  // Anything else that tries to open a window is a navigation attempt: send
  // real web links to the OS browser and refuse everything else.
  mainWindow.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) {
      void shell.openExternal(url).catch(() => {});
    }
    return { action: 'deny' };
  });
  mainWindow.webContents.on('will-navigate', (event, url) => {
    if (!isAppUrl(url)) {
      event.preventDefault();
      if (/^https?:\/\//i.test(url)) void shell.openExternal(url).catch(() => {});
    }
  });
  guardWebviewAttach(mainWindow);

  loadAppOutputUrl(mainWindow, null);

  mainWindow.on('close', async (event) => {
    if (allowWindowClose || !broadcastSessions.hasActiveSessions()) return;
    event.preventDefault();

    const win = mainWindow;
    if (!win || win.isDestroyed()) return;
    const active = broadcastSessions.describeActive();
    const streaming = Boolean(active.stream);
    const recording = Boolean(active.recording);
    const what =
      streaming && recording
        ? 'A live stream and recording are currently running.'
        : recording
        ? 'A recording is currently running.'
        : 'A live stream is currently running.';
    const streamOnly = streaming && !recording;

    const { response } = await dialog.showMessageBox(win, {
      type: 'warning',
      buttons: streamOnly ? ['End stream and close', 'Keep streaming'] : ['End broadcast and close', 'Keep running'],
      defaultId: 1,
      cancelId: 1,
      noLink: true,
      title: streamOnly ? 'Live stream is running' : 'Broadcast is running',
      message: what,
      detail: 'Closing Live Psalms will stop the broadcast. End it and close the app?'
    });

    if (response === 0) {
      allowWindowClose = true;
      await broadcastSessions.shutdownAll('window-close', { blockNewStarts: false });
      if (!win.isDestroyed()) win.close();
    }
  });

  mainWindow.on('closed', () => {
    mainWindow = null;
    if (audienceWindow && !audienceWindow.isDestroyed()) audienceWindow.close();
    if (stageWindow && !stageWindow.isDestroyed()) stageWindow.close();
    if (ledWindow && !ledWindow.isDestroyed()) ledWindow.close();
    if (multiviewWindow && !multiviewWindow.isDestroyed()) multiviewWindow.close();
  });
}

let cachedFallbackDisplays = [];

async function getConnectedDisplaysList() {
  const displays = screen.getAllDisplays();
  const primary = screen.getPrimaryDisplay();
  let formatted = displays.map((d, idx) => ({
    id: String(d.id),
    index: idx + 1,
    label: d.label || (d.id === primary.id ? `Display ${idx + 1} (Primary)` : `Display ${idx + 1} (External)`),
    isPrimary: d.id === primary.id,
    bounds: d.bounds,
    resolution: `${d.bounds.width}x${d.bounds.height}`
  }));

  if (process.platform === 'linux' && formatted.length <= 1) {
    try {
      const xrandrDisplays = await new Promise((resolve) => {
        execFile('xrandr', ['--listactivemonitors'], { timeout: 2500 }, (err, stdout = '') => {
          if (err || !stdout) return resolve([]);
          const parsed = [];
          for (const line of stdout.split('\n')) {
            const m = line.match(/^\s*\d+:\s+(\+\*?|\*?)\S+\s+(\d+)(?:\/\d+)?x(\d+)(?:\/\d+)?\+(\-?\d+)\+(\-?\d+)\s+(.+)$/);
            if (!m) continue;
            const isPrim = m[1].includes('*');
            const w = parseInt(m[2], 10);
            const h = parseInt(m[3], 10);
            const x = parseInt(m[4], 10);
            const y = parseInt(m[5], 10);
            const name = m[6].trim();
            parsed.push({
              id: `xrandr-${parsed.length + 1}`,
              index: parsed.length + 1,
              label: `${name} (${isPrim ? 'Primary' : 'External'})`,
              isPrimary: isPrim,
              bounds: { x, y, width: w, height: h },
              resolution: `${w}x${h}`
            });
          }
          resolve(parsed);
        });
      });
      if (xrandrDisplays.length > formatted.length) {
        formatted = xrandrDisplays;
      }
    } catch {}
  }

  cachedFallbackDisplays = formatted;
  return formatted;
}

function resolveTargetDisplay(externalIndex = 0, displayId) {
  const displays = screen.getAllDisplays();
  const primary = screen.getPrimaryDisplay();
  if (displayId && displayId !== 'auto') {
    const matched = displays.find((d) => String(d.id) === String(displayId));
    if (matched) return matched;
    const matchedFallback = cachedFallbackDisplays.find((d) => String(d.id) === String(displayId));
    if (matchedFallback) return matchedFallback;
  }
  const externalDisplays = displays.filter((d) => d.id !== primary.id);
  if (externalDisplays.length > 0) {
    return externalDisplays[externalIndex] || externalDisplays[0];
  }
  const fallbackExternals = cachedFallbackDisplays.filter((d) => !d.isPrimary);
  if (fallbackExternals.length > 0) {
    return fallbackExternals[externalIndex] || fallbackExternals[0];
  }
  return primary;
}

function positionOutputWindowOnDisplay(win, targetDisplay) {
  if (!win || win.isDestroyed() || !targetDisplay?.bounds) return;
  const b = {
    x: Math.round(targetDisplay.bounds.x || 0),
    y: Math.round(targetDisplay.bounds.y || 0),
    width: Math.max(320, Math.round(targetDisplay.bounds.width || 1920)),
    height: Math.max(240, Math.round(targetDisplay.bounds.height || 1080))
  };
  try { win.setFullScreen(false); } catch {}
  try { win.setPosition(b.x, b.y); } catch {}
  try { win.setBounds(b); } catch {}
  if (!win.isVisible()) {
    try { win.show(); } catch {}
  }
  setTimeout(() => {
    if (!win.isDestroyed()) {
      try { win.setPosition(b.x, b.y); } catch {}
      try { win.setBounds(b); } catch {}
      try { win.setFullScreen(true); } catch {}
      try { win.setAlwaysOnTop(true, 'screen-saver'); } catch {}
    }
  }, 120);
}

function createOutputDisplayWindow({ existingWin, outputType, title, bgColor, externalIndex, displayId, mirrorProgram = false }) {
  const targetDisplay = resolveTargetDisplay(externalIndex, displayId);

  if (existingWin && !existingWin.isDestroyed()) {
    // Opening an already-visible output (or toggling its content mode) must
    // not bounce it out of fullscreen. Only reposition when it is genuinely
    // on a different display or has not reached fullscreen yet.
    const currentBounds = existingWin.getBounds();
    const onTargetDisplay = screen.getDisplayMatching(currentBounds).id === targetDisplay.id;
    if (!existingWin.isFullScreen() || !onTargetDisplay) {
      positionOutputWindowOnDisplay(existingWin, targetDisplay);
    }
    existingWin.focus();
    // Both Audience and LED switch to the full shared program feed when the
    // "Show livestream to audience" mirror setting is on. The feed is the
    // whole output surface, never an overlay added to the display renderer.
    const desiredFeed = programMirrorEnabledForOutput(outputType, mirrorProgram);
    const showingFeed = existingWin.webContents.getURL().includes('feed=1');
    if (showingFeed !== desiredFeed) {
      loadAppOutputUrl(existingWin, outputType, desiredFeed ? { feed: '1' } : null);
    }
    return existingWin;
  }

  const win = new BrowserWindow({
    width: targetDisplay.bounds.width,
    height: targetDisplay.bounds.height,
    x: targetDisplay.bounds.x,
    y: targetDisplay.bounds.y,
    title,
    icon: getIconPath(),
    frame: false,
    fullscreen: false,
    fullscreenable: true,
    resizable: true,
    autoHideMenuBar: true,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.cjs'),
      nodeIntegration: false,
      contextIsolation: true,
      sandbox: true,
      webSecurity: true,
      allowRunningInsecureContent: false,
      webviewTag: true,
      // The scene canvas is composed in a window; pausing it when occluded
      // would freeze the stream.
      backgroundThrottling: false
    },
    backgroundColor: bgColor
  });

  // Remove menu bar & title bar controls completely on Windows/Linux
  win.setMenu(null);
  win.setMenuBarVisibility(false);
  if (typeof win.removeMenu === 'function') {
    win.removeMenu();
  }
  win.once('ready-to-show', () => {
    if (!win.isDestroyed()) {
      win.setMenu(null);
      positionOutputWindowOnDisplay(win, targetDisplay);
    }
  });

  loadAppOutputUrl(win, outputType, programMirrorFeedQuery(outputType, mirrorProgram));
  return win;
}

// IPC Listener to query connected physical screens & network IPs
registerHandle('get-connected-displays', async () => {
  return getConnectedDisplaysList();
});

registerHandle('get-network-ip', () => {
  return getLocalIpAddresses();
});

registerHandle('get-network-port', () => {
  return localNetworkPort;
});

registerHandle('get-pairing-info', () => getPairingInfo());

registerHandle('regenerate-pairing-tokens', () => {
  localAuth.rotate();
  return getPairingInfo();
});

registerHandle('get-obs-status', () =>
  obsService ? obsService.status() : { connected: false, state: 'unavailable', enabled: false }
);

registerHandle('obs-set-enabled', async (_event, enabled) => {
  if (!obsService) {
    return { connected: false, enabled: false, state: 'unavailable', error: 'OBS bridge is not available.' };
  }
  const status = await obsService.setEnabled(Boolean(enabled));
  // Turning the integration back on should connect when OBS is already up,
  // without making the operator press Connect as well.
  if (status.enabled) probeObsAndConnect();
  return status;
});

registerHandle('obs-connect', async (_event, options = {}) => {
  if (!obsService) return { connected: false, error: 'OBS bridge is not available.' };
  const url = typeof options.url === 'string' && options.url ? options.url : obsService.url;
  const password = typeof options.password === 'string' ? options.password : '';
  return obsService.connect({ url, password, persist: true });
});

registerHandle('obs-disconnect', async () => {
  if (!obsService) return { connected: false };
  return obsService.disconnect();
});

registerHandle('obs-sync', async (_event, data = {}) => {
  writeObsDirectFiles(data);
  if (!obsService) return { ok: true, obsConnected: false };
  try {
    const result = await obsService.push(data);
    return { ok: true, obsConnected: result.connected };
  } catch (error) {
    return { ok: false, error: error.message, obsConnected: false };
  }
});

registerHandle('get-window-status', () => ({
  audience: !!(audienceWindow && !audienceWindow.isDestroyed()),
  stage: !!(stageWindow && !stageWindow.isDestroyed()),
  led: !!(ledWindow && !ledWindow.isDestroyed()),
  multiview: !!(multiviewWindow && !multiviewWindow.isDestroyed())
}));

/**
 * Keep the display awake while a stream is on air.  When the display sleeps,
 * locks or the machine suspends during a service, the renderer's frame pump
 * stops and the receiver (YouTube and friends) is left with almost no video.
 */
let streamPowerSaveId = null;
function updateStreamPowerSave(active) {
  if (active && streamPowerSaveId === null) {
    try {
      streamPowerSaveId = powerSaveBlocker.start('prevent-display-sleep');
    } catch (error) {
      console.error(`[power] could not prevent display sleep: ${error.message}`);
      streamPowerSaveId = null;
    }
  } else if (!active && streamPowerSaveId !== null) {
    try {
      if (powerSaveBlocker.isStarted(streamPowerSaveId)) powerSaveBlocker.stop(streamPowerSaveId);
    } catch {
      /* blocker already released */
    }
    streamPowerSaveId = null;
  }
}

// Kept for IPC compatibility only.  The renderer-maintained flag is advisory;
// the session registry (which owns real encoder processes) is the source of
// truth for close guards, power saving and shutdown.
registerOn('streaming-state', () => {});

// Relay broadcast payloads across all open Electron windows + SSE network clients
registerOn('broadcast-payload', (event, payload) => {
  broadcastToSseClients(payload);
  const allWindows = [mainWindow, audienceWindow, stageWindow, ledWindow, multiviewWindow];
  for (const win of allWindows) {
    if (win && !win.isDestroyed() && win.webContents !== event.sender) {
      win.webContents.send('broadcast-payload', payload);
    }
  }
});

// IPC Listeners to launch or close secondary & tertiary display windows
registerOn('open-audience-window', (_event, opts) => {
  audienceWindow = createOutputDisplayWindow({
    existingWin: audienceWindow,
    outputType: 'audience',
    title: 'Live Psalms — Audience Presentation Output',
    bgColor: '#000000',
    externalIndex: 0,
    displayId: opts?.displayId,
    mirrorProgram: Boolean(opts?.mirrorProgram)
  });
  audienceWindow.once('closed', () => { audienceWindow = null; });
});

registerOn('close-audience-window', () => {
  if (audienceWindow && !audienceWindow.isDestroyed()) {
    audienceWindow.close();
  }
  audienceWindow = null;
});

registerOn('open-stage-window', (_event, opts) => {
  stageWindow = createOutputDisplayWindow({
    existingWin: stageWindow,
    outputType: 'stage',
    title: 'Live Psalms — Stage Confidence Monitor',
    bgColor: '#070b12',
    externalIndex: 1,
    displayId: opts?.displayId
  });
  stageWindow.once('closed', () => { stageWindow = null; });
});

registerOn('close-stage-window', () => {
  if (stageWindow && !stageWindow.isDestroyed()) {
    stageWindow.close();
  }
  stageWindow = null;
});

registerOn('open-led-window', (_event, opts) => {
  ledWindow = createOutputDisplayWindow({
    existingWin: ledWindow,
    outputType: 'led',
    title: 'Live Psalms — LED Wall & Motion Display Output',
    bgColor: '#000000',
    externalIndex: 2,
    displayId: opts?.displayId,
    mirrorProgram: Boolean(opts?.mirrorProgram)
  });
  ledWindow.once('closed', () => { ledWindow = null; });
});

registerOn('open-multiview-window', (_event, opts) => {
  multiviewWindow = createOutputDisplayWindow({
    existingWin: multiviewWindow,
    outputType: 'multiview',
    title: 'Live Psalms — Multiview',
    bgColor: '#070a11',
    externalIndex: 3,
    displayId: opts?.displayId
  });
  multiviewWindow.once('closed', () => { multiviewWindow = null; });
});

registerOn('close-multiview-window', () => {
  if (multiviewWindow && !multiviewWindow.isDestroyed()) multiviewWindow.close();
  multiviewWindow = null;
});

registerOn('move-output-window', (_event, { outputType, displayId }) => {
  const winMap = { audience: audienceWindow, stage: stageWindow, led: ledWindow, multiview: multiviewWindow };
  const extIdxMap = { audience: 0, stage: 1, led: 2, multiview: 3 };
  const win = winMap[outputType];
  if (win && !win.isDestroyed()) {
    const targetDisplay = resolveTargetDisplay(extIdxMap[outputType] ?? 0, displayId);
    positionOutputWindowOnDisplay(win, targetDisplay);
  }
});

registerOn('close-led-window', () => {
  if (ledWindow && !ledWindow.isDestroyed()) {
    ledWindow.close();
  }
  ledWindow = null;
});

// Direct OBS File Feed IPC Handlers
registerHandle('get-obs-output-dir', () => {
  const dir = getObsOutputDir();
  if (!fs.existsSync(dir)) {
    try { fs.mkdirSync(dir, { recursive: true }); } catch (e) {}
  }
  return dir;
});

registerOn('write-obs-files', (_event, data) => {
  writeObsDirectFiles(data);
});

// ---------------------------------------------------------------- ffmpeg
// Resolution is deliberately defensive: a packaged app inherits the PATH that
// Explorer had when it launched, so an ffmpeg installed afterwards is often
// invisible to a bare `execFile('ffmpeg')`. Probe PATH, then the usual install
// folders, then a path the operator picked once.

const ffmpegStorePath = () => path.join(app.getPath('userData'), 'ffmpeg-path.json');

function readStoredFfmpegPath() {
  try {
    const parsed = JSON.parse(fs.readFileSync(ffmpegStorePath(), 'utf8'));
    return typeof parsed?.path === 'string' && parsed.path ? parsed.path : null;
  } catch {
    return null;
  }
}

function storeFfmpegPath(binaryPath) {
  try {
    fs.writeFileSync(ffmpegStorePath(), JSON.stringify({ path: binaryPath }, null, 2), 'utf8');
    return true;
  } catch {
    return false;
  }
}

function findFfmpegInTree(root, depth) {
  if (!root || depth < 0) return null;
  let entries = [];
  try {
    entries = fs.readdirSync(root, { withFileTypes: true });
  } catch {
    return null;
  }
  for (const entry of entries) {
    if (entry.isFile() && /^ffmpeg(\.exe)?$/i.test(entry.name)) {
      return path.join(root, entry.name);
    }
  }
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const found = findFfmpegInTree(path.join(root, entry.name), depth - 1);
    if (found) return found;
  }
  return null;
}

function findFfmpegOnPath() {
  // Scanning PATH is a handful of stat() calls; spawning `where`/`which` used
  // to block the main process for up to five seconds (and froze every window).
  const names = process.platform === 'win32' ? ['ffmpeg.exe', 'ffmpeg'] : ['ffmpeg'];
  for (const dir of String(process.env.PATH || '').split(path.delimiter)) {
    if (!dir) continue;
    for (const name of names) {
      const candidate = path.join(dir, name);
      try {
        if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) return candidate;
      } catch {
        /* unreadable PATH entry */
      }
    }
  }
  return null;
}

function ffmpegCandidates() {
  const candidates = [];
  const add = value => {
    if (value && !candidates.includes(value)) candidates.push(value);
  };

  if (process.env.FFMPEG_PATH) add(process.env.FFMPEG_PATH);
  add(readStoredFfmpegPath());
  add(findFfmpegOnPath());

  if (process.platform === 'win32') {
    const local = process.env.LOCALAPPDATA;
    const programFiles = process.env.ProgramFiles;
    const programFilesX86 = process.env['ProgramFiles(x86)'];

    if (local) {
      add(path.join(local, 'Microsoft', 'WinGet', 'Links', 'ffmpeg.exe'));
      const packages = path.join(local, 'Microsoft', 'WinGet', 'Packages');
      try {
        for (const dir of fs.readdirSync(packages)) {
          if (/ffmpeg/i.test(dir)) add(findFfmpegInTree(path.join(packages, dir), 4));
        }
      } catch {
        /* no winget packages */
      }
      add(path.join(local, 'Microsoft', 'WindowsApps', 'ffmpeg.exe'));
    }

    add('C:\\ffmpeg\\bin\\ffmpeg.exe');
    if (programFiles) add(path.join(programFiles, 'ffmpeg', 'bin', 'ffmpeg.exe'));
    if (programFilesX86) add(path.join(programFilesX86, 'ffmpeg', 'bin', 'ffmpeg.exe'));
    add('C:\\ProgramData\\chocolatey\\bin\\ffmpeg.exe');
    if (process.env.USERPROFILE) add(path.join(process.env.USERPROFILE, 'scoop', 'shims', 'ffmpeg.exe'));
  } else {
    add('/opt/homebrew/bin/ffmpeg');
    add('/usr/local/bin/ffmpeg');
    add('/usr/bin/ffmpeg');
  }

  return candidates;
}

let ffmpegBinary = null;

function resolveFfmpegBinary(force = false) {
  if (!force && ffmpegBinary && fs.existsSync(ffmpegBinary)) return ffmpegBinary;
  for (const candidate of ffmpegCandidates()) {
    if (candidate && fs.existsSync(candidate)) {
      ffmpegBinary = candidate;
      return candidate;
    }
  }
  ffmpegBinary = null;
  return null;
}

function probeFfmpeg() {
  const binary = resolveFfmpegBinary(true);
  if (!binary) {
    return Promise.resolve({
      available: false,
      path: null,
      version: null,
      error: 'ffmpeg was not found on PATH or in the usual install folders.'
    });
  }
  return new Promise(resolve => {
    execFile(binary, ['-version'], { timeout: 8000, windowsHide: true }, (error, stdout) => {
      if (error) {
        resolve({ available: false, path: binary, version: null, error: error.message });
        return;
      }
      const firstLine = String(stdout || '').split(/\r?\n/).find(Boolean) || '';
      resolve({ available: true, path: binary, version: firstLine.trim(), error: null });
    });
  });
}

registerHandle('check-ffmpeg', () => probeFfmpeg());

// Lets the operator point at ffmpeg.exe once, which also fixes a stale PATH.
  // Scene sources: enumerate screens and windows for display/window capture.
  registerHandle('get-desktop-sources', async (_event, kind) => {
    try {
      const isWayland =
        process.platform === 'linux' &&
        (process.env.XDG_SESSION_TYPE === 'wayland' || Boolean(process.env.WAYLAND_DISPLAY));
      if (isWayland) {
        // Avoid Electron 32 PipeWire ScreenCastPortal SIGSEGV on Wayland when thumbnailing sources;
        // use the safe system picker via getDisplayMedia() instead.
        return [
          {
            id: 'wayland-picker',
            name: kind === 'window' ? 'Choose Window (Wayland System Picker)' : 'Choose Screen (Wayland System Picker)',
            type: kind === 'window' ? 'window' : 'screen',
            thumbnail: ''
          }
        ];
      }
      const { desktopCapturer } = require('electron');
      const types = kind === 'window' ? ['window'] : kind === 'screen' ? ['screen'] : ['screen', 'window'];
      const sources = await desktopCapturer.getSources({
        types,
        thumbnailSize: { width: 240, height: 135 },
        fetchWindowIcons: true
      });
      return sources.map(source => ({
        id: source.id,
        name: source.name,
        type: source.id.startsWith('screen') ? 'screen' : 'window',
        thumbnail: source.thumbnail && !source.thumbnail.isEmpty() ? source.thumbnail.toDataURL() : ''
      }));
    } catch (error) {
      return { error: error instanceof Error ? error.message : String(error) };
    }
  });
registerHandle('test-stream-target', async (_event, { url }) => {
  const ffmpegPath = resolveFfmpegBinary();
  if (!ffmpegPath) return { ok: false, error: 'ffmpeg was not found.' };
  if (!url || typeof url !== 'string') return { ok: false, error: 'No stream URL.' };
  return new Promise((resolve) => {
    const args = [
      '-hide_banner', '-loglevel', 'warning',
      '-f', 'lavfi', '-i', 'testsrc=size=320x180:rate=10',
      '-t', '2', '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p',
      '-f', 'flv', url
    ];
    const child = spawn(ffmpegPath, args, { windowsHide: true });
    let output = '';
    const timer = setTimeout(() => {
      try { child.kill(); } catch {}
    }, 12000);
    child.stderr.on('data', (chunk) => { output += chunk.toString(); });
    child.on('close', (code) => {
      clearTimeout(timer);
      const lines = output.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
      resolve({ ok: code === 0, code, error: lines.slice(-4).join(' ') });
    });
  });
});
registerHandle('browse-lut', async () => {
  const result = await dialog.showOpenDialog({
    title: 'Choose a 3D LUT',
    properties: ['openFile'],
    filters: [{ name: '3D LUT', extensions: ['cube', '3dl', 'dat'] }]
  });
  if (result.canceled || result.filePaths.length === 0) return null;
  return result.filePaths[0];
});
registerHandle('browse-ffmpeg', async () => {
  const options = {
    title: 'Locate ffmpeg',
    properties: ['openFile'],
    filters:
      process.platform === 'win32'
        ? [{ name: 'Executable', extensions: ['exe'] }]
        : [{ name: 'All files', extensions: ['*'] }]
  };
  const target = mainWindow && !mainWindow.isDestroyed() ? mainWindow : null;
  const result = target ? await dialog.showOpenDialog(target, options) : await dialog.showOpenDialog(options);
  if (result.canceled || !result.filePaths?.length) return { canceled: true };

  const chosen = result.filePaths[0];
  if (!/^ffmpeg(\.exe)?$/i.test(path.basename(chosen))) {
    return {
      canceled: false,
      available: false,
      path: chosen,
      version: null,
      error: 'Choose the ffmpeg executable itself, not another file.'
    };
  }

  storeFfmpegPath(chosen);
  ffmpegBinary = chosen;
  return { canceled: false, ...(await probeFfmpeg()) };
});

function sendStreamEvent(channel, payload) {
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send(channel, payload);
  }
}

/** Parses ffmpeg's progress lines and reports encoder telemetry to the UI. */
function attachStreamLogging(session, process) {
  if (!process) return () => ({});

  // Writes race with the encoder shutting down; an unhandled stream error here
  // surfaces as an uncaught exception in the main process.
  if (process.stdin) process.stdin.on('error', () => {});
  process.on('error', () => {});

  session.emit('stream-state', { state: 'connecting' });

  let announcedLive = false;
  let lastErrorLine = '';
  let publishAttempted = false;
  const applyProgress = (line) => {
    const frame = line.match(/frame=\s*(\d+)/);
    const fpsMatch = line.match(/fps=\s*([\d.]+)/);
    const bitrate = line.match(/bitrate=\s*([\d.]+)\s*kbits\/s/);
    const dropped = line.match(/drop=\s*(\d+)/);
    const speed = line.match(/speed=\s*([\d.]+)x/);
    const time = line.match(/time=\s*(\d+):(\d+):(\d+(?:\.\d+)?)/);
    const size = line.match(/size=\s*(\d+)(?:\.(\d+))?\s*([kKmM]?)i?B/);

    const stats = {};
    if (frame) stats.frames = Number(frame[1]);
    if (fpsMatch) stats.fps = Math.round(Number(fpsMatch[1]) * 10) / 10;
    if (bitrate) stats.bitrateKbps = Math.round(Number(bitrate[1]) * 10) / 10;
    if (dropped) stats.dropped = Number(dropped[1]);
    if (speed) stats.speed = Number(speed[1]);
    if (time) stats.timeSeconds = Number(time[1]) * 3600 + Number(time[2]) * 60 + Number(time[3]);
    if (size) {
      const unit = (size[3] || '').toLowerCase();
      const value = Number(`${size[1]}.${size[2] || 0}`);
      stats.sizeKb = Math.round(unit === 'm' ? value * 1024 : value);
    }
    if (Object.keys(stats).length === 0) return false;

    if (!announcedLive) {
      announcedLive = true;
      session.emit('stream-state', { state: 'live' });
    }
    session.emit('stream-stats', stats);
    return true;
  };

  let progressBuffer = '';
  process.stderr.on('data', (chunk) => {
    progressBuffer += chunk.toString();
    const lines = progressBuffer.split(/\r?\n|\r/);
    progressBuffer = lines.pop() || '';
    for (const line of lines) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      if (/Sending publish command/i.test(trimmed)) publishAttempted = true;
      if (/error|failed|refused|denied|handshake|unreachable|timed out|end of file/i.test(trimmed)) {
        lastErrorLine = trimmed;
      }
      // ffmpeg repeats a progress frame twice a second; keep it out of the log.
      if (!applyProgress(trimmed)) session.emit('stream-log', trimmed);
    }
  });

  // The session registry emits the terminal stream-state/stream-ended pair
  // after the process has actually closed.  This callback only supplies the
  // error text for that terminal transition.
  return (code) => {
    const failed = !session.stopReason && code !== 0;
    if (!failed) return {};
    return {
      error: publishAttempted
        ? 'The server rejected the stream. Check the stream key and that live streaming is enabled for this account.'
        : lastErrorLine || `ffmpeg exited with code ${code}`
    };
  };
}

/**
 * Media chunks arrive through bounded transports.  The invoke path returns an
 * acknowledgement so the renderer can pause its encoder queue and wait for
 * Node 'drain'; the legacy send path is kept for older renderer bundles but
 * shares the same bounded transport and fatal-overflow behaviour.
 */
registerHandle('stream-data', (event, chunk) =>
  writeMediaFromIpc('stream', 'stream', 'bytes', event, chunk)
);
registerOn('stream-data', (event, chunk) => {
  void writeMediaFromIpc('stream', 'stream', 'bytes', event, chunk).catch(() => {});
});

/** WebCodecs engine: encoded H.264 access units and AAC ADTS packets. */
registerHandle('stream-video-chunk', (event, bytes, isKey, timing) =>
  writeMediaFromIpc('stream', 'video', 'video', event, bytes, isKey, timing)
);
registerOn('stream-video-chunk', (event, bytes, isKey, timing) => {
  void writeMediaFromIpc('stream', 'video', 'video', event, bytes, isKey, timing).catch(() => {});
});

registerHandle('stream-audio-chunk', (event, bytes, timing) =>
  writeMediaFromIpc('stream', 'audio', 'audio', event, bytes, false, timing)
);
registerOn('stream-audio-chunk', (event, bytes, timing) => {
  void writeMediaFromIpc('stream', 'audio', 'audio', event, bytes, false, timing).catch(() => {});
});

// Screen region that the live stream should show: the display the audience
// window occupies, in physical pixels (gdigrab/x11grab ignore DPI scaling).
function getStreamCaptureRegion() {
  if (!audienceWindow || audienceWindow.isDestroyed()) return null;
  const display = screen.getDisplayMatching(audienceWindow.getBounds());
  if (!display) return null;
  const scale = display.scaleFactor || 1;
  const even = (value) => (value % 2 === 0 ? value : value - 1);
  const width = even(Math.round(display.bounds.width * scale));
  const height = even(Math.round(display.bounds.height * scale));
  if (width < 16 || height < 16) return null;
  return {
    x: Math.round(display.bounds.x * scale),
    y: Math.round(display.bounds.y * scale),
    width,
    height
  };
}

// A hardware encoder can be listed by ffmpeg yet fail to initialise when the
// machine has no matching GPU, so prove it works with a tiny encode first.
// The probe is asynchronous: running it synchronously blocked the main process
// (and therefore every window) for up to 15 seconds per candidate.
const encoderProbeCache = new Map();

function encoderUsable(ffmpegPath, encoder) {
  if (!encoder || encoder === 'libx264') return Promise.resolve(true);
  const key = `${ffmpegPath}|${encoder}`;
  const cached = encoderProbeCache.get(key);
  if (cached && Date.now() - cached.at < 5 * 60_000) return Promise.resolve(cached.usable);

  return new Promise((resolve) => {
    let settled = false;
    const finish = (usable) => {
      if (settled) return;
      settled = true;
      encoderProbeCache.set(key, { usable, at: Date.now() });
      resolve(usable);
    };
    try {
      const child = execFile(
        ffmpegPath,
        ['-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=320x240:r=10',
          '-t', '0.3', '-c:v', encoder, '-f', 'null', '-'],
        { timeout: 8000, windowsHide: true },
        (error) => finish(!error)
      );
      child.on('error', () => finish(false));
    } catch {
      finish(false);
    }
  });
}

function attachNativeEngineLogging(session, proc) {
  if (!proc) return () => ({});
  if (proc.stdin) proc.stdin.on('error', () => {});
  proc.on('error', () => {});

  let outBuf = '';
  if (proc.stdout) {
    proc.stdout.on('data', (chunk) => {
      outBuf += chunk.toString();
      const lines = outBuf.split(/\r?\n/);
      outBuf = lines.pop() || '';
      for (const line of lines) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        try {
          const evt = JSON.parse(trimmed);
          if (evt.event === 'config') {
            broadcastDiagnostics.observeConfig(session, {
              codec: evt.encoder,
              engine: evt.engine
            });
          } else if (evt.event === 'state') {
            if (evt.pid) session.trackChildGroup(evt.pid);
            session.emit('stream-state', { state: evt.state, error: evt.error, engine: evt.engine });
          } else if (evt.event === 'stats') {
            session.emit('stream-stats', {
              frames: evt.frames,
              fps: evt.fps,
              bitrateKbps: evt.bitrateKbps,
              dropped: evt.dropped,
              speed: evt.speed,
              timeSeconds: evt.timeSeconds
            });
          } else if (evt.event === 'log' && evt.message) {
            session.emit('stream-log', `[C Engine] ${evt.message}`);
          }
        } catch {
          session.emit('stream-log', trimmed);
        }
      }
    });
  }

  return (code) => {
    const failed = !session.stopReason && code !== 0;
    return failed ? { error: `Native C broadcast engine exited with code ${code}` } : {};
  };
}

/**
 * Attach the spawned encoder to its session before any renderer chunk can
 * arrive.  Logging is installed only for a still-open session; a process that
 * finishes spawning after cancellation is killed by attachProcess itself.
 */
function adoptEncoderProcess(session, proc, attachLogging) {
  let onClose = null;
  const attached = session.attachProcess(proc, {
    onClose: (code, signal) => (onClose ? onClose(code, signal) : {})
  });
  if (!attached) return false;
  onClose = attachLogging(session, proc);
  return true;
}

const MEDIA_TRANSPORT_LIMITS = {
  streamBytes: 8 * 1024 * 1024,
  recordingBytes: 16 * 1024 * 1024,
  videoBytes: 4 * 1024 * 1024,
  audioBytes: 512 * 1024,
  webcodecsTsBytes: 8 * 1024 * 1024,
  webcodecsReadyTimeoutMs: 10000
};

function mediaTransportFatalHandler(session, kind) {
  return (error) => {
    if (!session || session.finalized) return;
    const message = error && error.message ? error.message : String(error);
    console.error(`[${kind}] media transport failed: ${message}`);
    if (kind === 'stream') session.emit('stream-log', `❌ Media transport error: ${message}`);
    void broadcastSessions
      .stopSession(kind, {
        ownerId: session.ownerId,
        reason: 'media-transport-error',
        error: message,
        flush: false
      })
      .catch(() => {});
  };
}

function attachStdinTransport(session, proc, kind) {
  if (!proc || !proc.stdin) return null;
  const recording = kind === 'recording';
  const key = recording ? 'recording' : 'stream';
  const transport = new MediaTransport({
    label: recording ? 'recording WebM' : 'stream WebM',
    mode: 'bytes',
    maxQueuedBytes: recording
      ? MEDIA_TRANSPORT_LIMITS.recordingBytes
      : MEDIA_TRANSPORT_LIMITS.streamBytes,
    maxQueuedPackets: 4096,
    endSinkOnShutdown: false,
    sink: proc.stdin,
    onFatal: mediaTransportFatalHandler(session, kind),
    onInfo: (message) => {
      if (kind === 'stream') session.emit('stream-log', message);
      else console.warn(`[recording] ${message}`);
    }
  });
  if (!session.media) session.media = {};
  session.media[key] = transport;
  session.trackFlushable(transport);
  return transport;
}

/**
 * WebCodecs uses one timestamped MPEG-TS input on FFmpeg's stdin instead of
 * the old pair of raw H.264/AAC TCP sockets.  The transport tracks outstanding
 * writes with the same bounded backpressure used by the WebM relay paths.
 */
function attachWebCodecsStreamTransport(session, proc) {
  if (!proc || !proc.stdin) return null;
  const transport = new MediaTransport({
    label: 'WebCodecs MPEG-TS',
    mode: 'bytes',
    maxQueuedBytes: MEDIA_TRANSPORT_LIMITS.webcodecsTsBytes,
    maxQueuedPackets: 4096,
    endSinkOnShutdown: false,
    sink: proc.stdin,
    onFatal: mediaTransportFatalHandler(session, 'stream'),
    onInfo: (message) => session.emit('stream-log', message)
  });
  if (!session.media) session.media = {};
  session.media.webcodecs = transport;
  session.trackFlushable(transport);
  return transport;
}

async function writeMediaFromIpc(kind, transportKey, mode, event, chunk, key = false, timing = null) {
  const session = broadcastSessions.getActiveSession(kind, event.sender.id);
  if (!session || !session.acceptsMediaFrom(event.sender.id)) {
    throw new MediaTransportError(`No active ${kind} accepts media from this renderer.`, 'no-session');
  }
  if (
    kind === 'stream' &&
    session.webcodecsInput &&
    (transportKey === 'video' || transportKey === 'audio')
  ) {
    const payload = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    return transportKey === 'video'
      ? session.webcodecsInput.writeVideo(payload, { key: Boolean(key), timing })
      : session.webcodecsInput.writeAudio(payload, { timing });
  }
  const transport = session.media && session.media[transportKey];
  if (!transport) {
    throw new MediaTransportError(`${kind} ${mode} transport is not ready.`, 'not-ready');
  }
  if (!transport.ready) {
    await transport.waitForReady(MEDIA_TRANSPORT_LIMITS.webcodecsReadyTimeoutMs);
  }
  return transport.write(chunk, mode === 'video' ? { key: Boolean(key) } : {});
}

registerHandle('start-stream', async (event, params = {}) => {
  return broadcastSessions.startSession('stream', event.sender.id, (session) =>
    initializeStream(session, params || {})
  );
});

async function initializeStream(session, {
  rtmpUrl,
  resolution = '1920x1080',
  fps = 30,
  bitrate = 4500,
  audio = {},
  mode,
  lut = '',
  encoder = 'libx264',
  codec = 'vp8',
  reencode = false,
  hardwareEncoder = 'auto',
  useMediaPipe = false,
  hasVideo = true,
  hasAudio = true
}) {
  // Validate before touching a process so an impossible request is reported
  // instead of being silently clamped to different settings.
  const normalized = normalizeStreamSettings({ resolution, fps, bitrate });
  if (!normalized.ok) {
    return { success: false, error: normalized.error };
  }
  resolution = normalized.settings.resolution;
  fps = normalized.settings.fps;
  bitrate = normalized.settings.bitrateKbps;

  try {
    const nativeBin = getNativeEnginePath();
    const ffmpegPath = resolveFfmpegBinary();

    // Route Native C mode or Scene/Broadcast Studio media pipe through native/live_psalms_engine.c when available
    if ((mode === 'native-c' || mode === 'scene' || (!mode && useMediaPipe)) && nativeBin && ffmpegPath) {
      const delayMs = audio && typeof audio.delayMs === 'number' ? Math.max(0, Math.min(5000, Math.round(audio.delayMs))) : 0;
      const copyVideo = mode === 'scene' && String(codec).toLowerCase() === 'h264' && (!lut || !String(lut).trim()) && !reencode;
      const targetEnc = mode === 'native-c' || reencode ? (hardwareEncoder || encoder || 'libx264') : 'libx264';
      const cArgs = [
        '--stream-scene',
        ffmpegPath,
        rtmpUrl,
        String(resolution),
        String(fps),
        String(bitrate),
        String(targetEnc),
        copyVideo ? '1' : '0',
        String(delayMs),
        typeof lut === 'string' ? lut.trim() : ''
      ];
      session.initToken.throwIfCancelled();
      // The native supervisor gives FFmpeg its own 8 s shutdown window, so let
      // it drain before escalating; SIGKILL also targets the tracked child group.
      // Native supervisor limits: drain 8 s + exit 8 s + SIGINT 2.5 s +
      // SIGKILL 2 s (+ final reap 2 s).  Keep Electron's windows above those
      // so it never escalates while the engine is still finalising FFmpeg.
      session.setShutdownTiming({ eofGraceMs: 25000, termGraceMs: 25000, killGraceMs: 3000 });
      const proc = spawn(nativeBin, cArgs, { windowsHide: true });
      if (!adoptEncoderProcess(session, proc, attachNativeEngineLogging)) {
        throw new CancellationError(session.initToken.reason || 'Stream start was cancelled.');
      }
      session.initToken.throwIfCancelled();
      attachStdinTransport(session, proc, 'stream');
      return { success: true, engine: 'live_psalms_engine.c' };
    }

    if (!mode) {
      if (!ffmpegPath) {
        return { success: false, error: 'ffmpeg was not found. Use Locate ffmpeg in stream setup.' };
      }
        const [w, h] = resolution.split('x').map(Number);
        const vfScale = scaleFilter(w, h, fps);

        let args;
        if (useMediaPipe) {
          args = [
            '-fflags', '+genpts',
            '-i', 'pipe:0',
            ...(hasVideo ? [] : ['-f', 'lavfi', '-i', `color=c=black:s=${resolution}:r=${fps}`]),
            ...(hasAudio ? [] : ['-f', 'lavfi', '-i', 'anullsrc=channel_layout=stereo:sample_rate=48000']),
            '-c:v', 'libx264',
            '-preset', 'veryfast',
            '-tune', 'zerolatency',
            '-profile:v', 'high',
            '-level', '4.1',
            '-b:v', `${bitrate}k`,
            '-maxrate', `${bitrate}k`,
            '-bufsize', `${bitrate * 2}k`,
            '-pix_fmt', 'yuv420p',
            '-vf', vfScale,
            '-g', String(fps * 2),
            '-keyint_min', String(fps * 2),
            '-c:a', 'aac',
            '-b:a', '192k',
            '-ar', '48000',
            '-ac', '2',
            '-f', 'flv',
            rtmpUrl
          ];
        } else {
          args = [
            '-re',
            '-f', 'lavfi',
            '-i', `color=c=black:s=${resolution}:r=${fps}`,
            '-f', 'lavfi',
            '-i', 'anullsrc=channel_layout=stereo:sample_rate=48000',
            '-c:v', 'libx264',
            '-preset', 'veryfast',
            '-tune', 'zerolatency',
            '-b:v', `${bitrate}k`,
            '-maxrate', `${bitrate}k`,
            '-bufsize', `${bitrate * 2}k`,
            '-pix_fmt', 'yuv420p',
            '-g', String(fps * 2),
            '-c:a', 'aac',
            '-b:a', '192k',
            '-ar', '48000',
            '-ac', '2',
            '-f', 'flv',
            rtmpUrl
          ];
        }

        session.initToken.throwIfCancelled();
        const proc = spawn(ffmpegPath, args, { windowsHide: true });
        if (!adoptEncoderProcess(session, proc, attachStreamLogging)) {
          throw new CancellationError(session.initToken.reason || 'Stream start was cancelled.');
        }
        session.initToken.throwIfCancelled();
        if (useMediaPipe) attachStdinTransport(session, proc, 'stream');
      return { success: true };
    }

    if (mode === 'webcodecs') {
      if (!ffmpegPath) {
        return { success: false, error: 'ffmpeg was not found. Use Locate ffmpeg in stream setup.' };
      }
      broadcastDiagnostics.observeConfig(session, { engine: 'webcodecs' });
      const hasAudio = Boolean(audio && audio.hasAudio);
      const audioDelayMs =
        audio && typeof audio.delayMs === 'number'
          ? Math.max(0, Math.min(5000, Math.round(audio.delayMs)))
          : 0;
      // WebCodecs chunks arrive through IPC with their own presentation
      // timestamps.  They are muxed into one MPEG-TS input (see
      // webcodecs-input.cjs), so FFmpeg does not need to invent timestamps
      // from packet arrival (`-use_wallclock_as_timestamps`) or frame count.
      // The renderer's H.264 output is copied as encoded by the encoder the
      // bitrate setting actually configured; audio is re-encoded through the
      // same `aresample=async=1` path used by the other engines.  That filter
      // absorbs audio-clock drift/discontinuities and changes the sample count
      // to match the timestamped input; `adelay` applies the configured A/V
      // offset once, in the muxer.
      const wcArgs = webcodecsFfmpegArgs({ hasAudio, audioDelayMs, rtmpUrl });
      session.initToken.throwIfCancelled();
      const proc = spawn(ffmpegPath, wcArgs, { windowsHide: true });
      if (!adoptEncoderProcess(session, proc, attachStreamLogging)) {
        throw new CancellationError(session.initToken.reason || 'Stream start was cancelled.');
      }
      const outputTransport = attachWebCodecsStreamTransport(session, proc);
      if (!outputTransport) {
        throw new Error('FFmpeg did not provide a stdin pipe for WebCodecs input.');
      }
      session.webcodecsInput = new WebCodecsInput({
        hasAudio,
        fps,
        transport: outputTransport,
        onInfo: (message) => session.emit('stream-log', message)
      });
      session.webcodecs = {
        ...session.webcodecs,
        mode: 'mpegts',
        server: null,
        audioServer: null,
        videoRes: null,
        audioRes: null,
        port: null
      };
      session.initToken.throwIfCancelled();
      return { success: true, mode: 'mpegts' };
    }
    // Audio input: a real capture device when one is configured, otherwise silence.
    const audioInputArgs = [];
    let audioFilter = null;
    const useDevice = audio && audio.source === 'device' && audio.device;
    if (useDevice) {
      if (process.platform === 'win32') {
        audioInputArgs.push('-f', 'dshow', '-i', `audio=${audio.device}`);
      } else if (process.platform === 'linux') {
        audioInputArgs.push('-f', 'pulse', '-i', String(audio.device));
      } else {
        audioInputArgs.push('-f', 'avfoundation', '-i', `:${audio.device}`);
      }
      const gain = typeof audio.gain === 'number' ? Math.max(0, Math.min(2, audio.gain)) : 1;
      audioFilter = audio.muted ? 'volume=0' : `volume=${gain}`;
    } else {
      audioInputArgs.push('-f', 'lavfi', '-i', 'anullsrc=channel_layout=stereo:sample_rate=48000');
    }

    if (mode === 'scene' || mode === 'native-c') {
      if (!ffmpegPath) {
        return { success: false, error: 'ffmpeg was not found. Use Locate ffmpeg in stream setup.' };
      }
      // Optional creative LUT, applied on the encode path.
      const lutArgs = [];
      if (typeof lut === 'string' && lut.trim()) {
        const normalizedLut = lut.trim().replace(/\\/g, '/').replace(/:/g, '\\:').replace(/'/g, "\\'");
        lutArgs.push('-vf', `lut3d=file='${normalizedLut}'`);
      }

      const delayMs = audio && typeof audio.delayMs === 'number' ? Math.max(0, Math.min(5000, Math.round(audio.delayMs))) : 0;
      // Always re-time: a device drop must not push the AAC timeline backwards
      // into the muxer (see audioFilter in encoder-config.cjs).
      const audioArgs = audioFilterArgs(delayMs);
      // Pick the fastest encoder that actually initialises: hardware keeps the
      // CPU free and still honours CBR, which is what OBS relies on.
      const hardwareCandidates = ['h264_nvenc', 'h264_qsv', 'h264_amf', 'h264_vaapi'];
      let effectiveEncoder = 'libx264';
      if (String(hardwareEncoder) !== 'auto') {
        if (await raceWithCancellation(encoderUsable(ffmpegPath, hardwareEncoder), session.initToken)) {
          effectiveEncoder = hardwareEncoder;
        }
      } else {
        for (const candidate of hardwareCandidates) {
          if (await raceWithCancellation(encoderUsable(ffmpegPath, candidate), session.initToken)) {
            effectiveEncoder = candidate;
            break;
          }
        }
      }
      if (reencode && effectiveEncoder === 'libx264' && String(hardwareEncoder) !== 'auto') {
        session.emit('stream-log', `${hardwareEncoder} could not start; using x264.`);
      }

      // A LUT needs a filter pass, so it cannot ride on a copied stream.
      const copyVideo = String(codec).toLowerCase() === 'h264' && lutArgs.length === 0 && !reencode;
      broadcastDiagnostics.observeConfig(session, {
        codec: copyVideo ? 'h264' : effectiveEncoder,
        audioCodec: 'aac',
        engine: 'ffmpeg'
      });
      const buildSceneArgs = (encoderName) => [
        '-f', 'webm',
        '-fflags', '+genpts',
        '-i', 'pipe:0',
        ...(copyVideo ? [] : ['-fps_mode', 'cfr', '-avoid_negative_ts', 'make_zero']),
        ...lutArgs,
        ...(copyVideo ? ['-c:v', 'copy'] : videoCodecArgs(encoderName, bitrate, fps)),
        ...audioArgs,
        '-c:a', 'aac',
        '-b:a', '160k',
        '-ar', '48000',
        '-ac', '2',
        ...muxerArgs(delayMs),
        '-y',
        '-rtmp_buffer', '3000',
        '-rtmp_live', 'live',
        '-f', 'flv',
        rtmpUrl
      ];

      // A retry would start ffmpeg mid-stream, after the WebM header has already
      // gone to the failed process, so the encoder must be right before launch.
      session.emit('stream-log', 'Video encoder: ' + effectiveEncoder + (copyVideo ? ' (copy)' : ' (CBR)'));
      session.initToken.throwIfCancelled();
      const proc = spawn(ffmpegPath, buildSceneArgs(effectiveEncoder), { windowsHide: true });
      if (!adoptEncoderProcess(session, proc, attachStreamLogging)) {
        throw new CancellationError(session.initToken.reason || 'Stream start was cancelled.');
      }
      session.initToken.throwIfCancelled();
      attachStdinTransport(session, proc, 'stream');
      return { success: true };
    }

    const capture = getStreamCaptureRegion();
    if (!capture) {
      return {
        success: false,
        error: 'Open the audience output window first; the stream captures that display.'
      };
    }

    const [targetWidth, targetHeight] = resolution.split('x').map((value) => Number(value) || 0);

    const screenInputArgs = [];
    if (process.platform === 'win32') {
      screenInputArgs.push(
        '-f', 'gdigrab',
        '-framerate', String(fps),
        '-draw_mouse', '0',
        '-offset_x', String(capture.x),
        '-offset_y', String(capture.y),
        '-video_size', `${capture.width}x${capture.height}`,
        '-i', 'desktop'
      );
    } else if (process.platform === 'linux') {
      screenInputArgs.push(
        '-f', 'x11grab',
        '-framerate', String(fps),
        '-draw_mouse', '0',
        '-video_size', `${capture.width}x${capture.height}`,
        '-i', `:0.0+${capture.x},${capture.y}`
      );
    } else {
      return { success: false, error: 'Screen capture for streaming is only implemented on Windows and Linux.' };
    }

    const args = [
      ...screenInputArgs,
      ...audioInputArgs,
      ...(audioFilter ? ['-af', audioFilter] : []),
      '-vf', scaleFilter(targetWidth, targetHeight, fps),
      '-c:v', 'libx264',
      '-preset', 'veryfast',
      '-tune', 'zerolatency',
      '-profile:v', 'high',
      '-b:v', `${bitrate}k`,
      '-minrate', `${bitrate}k`,
      '-maxrate', `${bitrate}k`,
      '-bufsize', `${bitrate}k`,
      '-x264-params', 'nal-hrd=cbr:force-cfr=1:filler=1',
      '-pix_fmt', 'yuv420p',
      '-g', String(fps * 2),
      '-r', String(fps),
      '-c:a', 'aac',
      '-b:a', '160k',
      '-ar', '48000',
      '-ac', '2',
      '-f', 'flv',
      rtmpUrl
    ];
    if (!ffmpegPath) {
      return { success: false, error: 'ffmpeg was not found. Use Locate ffmpeg in stream setup.' };
    }
    session.initToken.throwIfCancelled();
    broadcastDiagnostics.observeConfig(session, {
      codec: 'libx264',
      audioCodec: 'aac',
      engine: 'ffmpeg'
    });
    const proc = spawn(ffmpegPath, args, { windowsHide: true });
    if (!adoptEncoderProcess(session, proc, attachStreamLogging)) {
      throw new CancellationError(session.initToken.reason || 'Stream start was cancelled.');
    }
    session.initToken.throwIfCancelled();

    return { success: true };
  } catch (err) {
    return {
      success: false,
      error: err && err.message ? err.message : String(err),
      ...(err instanceof CancellationError ? { cancelled: true } : {})
    };
  }
}


registerHandle('stop-stream', async (event, options = {}) => {
  const error =
    options && typeof options.error === 'string' && options.error.trim()
      ? options.error.slice(0, 2000)
      : null;
  const result = await broadcastSessions.stopSession('stream', {
    ownerId: event.sender.id,
    reason: error ? 'renderer-media-error' : 'operator-stop',
    ...(error ? { error } : {})
  });
  return {
    success: result.success !== false,
    ...(result.error ? { error: result.error } : {}),
    ...(result.ignored ? { ignored: true } : {}),
    ...(result.media ? { media: result.media } : {})
  };
});

// ── Broadcast Studio: Local Recording, Hardware Encoders, Diagnostics & Connection Test ──
function getDefaultRecordingDir() {
  try {
    return path.join(app.getPath('videos'), 'LivePsalms-Recordings');
  } catch (e) {
    return path.join(os.homedir(), 'LivePsalms-Recordings');
  }
}

registerHandle('get-default-recording-dir', () => {
  return getDefaultRecordingDir();
});

registerOn('broadcast-diagnostics-report', (event, report) => {
  if (!report || typeof report !== 'object') return;
  const kind = report.kind === 'recording' ? 'recording' : 'stream';
  const session = broadcastSessions.getActiveSession(kind, event.sender.id);
  if (!session) return;
  broadcastDiagnostics.observeRendererReport(session, report);
  if (kind === 'stream') session.emit('stream-stats', {});
});

registerHandle('get-broadcast-diagnostics', () => broadcastDiagnostics.list());

registerHandle('probe-encoder', async (_event, { encoder = 'libx264' } = {}) => {
  const ffmpegPath = resolveFfmpegBinary() || 'ffmpeg';
  const result = await runNativeEngine(['--probe-encoder', ffmpegPath, String(encoder)], 8000);
  if (result && typeof result.available === 'boolean') return result;
  const usable = await encoderUsable(ffmpegPath, encoder);
  return {
    encoder,
    available: usable,
    hardware: !['libx264', 'libx265', 'aac'].includes(encoder),
    reason: usable ? 'Encoder initialised successfully.' : 'The encoder could not be initialised.'
  };
});

registerHandle('detect-encoders', async () => {
  const ffmpegPath = resolveFfmpegBinary() || 'ffmpeg';
  const cRes = await runNativeEngine(['--detect-encoders', ffmpegPath], 12000);
  if (cRes && Array.isArray(cRes.encoders) && cRes.encoders.length > 0) {
    return cRes.encoders;
  }
  return new Promise((resolve) => {
    execFile(ffmpegPath, ['-hide_banner', '-encoders'], (err, stdout = '') => {
      if (err) {
        resolve(['libx264']);
        return;
      }
      const available = ['libx264'];
      if (stdout.includes('h264_nvenc')) available.push('h264_nvenc');
      if (stdout.includes('h264_vaapi')) available.push('h264_vaapi');
      if (stdout.includes('h264_qsv')) available.push('h264_qsv');
      resolve(available);
    });
  });
});

registerHandle('get-system-stats', () => {
  const mem = process.memoryUsage();
  const totalMemMb = Math.round(os.totalmem() / (1024 * 1024));
  const freeMemMb = Math.round(os.freemem() / (1024 * 1024));
  const rssMb = Math.round(mem.rss / (1024 * 1024));
  const load1m = os.loadavg ? Number(os.loadavg()[0].toFixed(2)) : 0;
  return {
    rssMb,
    usedMemPct: totalMemMb > 0 ? Math.round(((totalMemMb - freeMemMb) / totalMemMb) * 100) : 0,
    load1m,
    cpuCount: os.cpus()?.length || 1
  };
});

registerHandle('test-rtmp-connection', async (_event, { rtmpUrl }) => {
  if (!rtmpUrl) {
    return { success: false, error: 'Missing server URL or stream key.' };
  }
  const cRes = await runNativeEngine(['--test-rtmp', rtmpUrl], 5000);
  if (cRes && typeof cRes.ok === 'boolean') {
    return cRes.ok
      ? { success: true, message: cRes.message || `Connected to ${cRes.host}:${cRes.port}` }
      : { success: false, error: cRes.error || 'Connection failed' };
  }
  return new Promise((resolve) => {
    try {
      const url = new URL(rtmpUrl.replace(/^rtmps:/, 'https:').replace(/^rtmp:/, 'http:').replace(/^srt:/, 'http:'));
      const port = Number(url.port) || (rtmpUrl.startsWith('rtmps:') ? 443 : rtmpUrl.startsWith('rtmp:') ? 1935 : 9000);
      const sock = new net.Socket();
      let settled = false;
      sock.setTimeout(4000);
      sock.on('connect', () => {
        if (!settled) {
          settled = true;
          sock.destroy();
          resolve({ success: true, message: `Connected to ${url.hostname}:${port}` });
        }
      });
      sock.on('timeout', () => {
        if (!settled) {
          settled = true;
          sock.destroy();
          resolve({ success: false, error: `Connection timed out (${url.hostname}:${port})` });
        }
      });
      sock.on('error', (err) => {
        if (!settled) {
          settled = true;
          sock.destroy();
          resolve({ success: false, error: err.message });
        }
      });
      sock.connect(port, url.hostname);
    } catch (err) {
      resolve({ success: false, error: 'Invalid URL format' });
    }
  });
});

registerHandle('start-recording', async (event, params = {}) => {
  return broadcastSessions.startSession('recording', event.sender.id, (session) =>
    initializeRecording(session, params || {})
  );
});

async function initializeRecording(session, {
  recordingDir,
  format = 'mp4',
  resolution = '1920x1080',
  fps = 30,
  bitrate = 6000,
  audioBitrate = 192
}) {
  try {
    const targetDir = recordingDir || getDefaultRecordingDir();
    if (!fs.existsSync(targetDir)) {
      fs.mkdirSync(targetDir, { recursive: true });
    }
    const recordingSettings = normalizeStreamSettings({ resolution, fps, bitrate });
    if (!recordingSettings.ok) {
      return { success: false, error: recordingSettings.error };
    }
    resolution = recordingSettings.settings.resolution;
    fps = recordingSettings.settings.fps;
    bitrate = recordingSettings.settings.bitrateKbps;
    const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    const ext = ['mp4', 'mkv', 'flv'].includes(format) ? format : 'mp4';
    const filePath = path.join(targetDir, `LivePsalms_${stamp}.${ext}`);
    const nativeBin = getNativeEnginePath();
    const ffmpegPath = resolveFfmpegBinary();
    if (!nativeBin && !ffmpegPath) {
      return { success: false, error: 'ffmpeg was not found. Use Locate ffmpeg in stream setup.' };
    }
    session.meta.filePath = filePath;

    session.initToken.throwIfCancelled();
    let proc;
    if (nativeBin) {
      session.setShutdownTiming({ eofGraceMs: 25000, termGraceMs: 25000, killGraceMs: 3000 });
      proc = spawn(nativeBin, [
        '--record',
        ffmpegPath,
        filePath,
        String(resolution),
        String(fps),
        String(bitrate),
        String(audioBitrate),
        ext
      ], { windowsHide: true });
    } else {
      const [w, h] = resolution.split('x').map(Number);
      const vfScale = scaleFilter(w, h, fps);

      const args = [
        '-fflags', '+genpts',
        '-i', 'pipe:0',
        '-c:v', 'libx264',
        '-preset', 'veryfast',
        '-b:v', `${bitrate}k`,
        '-pix_fmt', 'yuv420p',
        '-vf', vfScale,
        '-g', String(fps * 2),
        '-c:a', 'aac',
        '-b:a', `${audioBitrate}k`,
        '-ar', '48000',
        '-ac', '2',
        ...(ext === 'mp4' ? ['-movflags', 'frag_keyframe+empty_moov'] : []),
        '-y',
        filePath
      ];

      proc = spawn(ffmpegPath, args, { windowsHide: true });
    }
    broadcastDiagnostics.observeConfig(session, {
      codec: 'libx264',
      audioCodec: 'aac',
      engine: nativeBin ? 'live_psalms_engine.c' : 'ffmpeg'
    });
    // The native recorder writes JSON telemetry to stdout.  Nobody consumed it
    // before, so the 64 KiB pipe eventually filled and the engine blocked on
    // its own logging — the recording appeared to freeze after a few minutes.
    let recordingStdout = '';
    let recordingErrorTail = '';
    proc.stdout?.on('data', (chunk) => {
      recordingStdout += chunk.toString();
      const lines = recordingStdout.split(/\r?\n/);
      recordingStdout = lines.pop() || '';
      for (const line of lines) {
        const trimmed = line.trim();
        if (!trimmed) continue;
        try {
          const event = JSON.parse(trimmed);
          if (event.event === 'state' && event.state === 'error') {
            recordingErrorTail = String(event.error || recordingErrorTail).slice(-2000);
          }
        } catch {
          /* ffmpeg fallback writes plain text, or a partial line */
        }
      }
    });
    proc.stderr?.on('data', (chunk) => {
      recordingErrorTail = (recordingErrorTail + chunk.toString()).slice(-2000);
    });
    if (proc.stdin) proc.stdin.on('error', () => {});
    const attached = session.attachProcess(proc, {
      onClose: (code) => {
        const failed =
          !session.stopReason && (typeof code === 'number' ? code !== 0 : true);
        const info = { filePath, code };
        if (failed) {
          const lastLine = recordingErrorTail.trim().split(/\r?\n/).pop();
          const error =
            (session.spawnError && session.spawnError.message) ||
            lastLine ||
            `Encoder exited with code ${code === null ? 'unknown' : code}`;
          info.error = error;
          console.warn(`[recording] encoder exited with code ${code}${lastLine ? `: ${lastLine}` : ''}`);
        }
        return info;
      }
    });
    if (!attached) {
      throw new CancellationError(session.initToken.reason || 'Recording start was cancelled.');
    }
    session.initToken.throwIfCancelled();
    attachStdinTransport(session, proc, 'recording');
    return { success: true, filePath, engine: nativeBin ? 'live_psalms_engine.c' : 'ffmpeg' };
  } catch (err) {
    return {
      success: false,
      error: err && err.message ? err.message : String(err),
      ...(err instanceof CancellationError ? { cancelled: true } : {})
    };
  }
}

registerHandle('recording-data', (event, chunk) =>
  writeMediaFromIpc('recording', 'recording', 'bytes', event, chunk)
);
registerOn('recording-data', (event, chunk) => {
  void writeMediaFromIpc('recording', 'recording', 'bytes', event, chunk).catch(() => {});
});

registerHandle('stop-recording', async (event, options = {}) => {
  const error =
    options && typeof options.error === 'string' && options.error.trim()
      ? options.error.slice(0, 2000)
      : null;
  const result = await broadcastSessions.stopSession('recording', {
    ownerId: event.sender.id,
    reason: error ? 'renderer-media-error' : 'operator-stop',
    ...(error ? { error } : {})
  });
  return {
    success: result.success !== false,
    ...(result.error ? { error: result.error } : {}),
    ...(result.ignored ? { ignored: true } : {}),
    ...(result.media ? { media: result.media } : {})
  };
});

function getNativeEnginePath() {
  const binName = process.platform === 'win32' ? 'live_psalms_engine.exe' : 'live_psalms_engine';
  const asarSegment = `app.asar${path.sep}`;
  const candidates = [
    path.join(process.resourcesPath || '', 'app.asar.unpacked', 'native', binName),
    path.join(process.resourcesPath || '', 'native', binName),
    path.join(__dirname, '..', 'native', binName)
  ];
  for (const p of candidates) {
    if (p && !p.includes(asarSegment) && fs.existsSync(p)) return p;
  }
  return null;
}

function getNdiReceiverPath() {
  const binName = process.platform === 'win32' ? 'ndi_receiver.exe' : 'ndi_receiver';
  const asarSegment = `app.asar${path.sep}`;
  const candidates = [
    path.join(process.resourcesPath || '', 'app.asar.unpacked', 'native', binName),
    path.join(process.resourcesPath || '', 'native', binName),
    path.join(__dirname, '..', 'native', binName)
  ];
  for (const p of candidates) {
    if (p && !p.includes(asarSegment) && fs.existsSync(p)) return p;
  }
  return null;
}

function getNativeRendererPath() {
  if (process.platform !== 'win32') return null;
  const binName = 'live_psalms_renderer.exe';
  const asarSegment = `app.asar${path.sep}`;
  const candidates = [
    path.join(process.resourcesPath || '', 'app.asar.unpacked', 'native', 'render', binName),
    path.join(process.resourcesPath || '', 'native', 'render', binName),
    path.join(__dirname, '..', 'native', 'render', binName)
  ];
  for (const candidate of candidates) {
    if (candidate && !candidate.includes(asarSegment) && fs.existsSync(candidate)) return candidate;
  }
  return null;
}

let nativeRendererHost = null;
let nativeRendererPeer = null;
let nativeBrowserSourceServer = null;

async function ensureNativeBrowserSourceServer() {
  if (!nativeBrowserSourceServer) nativeBrowserSourceServer = new NativeBrowserSourceServer();
  await nativeBrowserSourceServer.start();
  return nativeBrowserSourceServer;
}

function ensureNativeRendererHost() {
  const executable = getNativeRendererPath();
  if (!executable) throw new Error('Native renderer binary is not available. Run npm run build:native:win.');
  if (!nativeRendererHost) {
    nativeRendererHost = new NativeRendererHost(executable, { size: '1280x720' });
  }
  return nativeRendererHost;
}

// The receiver is a native build, so a source checkout without a compiled
// binary still has to explain how to produce one.
function ndiReceiverMissingMessage() {
  const command = process.platform === 'win32' ? 'npm run build:native:win' : 'npm run build:native';
  return `NDI receiver binary not found. Run "${command}" to build it.`;
}

function runNativeEngine(args = [], timeoutMs = 4000) {
  return new Promise((resolve) => {
    const bin = getNativeEnginePath();
    if (!bin) return resolve(null);
    execFile(bin, args, { timeout: timeoutMs }, (err, stdout = '') => {
      // --probe-encoder exits non-zero when an encoder is unavailable while
      // still printing a valid JSON explanation; do not discard it.
      const output = stdout.trim();
      if (!output) return resolve(null);
      if (err && err.killed) return resolve(null);
      try {
        resolve(JSON.parse(output));
      } catch {
        resolve(null);
      }
    });
  });
}

registerHandle('get-native-engine-status', async () => {
  const res = await runNativeEngine(['--status'], 2500);
  if (res && res.available) return res;
  return { available: false, engine: 'ffmpeg-fallback' };
});

registerHandle('native-renderer-status', async () => {
  const executable = getNativeRendererPath();
  if (!executable) return { available: false, error: 'Native renderer binary not built.' };
  return await new Promise(resolve => {
    execFile(executable, ['--status'], { timeout: 2500 }, (error, stdout = '') => {
      try {
        const status = JSON.parse(stdout.trim());
        resolve({ available: !error && Boolean(status.ok), ...status, path: executable });
      } catch {
        resolve({ available: false, error: error?.message || 'Native renderer status failed.' });
      }
    });
  });
});

registerHandle('native-renderer-ensure', async () => {
  const host = ensureNativeRendererHost();
  return await host.start();
});

registerHandle('native-renderer-frame-url', async () => {
  const host = ensureNativeRendererHost();
  await host.start();
  if (!host.framePort) return { success: false, error: 'Native frame server is unavailable.' };
  return { success: true, url: `http://127.0.0.1:${host.framePort}/program/raw` };
});

registerHandle('native-renderer-cache-image', async (_event, payload) => {
  if (!payload || typeof payload.base64 !== 'string') {
    return { success: false, error: 'Image data is required.' };
  }
  const extension = ['png', 'jpg', 'jpeg', 'bmp', 'gif', 'tif', 'tiff', 'mp4', 'm4v', 'mov', 'avi', 'wmv', 'webm', 'ttf', 'otf', 'woff', 'woff2'].includes(
    String(payload.extension || 'png').toLowerCase()
  )
    ? String(payload.extension || 'png').toLowerCase()
    : 'png';
  const bytes = Buffer.from(payload.base64, 'base64');
  if (bytes.length === 0 || bytes.length > 250 * 1024 * 1024) {
    return { success: false, error: 'Cached media must be between 1 byte and 250 MB.' };
  }
  try {
    const directory = path.join(app.getPath('temp'), 'live-psalms-native-images');
    fs.mkdirSync(directory, { recursive: true });
    const digest = crypto.createHash('sha256').update(bytes).digest('hex');
    const file = path.join(directory, `${digest}.${extension}`);
    if (!fs.existsSync(file)) fs.writeFileSync(file, bytes);
    return { success: true, path: file };
  } catch (error) {
    return { success: false, error: error?.message || 'Could not cache the image for the native renderer.' };
  }
});

registerHandle('native-browser-source-resolve', async (_event, url) => {
  if (typeof url !== 'string' || !/^https?:\/\//i.test(url)) {
    return { success: false, error: 'Only http(s) browser sources can be resolved natively.' };
  }
  const server = await ensureNativeBrowserSourceServer();
  return { success: true, url: server.urlFor(url) };
});

registerOn('native-browser-source-frame', (_event, payload) => {
  if (!nativeBrowserSourceServer || typeof payload?.url !== 'string') return;
  const width = Math.floor(Number(payload.width) || 0);
  const height = Math.floor(Number(payload.height) || 0);
  if (width <= 0 || height <= 0 || width > 4096 || height > 4096) return;
  const data = payload.data;
  if (!data) return;
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : data;
  if (bytes.byteLength !== width * height * 4) return;
  nativeBrowserSourceServer.publish(payload.url, width, height, bytes);
});

registerHandle('native-renderer-scene', async (event, lines) => {
  if (!Array.isArray(lines) || lines.length === 0 || lines.length > 20000 ||
      lines.some(line => typeof line !== 'string' || line.length > 200000)) {
    return { success: false, error: 'Invalid native scene command list.' };
  }
  if (nativeRendererPeer && nativeRendererPeer !== event.sender.id) {
    return { success: false, error: 'The native renderer is owned by another window.' };
  }
  nativeRendererPeer = event.sender.id;
  event.sender.once('destroyed', () => {
    if (nativeRendererPeer === event.sender.id) nativeRendererPeer = null;
  });
  const host = ensureNativeRendererHost();
  const scene = await host.applyScene(lines);
  return { success: true, scene };
});

registerHandle('native-renderer-projector-add', async (_event, options) => {
  const host = ensureNativeRendererHost();
  let bounds = null;
  if (options?.bounds && typeof options.bounds === 'object') {
    bounds = {
      x: Number(options.bounds.x) || 0,
      y: Number(options.bounds.y) || 0,
      width: Number(options.bounds.width) || 1280,
      height: Number(options.bounds.height) || 720
    };
  } else if (options?.displayId !== undefined) {
    const display = resolveTargetDisplay(0, options.displayId);
    if (display?.bounds) bounds = display.bounds;
  }
  const projector = await host.addProjector({
    fullscreen: Boolean(options?.fullscreen),
    monitor: Number(options?.monitor) || 0,
    bounds
  });
  return { success: true, projector };
});

registerHandle('native-renderer-projector-clear', async () => {
  if (!nativeRendererHost) return { success: true, projector: { count: 0 } };
  return { success: true, projector: await nativeRendererHost.clearProjectors() };
});

registerHandle('native-renderer-projector-remove', async (_event, index) => {
  const host = ensureNativeRendererHost();
  try {
    const removed = await host.removeProjector(Number(index));
    return { success: true, projector: removed };
  } catch (error) {
    return { success: false, error: error?.message || 'Could not remove the native projector.' };
  }
});

registerHandle('native-renderer-present', async () => {
  const host = ensureNativeRendererHost();
  return { success: true, presented: await host.present() };
});

registerHandle('native-renderer-stop', async () => {
  if (nativeRendererHost) await nativeRendererHost.stop();
  nativeRendererHost = null;
  nativeRendererPeer = null;
  return { success: true };
});

app.on('before-quit', () => {
  if (nativeRendererHost) {
    const host = nativeRendererHost;
    nativeRendererHost = null;
    void host.stop().catch(() => {});
  }
  if (nativeBrowserSourceServer) {
    const server = nativeBrowserSourceServer;
    nativeBrowserSourceServer = null;
    void server.stop().catch(() => {});
  }
});

const activeMjpegProxies = new Map();

ndiReceivers = new NdiReceiverManager({
  spawn,
  getBinary: getNdiReceiverPath,
  missingMessage: ndiReceiverMissingMessage,
  notify: (payload) => {
    const owners = Array.isArray(payload?.ownerIds) ? new Set(payload.ownerIds.map(String)) : null;
    for (const win of BrowserWindow.getAllWindows()) {
      if (!win || win.isDestroyed()) continue;
      if (owners && !owners.has(String(win.webContents.id))) continue;
      try {
        win.webContents.send('ndi-receiver-state', payload);
      } catch {
        /* the window may be closing while the receiver is recovering */
      }
    }
  }
});

registerOn('ndi-reconfigure', (_event, payload) => {
  if (ndiReceivers) ndiReceivers.reconfigureAll(payload?.options);
});

const NDI_SOURCE_CACHE_MS = 5000;
let ndiSourceCache = null;
let ndiSourceLookup = null;

function lookupNdiSources() {
  const bin = getNdiReceiverPath();
  if (!bin) {
    return Promise.resolve({ ok: false, available: false, error: ndiReceiverMissingMessage() });
  }
  if (ndiSourceLookup) return ndiSourceLookup;
  ndiSourceLookup = new Promise((resolve) => {
    execFile(
      bin,
      ['--list', '3000'],
      { timeout: 15000, maxBuffer: 4 * 1024 * 1024 },
      (error, stdout = '', stderr = '') => {
        const lines = String(stdout || '').trim().split(/\r?\n/).filter(Boolean);
        for (let i = lines.length - 1; i >= 0; i -= 1) {
          try {
            const result = JSON.parse(lines[i]);
            if (result && typeof result === 'object') {
              ndiSourceCache = { at: Date.now(), result };
              resolve(result);
              return;
            }
          } catch {
            /* try the previous line */
          }
        }
        resolve({
          ok: false,
          available: false,
          error: String(stderr || error?.message || 'NDI discovery failed.').trim()
        });
      }
    );
  }).finally(() => {
    ndiSourceLookup = null;
  });
  return ndiSourceLookup;
}

registerHandle('ndi-list-sources', async (_event, options) => {
  // A manual Discover must not return a stale cached list while new NDI
  // sources are still coming online.
  if (!options?.force && ndiSourceCache && Date.now() - ndiSourceCache.at < NDI_SOURCE_CACHE_MS) {
    return ndiSourceCache.result;
  }
  return lookupNdiSources();
});

// Browser sources are normally rendered in a <webview> and screenshotted.  A
// camera viewer page wraps a real multipart MJPEG stream, and capturing such a
// page crashes the renderer, so probe the URL first: when it (or the page it
// returns) is an MJPEG stream, the renderer uses the native MJPEG path instead.
registerHandle('resolve-browser-source', async (_event, rawUrl) => {
  const fallback = { kind: 'page' };
  if (typeof rawUrl !== 'string' || !/^https?:\/\//i.test(rawUrl)) return fallback;

  const isStreamType = (type) => type.includes('multipart/x-mixed-replace') || type.includes('multipart/mixed');

  const probe = async (url, timeoutMs, readHtmlBytes) => {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
      const response = await fetch(url, { signal: controller.signal, redirect: 'follow' });
      const contentType = String(response.headers.get('content-type') || '').toLowerCase();
      const finalUrl = response.url || url;
      if (!readHtmlBytes || !contentType.includes('text/html') || !response.body) {
        // Headers are all we need; close the body so a live stream is not drained.
        try { await response.body?.cancel(); } catch {}
        return { contentType, body: '', finalUrl };
      }
      const reader = response.body.getReader();
      const chunks = [];
      let received = 0;
      while (received < readHtmlBytes) {
        const { done, value } = await reader.read();
        if (done) break;
        chunks.push(Buffer.from(value));
        received += value.length;
      }
      try { await reader.cancel(); } catch {}
      return { contentType, body: Buffer.concat(chunks).toString('utf8'), finalUrl };
    } finally {
      clearTimeout(timer);
    }
  };

  try {
    const page = await probe(rawUrl, 4000, 65536);
    if (isStreamType(page.contentType)) return { kind: 'mjpeg', url: page.finalUrl };
    if (!page.contentType.includes('text/html')) return fallback;

    const candidates = [];
    const pattern = /<(?:img|video|source)\b[^>]*\bsrc\s*=\s*["']([^"']+)["']/gi;
    let match;
    while ((match = pattern.exec(page.body)) !== null && candidates.length < 6) {
      const value = match[1].trim();
      if (!value || value.startsWith('data:') || value.startsWith('blob:')) continue;
      try {
        candidates.push(new URL(value, page.finalUrl).toString());
      } catch {
        /* ignore malformed references */
      }
    }

    for (const candidate of candidates) {
      try {
        const head = await probe(candidate, 2500, 0);
        if (isStreamType(head.contentType)) return { kind: 'mjpeg', url: candidate };
      } catch {
        /* try the next candidate */
      }
    }
  } catch {
    /* probe failed: fall back to the webview path */
  }
  return fallback;
});

registerHandle('mjpeg-start', async (event, payload) => {
  const key = payload?.key;
  const urls = Array.isArray(payload?.urls) ? payload.urls : [];
  if (!key || urls.length === 0) return { native: false };

  // NDI sources use a synthetic ndi://<source-name> URL; the native receiver
  // converts the source to the local MJPEG URL returned here.
  if (urls[0].startsWith('ndi://')) {
    let sourceName;
    try {
      sourceName = decodeURIComponent(urls[0].slice('ndi://'.length));
    } catch {
      return { native: false, error: 'The NDI source name is not valid.' };
    }
    return await ndiReceivers.start({
      key,
      sourceName,
      ownerId: event.sender.id,
      options: payload?.options
    });
  }

  const existing = activeMjpegProxies.get(key);
  if (existing) {
    existing.refs += 1;
    return { native: true, engine: 'live_psalms_engine.c', streamUrl: existing.streamUrl };
  }

  const bin = getNativeEnginePath();
  if (!bin || process.platform !== 'linux') return { native: false };

  return await new Promise((resolve) => {
    const proc = spawn(bin, ['--mjpeg-http', ...urls], { stdio: ['ignore', 'pipe', 'ignore'] });
    let settled = false;
    let outBuf = '';

    const finish = (result) => {
      if (settled) return;
      settled = true;
      resolve(result);
    };

    const timer = setTimeout(() => {
      if (!settled) {
        try { proc.kill('SIGTERM'); } catch {}
        finish({ native: false });
      }
    }, 3000);

    proc.stdout.on('data', (chunk) => {
      if (settled) return;
      outBuf += chunk.toString('utf8');
      const nl = outBuf.indexOf('\n');
      if (nl < 0) return;
      const line = outBuf.slice(0, nl).trim();
      clearTimeout(timer);
      try {
        const info = JSON.parse(line);
        if (info?.ok && info?.url) {
          activeMjpegProxies.set(key, { proc, refs: 1, streamUrl: info.url });
          finish({ native: true, engine: 'live_psalms_engine.c', streamUrl: info.url });
          return;
        }
      } catch {}
      try { proc.kill('SIGTERM'); } catch {}
      finish({ native: false });
    });

    proc.on('close', () => {
      clearTimeout(timer);
      const current = activeMjpegProxies.get(key);
      if (current && current.proc === proc) {
        activeMjpegProxies.delete(key);
      }
      finish({ native: false });
    });
  });
});

registerOn('mjpeg-stop', (event, payload) => {
  const key = payload?.key;
  if (!key) return;
  if (ndiReceivers && ndiReceivers.stop(key, event.sender.id)) return;
  const current = activeMjpegProxies.get(key);
  if (!current) return;
  current.refs -= 1;
  if (current.refs <= 0) {
    activeMjpegProxies.delete(key);
    try { current.proc.kill('SIGTERM'); } catch (e) {}
  }
});

app.on('before-quit', () => {
  for (const [, entry] of activeMjpegProxies) {
    try { entry.proc.kill('SIGTERM'); } catch (e) {}
  }
  activeMjpegProxies.clear();
  if (ndiReceivers) ndiReceivers.shutdownAll();
});

// Do not let app shutdown leave an encoder/recorder running.  The first quit
// attempt is held until both sessions have closed and finalised their output;
// the second (after cleanup) proceeds normally.
let quitBroadcastCleanupDone = false;
let quitBroadcastCleanupPromise = null;
app.on('before-quit', (event) => {
  if (quitBroadcastCleanupDone) return;
  if (!quitBroadcastCleanupPromise && !broadcastSessions.hasActiveSessions()) return;
  event.preventDefault();
  if (quitBroadcastCleanupPromise) return;
  quitBroadcastCleanupPromise = broadcastSessions
    .shutdownAll('app-quit')
    .catch((error) => {
      console.warn(
        `[broadcast] shutdown during app quit failed: ${
          error && error.message ? error.message : String(error)
        }`
      );
    })
    .finally(() => {
      quitBroadcastCleanupDone = true;
      quitBroadcastCleanupPromise = null;
      app.quit();
  });
});

// OBS owns a WebSocket plus reconnect timers.  Hold the first quit until the
// service has detached its listeners and sent a clean WebSocket close so OBS
// does not keep a dead client and the next launch starts from a known state.
let quitObsCleanupDone = false;
let quitObsCleanupPromise = null;
app.on('before-quit', (event) => {
  if (quitObsCleanupDone || !obsService) return;
  event.preventDefault();
  if (quitObsCleanupPromise) return;
  quitObsCleanupPromise = Promise.resolve()
    .then(() => obsService.disconnect())
    .catch((error) => {
      console.warn(
        `[obs] shutdown during app quit failed: ${
          error && error.message ? error.message : String(error)
        }`
      );
    })
    .finally(() => {
      quitObsCleanupDone = true;
      quitObsCleanupPromise = null;
      app.quit();
    });
});

registerHandle('benchmark-native-engine', async (_event, opts) => {
  const w = String(opts?.width || 1920);
  const h = String(opts?.height || 1080);
  const f = String(opts?.frames || 60);
  const res = await runNativeEngine(['--benchmark', w, h, f], 10000);
  if (res && res.ok) return res;
  return { ok: false, error: 'Native C engine binary not built (run: make -C native)' };
});

registerHandle('get-native-media-devices', async () => {
  const result = { video: [], audio: [] };
  try {
    const cDevices = await runNativeEngine(['--list-devices'], 2500);
    if (cDevices && Array.isArray(cDevices.video) && Array.isArray(cDevices.audio)) {
      result.video = cDevices.video;
      result.audio = cDevices.audio;
      if (result.video.length > 0 || result.audio.length > 0) {
        return result;
      }
    }
    if (process.platform === 'linux') {
      await new Promise((resolve) => {
        execFile('sh', ['-c', 'ls /dev/video* 2>/dev/null'], (err, stdout = '') => {
          if (!err && stdout.trim()) {
            stdout.trim().split('\n').forEach((dev, i) => {
              result.video.push({ id: dev.trim(), label: `Video Device (${dev.trim()})` });
            });
          }
          resolve();
        });
      });
      await new Promise((resolve) => {
        execFile('pactl', ['list', 'short', 'sources'], (err, stdout = '') => {
          if (!err && stdout.trim()) {
            stdout.trim().split('\n').forEach((line) => {
              const parts = line.split('\t');
              if (parts[1] && !parts[1].includes('.monitor')) {
                result.audio.push({ id: parts[1], label: parts[1] });
              }
            });
          }
          resolve();
        });
      });
    } else if (process.platform === 'win32') {
      await new Promise((resolve) => {
        execFile('ffmpeg', ['-hide_banner', '-list_devices', 'true', '-f', 'dshow', '-i', 'dummy'], (_err, _stdout, stderr = '') => {
          const lines = stderr.split('\n');
          let mode = '';
          for (const l of lines) {
            if (l.includes('DirectShow video devices')) { mode = 'video'; continue; }
            if (l.includes('DirectShow audio devices')) { mode = 'audio'; continue; }
            const m = l.match(/"([^"]+)"/);
            if (m && !l.includes('Alternative name')) {
              if (mode === 'video') result.video.push({ id: m[1], label: m[1] });
              if (mode === 'audio') result.audio.push({ id: m[1], label: m[1] });
            }
          }
          resolve();
        });
      });
    }
  } catch (e) {}
  return result;
});

/**
 * Connect to OBS only when something is actually listening on its WebSocket
 * port.  Called at startup and when the operator re-enables the integration.
 */
function probeObsAndConnect() {
  if (!obsService || obsService.enabled === false) return;
  const endpoint = parseObsEndpoint(obsService.url) || { host: '127.0.0.1', port: 4455 };
  const socket = net.connect({ port: endpoint.port, host: endpoint.host });
  let settled = false;
  const finish = (open) => {
    if (settled) return;
    settled = true;
    socket.destroy();
    if (open) {
      try {
        obsService.autoConnect();
      } catch {
        /* OBS is optional */
      }
    }
  };
  socket.setTimeout(1200);
  socket.once('connect', () => finish(true));
  socket.once('timeout', () => finish(false));
  socket.once('error', () => finish(false));
}

app.whenReady().then(async () => {
  Menu.setApplicationMenu(null);
  await getConnectedDisplaysList().catch(() => {});
  try {
    // Permissions are granted only to our own app documents, and only for the
    // capabilities a worship operator actually needs (camera, microphone,
    // screen share).  The old handler returned true for everything from every
    // origin, including browser sources loaded in a <webview>.
    const allowedPermissions = new Set([
      'media',
      'mediaKeySystem',
      'display-capture',
      'audioCapture',
      'videoCapture',
      'fullscreen',
      'notifications',
      'clipboard-sanitized-write'
    ]);
    const isAppOrigin = (origin) => {
      if (typeof origin !== 'string' || !origin) return false;
      if (origin.startsWith('file://')) {
        try {
          return isAppUrl(origin.split('#')[0]);
        } catch {
          return false;
        }
      }
      return isAppUrl(origin.split('#')[0]);
    };

    session.defaultSession.setPermissionRequestHandler((webContents, permission, callback, details) => {
      const origin = details?.requestingUrl || webContents?.getURL?.() || '';
      callback(isAppOrigin(origin) && allowedPermissions.has(permission));
    });
    session.defaultSession.setPermissionCheckHandler((_webContents, permission, requestingOrigin) => {
      return isAppOrigin(requestingOrigin) && allowedPermissions.has(permission);
    });
    if (typeof session.defaultSession.setDisplayMediaRequestHandler === 'function') {
      session.defaultSession.setDisplayMediaRequestHandler(
        (_request, callback) => {
          callback({});
        },
        { useSystemPicker: true }
      );
    }
    session.defaultSession.webRequest.onHeadersReceived((details, callback) => {
      const headers = { ...(details.responseHeaders || {}) };
      if (/^https?:\/\/(localhost|127\.0\.0\.1|10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/i.test(details.url)) {
        const hasCors = Object.keys(headers).some(k => k.toLowerCase() === 'access-control-allow-origin');
        if (!hasCors) {
          headers['Access-Control-Allow-Origin'] = ['*'];
        }
      }
      callback({ responseHeaders: headers });
    });
  } catch (e) {}

  obsService = new ObsService({
    configPath: path.join(app.getPath('userData'), 'obs-connection.json'),
    overlayUrl: () => {
      // A Browser source needs a LAN URL, not file://; the OBS output page
      // reads the event stream and therefore needs the display token.
      const token = tokenByLabel('Displays');
      const host = getLocalIpAddresses()[0] || '127.0.0.1';
      return `http://${host}:${localNetworkPort}/?output=obs&token=${encodeURIComponent(token)}`;
    }
  });

  createMainWindow();
  startLocalNetworkServer();
  // Try OBS in the background, but only when something is listening on the
  // OBS port.  Blindly connecting (the old behaviour) produced a reconnect
  // loop and log noise on every machine without OBS.
  setTimeout(() => probeObsAndConnect(), 1500);

  const broadcastDisplayChange = async () => {
    const list = await getConnectedDisplaysList();
    if (mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('displays-changed', list);
    }
  };
  screen.on('display-added', broadcastDisplayChange);
  screen.on('display-removed', broadcastDisplayChange);
  screen.on('display-metrics-changed', broadcastDisplayChange);

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      createMainWindow();
    }
  });
});

app.on('before-quit', () => {
  try {
    sseHub.stop();
  } catch {
    /* already stopped */
  }
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    app.quit();
  }
});
