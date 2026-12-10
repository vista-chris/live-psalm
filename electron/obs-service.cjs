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

    this.pendingConnect = (async () => {
      await this.disconnect();
      const bridge = this.bridgeFactory({
        url: this.url,
        password: this.password,
        autoReconnect: true,
        retryBaseMs: 1000,
        retryMaxMs: 15000
      });
      this.bridge = bridge;
      bridge.on('state', (state) => {
        this.state = state;
      });
      bridge.on('error', (error) => {
        this.lastError = error instanceof Error ? error.message : String(error);
      });
      bridge.on('log', (message) => console.log('[obs]', message));

      const result = await bridge.connect();
      // The switch (or a manual disconnect) may have changed while the TCP and
      // authentication handshake was in flight; never resurrect a connection
      // the operator turned off.
      if (this.bridge !== bridge || !this.enabled) {
        try {
          await bridge.disconnect();
        } catch {
          /* already closed */
        }
        this.pendingConnect = null;
        if (!this.enabled) {
          this.state = 'disconnected';
          return { connected: false, enabled: false, error: 'The OBS integration is disabled in Settings.' };
        }
        return { connected: false, error: 'The connection attempt was superseded.' };
      }
      if (!result.ok) {
        this.state = 'error';
        this.lastError = result.error || 'Could not connect to OBS.';
      } else {
        this.state = 'connected';
        this.lastError = '';
        this.provisioned = false;
        try {
          await this.provision();
        } catch (error) {
          console.warn('[obs] source provisioning failed:', error.message);
        }
        if (this.lastData) {
          await this.push(this.lastData).catch(() => {});
        }
      }
      this.pendingConnect = null;
      return { connected: this.state === 'connected', error: this.lastError || undefined };
    })();

    return this.pendingConnect;
  }

  async disconnect() {
    const bridge = this.bridge;
    this.bridge = null;
    this.provisioned = false;
    this.knownInputs.clear();
    this.state = 'disconnected';
    if (bridge) {
      try {
        await bridge.disconnect();
      } catch {
        /* already closed */
      }
    }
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

module.exports = { ObsService };
