'use strict';

/**
 * obs-service.cjs — one OBS Studio bridge for both the packaged app and the
 * Vite dev server.
 *
 * Why this exists: the project used to contain three separate OBS paths — a
 * server-side client in vite.config.ts (dev only), a renderer-side WebSocket
 * client, and the "write text files for OBS Read-from-file" integration.  The
 * dev-only client had no authentication, no reconnection, no response
 * validation and created its sources unconditionally, so every reconnect
 * spawned duplicate inputs.  This service is the single implementation:
 *
 *   - authentication (OBS v5 challenge/response) is handled by obs-bridge.cjs
 *   - reconnection uses exponential backoff (also in obs-bridge.cjs)
 *   - every request is awaited and its responseStatus checked
 *   - sources are created only when GetInputList says they are missing
 *   - the Browser source URL is updated instead of creating another source
 */

const fs = require('fs');
const path = require('path');
const { ObsBridge } = require('./obs-bridge.cjs');

const SOURCE_SPECS = [
  { name: 'LivePsalms_Title', kind: 'text_gdiplus_v2', size: 36, initial: '' },
  { name: 'LivePsalms_Slide', kind: 'text_gdiplus_v2', size: 48, initial: '' },
  { name: 'LivePsalms_Ticker', kind: 'text_gdiplus_v2', size: 30, initial: '' }
];

/**
 * The OBS startup probe must target the same WebSocket endpoint the operator
 * configured, not a hard-coded loopback port.
 */
function parseObsEndpoint(rawUrl) {
  try {
    const parsed = new URL(String(rawUrl));
    if (parsed.protocol !== 'ws:' && parsed.protocol !== 'wss:') return null;
    const host = parsed.hostname.replace(/^\[|\]$/g, '');
    if (!host) return null;
    const parsedPort = parsed.port ? Number(parsed.port) : NaN;
    const port = Number.isInteger(parsedPort) && parsedPort > 0
      ? parsedPort
      : parsed.protocol === 'wss:'
      ? 443
      : 4455;
    return { host, port, secure: parsed.protocol === 'wss:' };
  } catch {
    return null;
  }
}

/** The text GDI+ source is Windows-only; FreeType is the Linux/macOS kind. */
function textSourceKind() {
  return process.platform === 'win32' ? 'text_gdiplus_v2' : 'text_ft2_source_v2';
}

class ObsService {
  constructor({ configPath = null, overlayUrl = () => '', bridgeFactory = null } = {}) {
    this.configPath = configPath;
    this.overlayUrl = overlayUrl;
    // Injectable for tests; production uses the real protocol client.
    this.bridgeFactory = bridgeFactory || ((options) => new ObsBridge(options));
    this.bridge = null;
    this.state = 'disconnected';
    this.lastError = '';
    /** Master switch for the OBS integration; persisted next to the URL. */
    this.enabled = true;
    this.url = 'ws://127.0.0.1:4455';
    this.password = '';
    this.pendingConnect = null;
    this._bridgeListeners = null;
    this._connectingBridge = null;
    this._connectAttempt = 0;
    this._reprovisionPromise = null;
    this.knownInputs = new Set();
    this.provisioned = false;
    this.lastData = null;
    this.loadConfig();
  }

  loadConfig() {
    if (!this.configPath) return;
    try {
      const parsed = JSON.parse(fs.readFileSync(this.configPath, 'utf8'));
      if (typeof parsed.url === 'string' && parsed.url) this.url = parsed.url;
      if (typeof parsed.password === 'string') this.password = parsed.password;
      if (typeof parsed.enabled === 'boolean') this.enabled = parsed.enabled;
    } catch {
      /* first run, or an unreadable file */
    }
  }

  saveConfig() {
    if (!this.configPath) return;
    try {
      fs.mkdirSync(path.dirname(this.configPath), { recursive: true });
      fs.writeFileSync(
        this.configPath,
        JSON.stringify({ url: this.url, password: this.password, enabled: this.enabled }, null, 2),
        'utf8'
      );
      // The OBS password is a credential; keep it readable only by this user.
      try {
        fs.chmodSync(this.configPath, 0o600);
      } catch {
        /* Windows does not implement chmod */
      }
    } catch (error) {
      console.warn('[obs] could not persist the connection settings:', error.message);
    }
  }

  status() {
    return {
      connected: this.state === 'connected',
      state: this.state,
      enabled: this.enabled,
      error: this.lastError || undefined,
      url: this.url
    };
  }

  /**
   * Turns the OBS integration on or off.  Disabling drops the live connection
   * and stops reconnect attempts; enabling lets the next connect (or the
   * startup probe) run again.  The choice is persisted with the URL.
   */
  async setEnabled(enabled) {
    const next = Boolean(enabled);
    if (this.enabled === next) return this.status();
    this.enabled = next;
    this.saveConfig();
    if (!next) {
      await this.disconnect();
      this.lastError = '';
    }
    return this.status();
  }

  _detachBridgeListeners(bridge = null) {
    const listeners = this._bridgeListeners;
    if (!listeners || (bridge && listeners.bridge !== bridge)) return;
    listeners.bridge.removeListener('state', listeners.onState);
    listeners.bridge.removeListener('error', listeners.onError);
    listeners.bridge.removeListener('log', listeners.onLog);
    this._bridgeListeners = null;
  }

  _attachBridge(bridge) {
    this._detachBridgeListeners();
    const onState = (state) => this._handleBridgeState(bridge, state);
    const onError = (error) => {
      if (this.bridge !== bridge) return;
      this.lastError = error instanceof Error ? error.message : String(error);
    };
    const onLog = (message) => console.log('[obs]', message);
    bridge.on('state', onState);
    bridge.on('error', onError);
    bridge.on('log', onLog);
    this._bridgeListeners = { bridge, onState, onError, onLog };
  }

  _handleBridgeState(bridge, state) {
    if (this.bridge !== bridge) return;
    this.state = state;
    if (state === 'connected') {
      this.lastError = '';
      // The initial connect() path provisions in sequence after awaiting the
      // bridge.  A later connected event is the bridge's own auto-reconnect.
      if (this._connectingBridge === bridge) return;
      if (this.enabled) this._refreshAfterReconnect(bridge);
      return;
    }
    if (state === 'disconnected' || state === 'error') {
      this.provisioned = false;
      this.knownInputs.clear();
    }
  }

  async _afterConnected(bridge) {
    if (this.bridge !== bridge || !this.enabled || this.state !== 'connected') return false;
    this.provisioned = false;
    this.knownInputs.clear();
    try {
      await this.provision();
    } catch (error) {
      console.warn('[obs] source provisioning failed:', error.message);
    }
    if (this.bridge !== bridge || !this.enabled || this.state !== 'connected') return false;
    if (this.lastData) {
      try {
        await this.push(this.lastData);
      } catch (error) {
        console.warn('[obs] replaying the latest program state failed:', error.message);
      }
    }
    return true;
  }

  _refreshAfterReconnect(bridge) {
    if (this._reprovisionPromise) return this._reprovisionPromise;
    const promise = this._afterConnected(bridge)
      .catch((error) => {
        console.warn('[obs] re-provisioning after reconnection failed:', error.message);
      })
      .finally(() => {
        if (this._reprovisionPromise === promise) this._reprovisionPromise = null;
      });
    this._reprovisionPromise = promise;
    return promise;
  }

  async _disconnectBridge() {
    const bridge = this.bridge;
    this.bridge = null;
    this.provisioned = false;
    this.knownInputs.clear();
    this._reprovisionPromise = null;
    if (this._connectingBridge === bridge) this._connectingBridge = null;
    this._detachBridgeListeners(bridge);
    if (bridge) {
      try {
        await bridge.disconnect();
      } catch {
        /* already closed */
      }
    }
  }

  /** Connects, authenticates and provisions sources. Idempotent. */
  connect({ url, password, persist = true } = {}) {
    if (!this.enabled) {
      return Promise.resolve({
        connected: false,
        enabled: false,
        error: 'The OBS integration is disabled in Settings.'
      });
    }
    if (url) this.url = url;
    if (typeof password === 'string') this.password = password;
    if (persist) this.saveConfig();

    if (this.state === 'connected' && this.bridge) return Promise.resolve({ connected: true });
    if (this.pendingConnect) return this.pendingConnect;

    const attempt = ++this._connectAttempt;
    let promise;
    promise = (async () => {
      let bridge = null;
      try {
        await this._disconnectBridge();
        if (attempt !== this._connectAttempt || !this.enabled) {
          if (!this.enabled) {
            this.state = 'disconnected';
            return {
              connected: false,
              enabled: false,
              error: 'The OBS integration is disabled in Settings.'
            };
          }
          return { connected: false, error: 'The connection attempt was superseded.' };
        }

        bridge = this.bridgeFactory({
          url: this.url,
          password: this.password,
          autoReconnect: true,
          retryBaseMs: 1000,
          retryMaxMs: 15000
        });
        this.bridge = bridge;
        this._connectingBridge = bridge;
        this.state = 'connecting';
        this._attachBridge(bridge);

        let result;
        try {
          result = await bridge.connect();
        } catch (error) {
          result = {
            ok: false,
            error: error instanceof Error ? error.message : String(error)
          };
        }

        // The switch (or a manual disconnect) may have changed while the TCP
        // and authentication handshake was in flight; never resurrect a
        // connection the operator turned off or superseded.
        if (attempt !== this._connectAttempt || this.bridge !== bridge || !this.enabled) {
          if (this.bridge === bridge) {
            this._detachBridgeListeners(bridge);
            this.bridge = null;
          }
          try {
            await bridge.disconnect();
          } catch {
            /* already closed */
          }
          if (!this.enabled) {
            this.state = 'disconnected';
            return {
              connected: false,
              enabled: false,
              error: 'The OBS integration is disabled in Settings.'
            };
          }
          return { connected: false, error: 'The connection attempt was superseded.' };
        }

        if (!result || !result.ok) {
          this.state = 'error';
          this.lastError = (result && result.error) || 'Could not connect to OBS.';
        } else {
          this.state = 'connected';
          this.lastError = '';
          await this._afterConnected(bridge);
        }
        return { connected: this.state === 'connected', error: this.lastError || undefined };
      } catch (error) {
        this.lastError = error instanceof Error ? error.message : String(error);
        if (this.state !== 'connected') this.state = this.enabled ? 'error' : 'disconnected';
        return { connected: this.state === 'connected', error: this.lastError };
      } finally {
        if (this._connectingBridge === bridge) this._connectingBridge = null;
        if (this.pendingConnect === promise) this.pendingConnect = null;
      }
    })();

    this.pendingConnect = promise;
    return promise;
  }

  async disconnect() {
    this._connectAttempt += 1;
    this.pendingConnect = null;
    this._connectingBridge = null;
    this.state = 'disconnected';
    await this._disconnectBridge();
    return { connected: false };
  }

  async request(type, data, timeoutMs) {
    if (!this.bridge || this.state !== 'connected') {
      throw new Error('OBS is not connected.');
    }
    return this.bridge.request(type, data, timeoutMs);
  }

  /**
   * Ensures the three text sources exist once and are hidden, and points an
   * existing browser source at the overlay.  Never creates a browser source:
   * the operator's own Browser source is reused if present, and scene admins
   * can add one themselves.  Re-running this after a reconnect does nothing.
   */
  async provision() {
    if (this.provisioned) return;
    const kind = textSourceKind();

    let sceneName = '';
    try {
      const scene = await this.request('GetCurrentProgramScene');
      sceneName = scene.currentProgramSceneName || '';
    } catch (error) {
      if (error.message.includes('600')) {
        throw new Error('OBS has no program scene. Create a scene in OBS first.');
      }
      throw error;
    }

    const inputs = await this.request('GetInputList');
    const names = new Set((inputs.inputs || []).map((input) => input.inputName));
    this.knownInputs = names;

    for (const spec of SOURCE_SPECS) {
      if (names.has(spec.name)) continue;
      try {
        await this.request('CreateInput', {
          sceneName,
          inputName: spec.name,
          inputKind: kind,
          inputSettings: {
            text: spec.initial,
            font: { face: 'Sans Serif', size: spec.size, flags: 1, style: 'Bold' },
            word_wrap: true,
            custom_width: 1600
          },
          sceneItemEnabled: false
        });
        names.add(spec.name);
      } catch (error) {
        // A parallel client (or a previous run) may have created it first.
        console.warn(`[obs] could not create ${spec.name}: ${error.message}`);
      }
    }

    // Reuse an existing browser source for the transparent overlay.
    const browserSource = (inputs.inputs || []).find(
      (input) => input.inputKind && String(input.inputKind).includes('browser')
    );
    const overlay = this.overlayUrl();
    if (browserSource && overlay) {
      try {
        await this.request('SetInputSettings', {
          inputName: browserSource.inputName,
          inputSettings: {
            url: overlay,
            width: 1920,
            height: 1080,
            css: 'html, body, #root { background: transparent !important; margin: 0; overflow: hidden; }'
          },
          overlay: true
        });
      } catch (error) {
        console.warn('[obs] could not point the browser source at the overlay:', error.message);
      }
    }

    this.knownInputs = names;
    this.provisioned = true;
  }

  /** Applies the current slide text to the provisioned text sources. */
  async push(data = {}) {
    this.lastData = data;
    if (this.state !== 'connected' || !this.bridge) return { connected: false };

    const hidden = Boolean(data.isBlack || data.isClear);
    const title = hidden ? '' : data.title || '';
    const body = hidden ? '' : data.content || '';
    const subtitle = hidden ? '' : data.subtitle || '';
    const ticker = hidden ? '' : data.ticker || '';

    const updates = [
      { inputName: 'LivePsalms_Title', text: title },
      { inputName: 'LivePsalms_Slide', text: [body, subtitle].filter(Boolean).join('\n') },
      { inputName: 'LivePsalms_Ticker', text: ticker }
    ];

    for (const update of updates) {
      try {
        await this.request('SetInputSettings', {
          inputName: update.inputName,
          inputSettings: { text: update.text },
          overlay: true
        });
      } catch (error) {
        // A source may have been renamed or removed in OBS; skip it rather
        // than failing the whole update.
        if (!String(error.message).includes('600')) {
          console.warn(`[obs] could not update ${update.inputName}: ${error.message}`);
        }
        this.knownInputs.delete(update.inputName);
      }
    }
    return { connected: true };
  }

  /**
   * Attempts a background connection on startup.  Never throws and never
   * blocks app launch.
   */
  autoConnect() {
    if (!this.enabled) return;
    if (!this.password && !this.configPath) return;
    this.connect({ persist: false }).catch((error) => {
      this.lastError = error.message;
    });
  }
}

module.exports = { ObsService, parseObsEndpoint };
