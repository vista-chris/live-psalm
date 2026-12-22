import { Slide, Theme, EmergencyState, StageDisplayState, TransitionSettings, AudienceAlert, AppSettings } from '../types/presentation';
import { getElectronIpc as getElectronIpcBridge } from './electronBridge';
import {
  closeNativeProgramProjectors,
  closeNativeProgramProjector,
  isNativeProjectorOpen,
  isNativeProjectorOpenFor,
  openNativeProgramProjector
} from './nativeProjectorClient';

export type BroadcastMessageType = 
  | 'LIVE_SLIDE_CHANGE'
  | 'PREVIEW_SLIDE_CHANGE'
  | 'EMERGENCY_STATE_CHANGE'
  | 'THEME_CHANGE'
  | 'TRANSITION_CHANGE'
  | 'STAGE_DISPLAY_UPDATE'
  | 'STAGE_MESSAGE_CHANGE'
  | 'AUDIENCE_ALERT_CHANGE'
  | 'APP_SETTINGS_UPDATE'
  | 'COUNTDOWN_TICK'
  | 'COUNTDOWN_UPDATE'
  | 'MEDIA_PLAYBACK_CHANGE'
  | 'LOWER_THIRD_TRIGGER'
  | 'GLOBAL_VIDEO_BG_CHANGE'
  | 'ITEM_VIDEO_BG_CHANGE'
  | 'REQUEST_INITIAL_STATE'
  // ── Management → Output: media playback commands ──
  /** Tell output to play a video at the given URL */
  | 'MEDIA_CMD_PLAY'
  /** Pause the currently playing video in output */
  | 'MEDIA_CMD_PAUSE'
  /** Resume paused video */
  | 'MEDIA_CMD_RESUME'
  /** Seek to a specific second */
  | 'MEDIA_CMD_SEEK'
  /** Set volume (0-1) */
  | 'MEDIA_CMD_VOLUME'
  /** Set playback speed (0.5 - 2.0) */
  | 'MEDIA_CMD_SPEED'
  /** Toggle loop on foreground video */
  | 'MEDIA_CMD_LOOP'
  /** Stop and clear the fullscreen video */
  | 'MEDIA_CMD_STOP'
  // ── Output → Management: status feedback ──
  /** Output window reports current playback state */
  | 'MEDIA_STATUS'
  | 'CAMERA_RELAY_REQUEST'
  | 'CAMERA_RELAY_FRAME';

export interface BroadcastPayload {
  type: BroadcastMessageType;
  cameraFrameDataUrl?: string;
  liveSlide?: Slide | null;
  previewSlide?: Slide | null;
  theme?: Theme;
  emergency?: EmergencyState;
  appSettings?: AppSettings;
  transition?: TransitionSettings;
  stageState?: StageDisplayState;
  stageMessage?: string | null;
  stageMessageFlash?: boolean;
  audienceAlert?: AudienceAlert | null;
  countdownRemaining?: number;
  countdownRunning?: boolean;
  isFullSlideCountdown?: boolean;
  countdownTargetScreen?: 'audience' | 'stage' | 'both';
  countdownTitle?: string;
  countdownOvertimeTitle?: string;
  mediaState?: { playing: boolean; volume: number; url?: string };
  lowerThirdText?: { title?: string; subtitle?: string; content?: string } | null;
  /** Global looping video BG URL — null to clear */
  globalVideoBgUrl?: string | null;
  /** Kind of the global service background. */
  globalVideoBgType?: 'image' | 'video' | null;
  /** Item-scoped looping video BG URL — null to clear */
  itemVideoBgUrl?: string | null;
  /** Kind of the item-scoped service background. */
  itemVideoBgType?: 'image' | 'video' | null;
  // Media command payloads
  mediaCmd?: {
    url?: string;          // for MEDIA_CMD_PLAY
    seekTo?: number;       // for MEDIA_CMD_SEEK (seconds)
    volume?: number;       // for MEDIA_CMD_VOLUME (0-1)
    playbackRate?: number; // for MEDIA_CMD_SPEED
    loop?: boolean;        // for MEDIA_CMD_LOOP
  };
  // Media status feedback (output → management)
  mediaStatus?: {
    playing: boolean;
    currentTime: number;
    duration: number;
    url: string | null;
    volume: number;
    playbackRate?: number;
    loop?: boolean;
  };
}

function getElectronIpc(): any {
  return getElectronIpcBridge();
}

export class BroadcastService {
  private static CHANNEL_NAME = 'live_psalms_broadcast_v1';
  private static channel: BroadcastChannel | null = null;
  private static audienceWindow: Window | null = null;
  private static stageWindow: Window | null = null;
  private static ledWindow: Window | null = null;
  private static multiviewWindow: Window | null = null;
  private static electronWindowStates = {
    audience: false,
    stage: false,
    led: false,
    multiview: false
  };
  private static ipcStatusInitialized = false;

  private static initIpcStatusPolling() {
    if (this.ipcStatusInitialized) return;
    const ipc = getElectronIpc();
    if (!ipc) return;
    this.ipcStatusInitialized = true;

    const poll = () => {
      ipc.invoke('get-window-status').then((status: any) => {
        if (status) {
          this.electronWindowStates.audience = !!status.audience;
          this.electronWindowStates.stage = !!status.stage;
          this.electronWindowStates.led = !!status.led;
          this.electronWindowStates.multiview = !!status.multiview;
        }
      }).catch(() => {});
    };
    poll();
    setInterval(poll, 1000);
  }

  private static seenMsgIds = new Set<string>();

  private static getChannel(): BroadcastChannel {
    if (!this.channel) {
      this.channel = new BroadcastChannel(this.CHANNEL_NAME);
    }
    return this.channel;
  }

  public static postMessage(payload: BroadcastPayload) {
    const stampedPayload: any = {
      ...payload,
      _msgId: (payload as any)._msgId || `${Date.now()}-${Math.random().toString(36).substring(2, 8)}`
    };
    this.seenMsgIds.add(stampedPayload._msgId);
    if (this.seenMsgIds.size > 500) {
      const first = this.seenMsgIds.values().next().value;
      if (first) this.seenMsgIds.delete(first);
    }

    try {
      this.getChannel().postMessage(stampedPayload);
    } catch (e) {
      console.error('Error broadcasting payload:', e);
    }

    const isHighFreq =
      stampedPayload.type === 'MEDIA_STATUS' ||
      stampedPayload.type === 'CAMERA_RELAY_FRAME' ||
      stampedPayload.type === 'CAMERA_RELAY_REQUEST';

    // Also mirror non-high-frequency commands to localStorage so same-origin popup windows always receive them
    if (!isHighFreq) {
      try {
        localStorage.setItem('live_psalms_last_broadcast_v1', JSON.stringify(stampedPayload));
      } catch (e) {}
    }

    const ipc = getElectronIpc();
    if (ipc) {
      try {
        ipc.send('broadcast-payload', stampedPayload);
      } catch (e) {}
    } else if (!isHighFreq && typeof window !== 'undefined' && typeof fetch === 'function') {
      fetch('/api/broadcast', {
        method: 'POST',
        headers: this.lanHeaders({ 'Content-Type': 'application/json' }),
        body: JSON.stringify(stampedPayload)
      }).catch(() => {});
    }
  }

  public static requestInitialState() {
    this.postMessage({ type: 'REQUEST_INITIAL_STATE' });
  }

  public static subscribe(callback: (payload: BroadcastPayload) => void): () => void {
    const dispatchOnce = (data: any) => {
      if (!data || !data.type) return;
      if (data._msgId) {
        if (this.seenMsgIds.has(data._msgId)) return;
        this.seenMsgIds.add(data._msgId);
        if (this.seenMsgIds.size > 500) {
          const first = this.seenMsgIds.values().next().value;
          if (first) this.seenMsgIds.delete(first);
        }
      }
      callback(data as BroadcastPayload);
    };

    const channel = this.getChannel();
    const handler = (event: MessageEvent<BroadcastPayload>) => {
      if (event.data) {
        dispatchOnce(event.data);
      }
    };
    channel.addEventListener('message', handler);

    const storageHandler = (e: StorageEvent) => {
      if (e.key === 'live_psalms_last_broadcast_v1' && e.newValue) {
        try {
          const parsed = JSON.parse(e.newValue);
          dispatchOnce(parsed);
        } catch (err) {}
      }
    };
    if (typeof window !== 'undefined') {
      window.addEventListener('storage', storageHandler);
    }

    // Also subscribe to Electron IPC broadcast relay & network SSE if applicable
    const ipc = getElectronIpc();
    let ipcHandler: ((_evt: any, data: BroadcastPayload) => void) | null = null;
    if (ipc) {
      // The preload bridge strips Electron's event argument and forwards the
      // payload only, so the first parameter is the payload.
      ipcHandler = (data: BroadcastPayload) => {
        if (data) dispatchOnce(data);
      };
      ipc.on('broadcast-payload', ipcHandler);
    }

    let eventSource: EventSource | null = null;
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
    let disposed = false;

    const connectSse = () => {
      if (disposed || ipc || typeof window === 'undefined' || !window.location.search.includes('output=')) return;
      try {
        eventSource?.close();
        const token = this.lanToken();
        eventSource = new EventSource(`/api/events${token ? `?token=${encodeURIComponent(token)}` : ''}`);
        eventSource.onopen = () => {
          this.requestInitialState();
        };
        eventSource.onmessage = (evt) => {
          try {
            const parsed = JSON.parse(evt.data);
            if (parsed && parsed.type) {
              dispatchOnce(parsed);
            }
          } catch (e) {}
        };
        eventSource.onerror = () => {
          eventSource?.close();
          eventSource = null;
          if (!disposed && !reconnectTimer) {
            reconnectTimer = setTimeout(() => {
              reconnectTimer = null;
              connectSse();
            }, 2000);
          }
        };
      } catch (e) {}
    };
    connectSse();

    return () => {
      disposed = true;
      if (reconnectTimer) clearTimeout(reconnectTimer);
      channel.removeEventListener('message', handler);
      if (typeof window !== 'undefined') {
        window.removeEventListener('storage', storageHandler);
      }
      if (ipc && ipcHandler) {
        ipc.removeListener('broadcast-payload', ipcHandler);
      }
      if (eventSource) {
        eventSource.close();
      }
    };
  }

  /**
   * "Livestream on Audience" and the shared program feed are the same switch:
   * the audience shows the composite the stream is encoded from instead of a
   * second render of the scene.  The setting lives in AppSettings so the
   * operator button, the network links and the window mode cannot disagree.
   */
  private static mirrorProgram(): boolean {
    try {
      const raw = localStorage.getItem('live_psalms_app_settings_v1');
      if (!raw) return false;
      return Boolean(JSON.parse(raw)?.audienceShowBroadcast);
    } catch {
      return false;
    }
  }

  /** Applies the display mode after the setting itself has been saved. */
  public static setMirrorProgram(enabled: boolean): void {
    // Main needs it too, so the network display links request the feed.
    const ipc = getElectronIpc();
    if (ipc) {
      try {
        ipc.send('output-mirror-program', enabled);
      } catch {
        /* IPC unavailable after a reload */
      }
    }
    if (!enabled && isNativeProjectorOpen()) {
      void closeNativeProgramProjectors();
    }
    // Re-open any live window so it reloads in the new mode.
    if (this.isAudienceOpen()) this.openAudienceWindow();
    if (this.isLedOpen()) this.openLedWindow();
  }

  public static isMirrorProgramEnabled(): boolean {
    return this.mirrorProgram();
  }

  private static getMappedDisplayId(outputType: 'audience' | 'stage' | 'led' | 'multiview'): string | undefined {
    try {
      const raw = localStorage.getItem('live_psalms_app_settings_v1');
      if (!raw) return undefined;
      const parsed = JSON.parse(raw);
      return parsed?.outputDisplayMap?.[outputType];
    } catch {
      return undefined;
    }
  }

  private static getBrowserTargetBounds(outputType: 'audience' | 'stage' | 'led' | 'multiview', overrideDisplayId?: string): { x: number; y: number; width: number; height: number } | null {
    const displayId = overrideDisplayId || this.getMappedDisplayId(outputType);
    try {
      const raw = localStorage.getItem('live_psalms_detected_displays_v1');
      if (raw) {
        const list = JSON.parse(raw);
        if (Array.isArray(list) && list.length > 0) {
          let match: any = null;
          if (displayId && displayId !== 'auto') {
            match = list.find((d: any) => String(d.id) === String(displayId));
          }
          if (!match) {
            const externals = list.filter((d: any) => !d.isPrimary && !d.primary);
            const idx = outputType === 'audience' ? 0 : outputType === 'stage' ? 1 : outputType === 'led' ? 2 : 3;
            match = externals[idx] || externals[0] || list[0];
          }
          if (match?.bounds) {
            return {
              x: Number(match.bounds.x) || 0,
              y: Number(match.bounds.y) || 0,
              width: Number(match.bounds.width) || 1920,
              height: Number(match.bounds.height) || 1080
            };
          }
        }
      }
    } catch {}
    return null;
  }

  private static getBrowserDisplayFeatures(outputType: 'audience' | 'stage' | 'led' | 'multiview'): string {
    const b = this.getBrowserTargetBounds(outputType);
    if (b) {
      return `popup=yes,width=${b.width},height=${b.height},left=${b.x},top=${b.y},menubar=no,toolbar=no,location=no,status=no,scrollbars=no,resizable=yes`;
    }
    return 'popup=yes,width=1920,height=1080,left=0,top=0,menubar=no,toolbar=no,location=no,status=no,scrollbars=no,resizable=yes';
  }

  private static positionBrowserWindow(win: Window | null, outputType: 'audience' | 'stage' | 'led' | 'multiview', overrideDisplayId?: string) {
    if (!win || win.closed) return;
    const b = this.getBrowserTargetBounds(outputType, overrideDisplayId);
    if (!b) return;
    const applyPos = () => {
      if (win.closed) return;
      try {
        win.moveTo(b.x, b.y);
        win.resizeTo(b.width, b.height);
      } catch {}
    };
    applyPos();
    setTimeout(applyPos, 150);
  }

  public static moveOutputToDisplay(outputType: 'audience' | 'stage' | 'led' | 'multiview', displayId: string) {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.send('move-output-window', { outputType, displayId });
      return;
    }
    const win = outputType === 'audience' ? this.audienceWindow : outputType === 'stage' ? this.stageWindow : outputType === 'led' ? this.ledWindow : this.multiviewWindow;
    this.positionBrowserWindow(win, outputType, displayId);
  }

  // Launch or toggle Audience Output popout window
  public static openAudienceWindow() {
    const displayId = this.getMappedDisplayId('audience');
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      this.electronWindowStates.audience = true;
      if (this.mirrorProgram()) {
        if (isNativeProjectorOpenFor('audience')) {
          ipc.send('close-audience-window');
          return;
        }
        // OBS-style path: one native program texture, native projector window.
        // Fall back to the standard Electron feed only if this scene is not
        // supported by the native renderer yet.
        void openNativeProgramProjector(displayId, 'audience')
          .then(() => {
            if (this.electronWindowStates.audience) ipc.send('close-audience-window');
            else void closeNativeProgramProjectors();
          })
          .catch(() => {
            if (this.electronWindowStates.audience) {
              ipc.send('open-audience-window', { displayId, mirrorProgram: true });
            }
          });
        return;
      }
      ipc.send('open-audience-window', { displayId, mirrorProgram: false });
      return;
    }
    if (this.audienceWindow && !this.audienceWindow.closed) {
      this.audienceWindow.focus();
      return;
    }
    const url = `${window.location.origin}${window.location.pathname}?output=audience`;
    this.audienceWindow = window.open(
      url,
      'LivePsalmsAudienceOutput',
      this.getBrowserDisplayFeatures('audience')
    );
    this.positionBrowserWindow(this.audienceWindow, 'audience');
  }

  public static closeAudienceWindow() {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.send('close-audience-window');
      this.electronWindowStates.audience = false;
      if (isNativeProjectorOpenFor('audience')) void closeNativeProgramProjector('audience');
      return;
    }
    if (this.audienceWindow && !this.audienceWindow.closed) {
      this.audienceWindow.close();
    }
    this.audienceWindow = null;
  }

  public static toggleAudienceWindow(): boolean {
    if (this.isAudienceOpen()) {
      this.closeAudienceWindow();
      return false;
    }
    this.openAudienceWindow();
    return true;
  }

  // Launch or toggle Stage Display popout window
  public static openStageWindow() {
    const displayId = this.getMappedDisplayId('stage');
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      ipc.send('open-stage-window', { displayId });
      this.electronWindowStates.stage = true;
      return;
    }
    if (this.stageWindow && !this.stageWindow.closed) {
      this.stageWindow.focus();
      return;
    }
    const url = `${window.location.origin}${window.location.pathname}?output=stage`;
    this.stageWindow = window.open(
      url,
      'LivePsalmsStageDisplay',
      this.getBrowserDisplayFeatures('stage')
    );
    this.positionBrowserWindow(this.stageWindow, 'stage');
  }

  public static closeStageWindow() {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.send('close-stage-window');
      this.electronWindowStates.stage = false;
      return;
    }
    if (this.stageWindow && !this.stageWindow.closed) {
      this.stageWindow.close();
    }
    this.stageWindow = null;
  }

  public static toggleStageWindow(): boolean {
    if (this.isStageOpen()) {
      this.closeStageWindow();
      return false;
    }
    this.openStageWindow();
    return true;
  }

  // Launch or toggle LED Wall Output popout window
  public static openLedWindow() {
    const displayId = this.getMappedDisplayId('led');
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      this.electronWindowStates.led = true;
      if (this.mirrorProgram()) {
        if (isNativeProjectorOpenFor('led')) {
          ipc.send('close-led-window');
          return;
        }
        void openNativeProgramProjector(displayId, 'led')
          .then(() => {
            if (this.electronWindowStates.led) ipc.send('close-led-window');
            else void closeNativeProgramProjectors();
          })
          .catch(() => {
            if (this.electronWindowStates.led) {
              ipc.send('open-led-window', { displayId, mirrorProgram: true });
            }
          });
        return;
      }
      ipc.send('open-led-window', { displayId, mirrorProgram: false });
      return;
    }
    if (this.ledWindow && !this.ledWindow.closed) {
      this.ledWindow.focus();
      return;
    }
    const url = `${window.location.origin}${window.location.pathname}?output=led`;
    this.ledWindow = window.open(
      url,
      'LivePsalmsLedOutput',
      this.getBrowserDisplayFeatures('led')
    );
    this.positionBrowserWindow(this.ledWindow, 'led');
  }

  public static closeLedWindow() {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.send('close-led-window');
      this.electronWindowStates.led = false;
      if (isNativeProjectorOpenFor('led')) void closeNativeProgramProjector('led');
      return;
    }
    if (this.ledWindow && !this.ledWindow.closed) {
      this.ledWindow.close();
    }
    this.ledWindow = null;
  }

  public static toggleLedWindow(): boolean {
    if (this.isLedOpen()) {
      this.closeLedWindow();
      return false;
    }
    this.openLedWindow();
    return true;
  }

  // Standalone multiview output: its own Electron renderer/window/display.
  public static openMultiviewWindow() {
    const displayId = this.getMappedDisplayId('multiview');
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      ipc.send('open-multiview-window', { displayId });
      this.electronWindowStates.multiview = true;
      return;
    }
    if (this.multiviewWindow && !this.multiviewWindow.closed) {
      this.multiviewWindow.focus();
      return;
    }
    const url = `${window.location.origin}${window.location.pathname}?output=multiview`;
    this.multiviewWindow = window.open(
      url,
      'LivePsalmsMultiviewOutput',
      this.getBrowserDisplayFeatures('multiview')
    );
    this.positionBrowserWindow(this.multiviewWindow, 'multiview');
  }

  public static closeMultiviewWindow() {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.send('close-multiview-window');
      this.electronWindowStates.multiview = false;
      return;
    }
    if (this.multiviewWindow && !this.multiviewWindow.closed) this.multiviewWindow.close();
    this.multiviewWindow = null;
  }

  public static toggleMultiviewWindow(): boolean {
    if (this.isMultiviewOpen()) {
      this.closeMultiviewWindow();
      return false;
    }
    this.openMultiviewWindow();
    return true;
  }

  // ── Direct OBS Studio Integration (No Browser/Window Capture Required) ──
  private static obsWs: WebSocket | null = null;
  private static obsConnected = false;
  private static obsStatusListeners = new Set<(connected: boolean, error?: string) => void>();
  private static lastObsData: {
    title?: string;
    content?: string;
    subtitle?: string;
    ticker?: string;
    isBlack?: boolean;
    isClear?: boolean;
  } = {};

  public static isObsConnected(): boolean {
    return this.obsConnected;
  }

  /** Master switch for the OBS integration, shared with the desktop bridge. */
  public static isObsEnabled(): boolean {
    try {
      return localStorage.getItem('live_psalms_obs_enabled') !== 'false';
    } catch {
      return true;
    }
  }

  /**
   * Turns the OBS integration on or off: persists the choice locally, tells
   * the main process (which owns the real connection and its restart probe),
   * and drops the dev-server socket when disabling.
   */
  public static async setObsEnabled(enabled: boolean): Promise<void> {
    try {
      localStorage.setItem('live_psalms_obs_enabled', String(enabled));
    } catch {
      /* storage unavailable */
    }
    if (!enabled) {
      this.closeRendererObsSocket();
      this.notifyObsStatus(false);
    }
    const ipc = getElectronIpc();
    if (ipc) {
      try {
        await ipc.invoke('obs-set-enabled', enabled);
      } catch {
        /* the integration is optional */
      }
    }
  }

  public static onObsStatusChange(cb: (connected: boolean, error?: string) => void): () => void {
    this.obsStatusListeners.add(cb);
    return () => this.obsStatusListeners.delete(cb);
  }

  private static notifyObsStatus(connected: boolean, error?: string) {
    this.obsConnected = connected;
    this.obsStatusListeners.forEach(cb => cb(connected, error));
  }

  private static async computeObsAuthResponse(password: string, salt: string, challenge: string): Promise<string> {
    const enc = new TextEncoder();
    const secretBuf = await crypto.subtle.digest('SHA-256', enc.encode(password + salt));
    const secretB64 = btoa(String.fromCharCode(...new Uint8Array(secretBuf)));
    const authBuf = await crypto.subtle.digest('SHA-256', enc.encode(secretB64 + challenge));
    return btoa(String.fromCharCode(...new Uint8Array(authBuf)));
  }

  /** Display/control token supplied in the LAN URL (?token=...). */
  private static lanToken(): string {
    try {
      return new URL(window.location.href).searchParams.get('token') || '';
    } catch {
      return '';
    }
  }

  /** Headers for the token-authenticated LAN endpoints. */
  private static lanHeaders(extra: Record<string, string> = {}): Record<string, string> {
    const token = this.lanToken();
    return token ? { ...extra, 'X-LP-Token': token } : { ...extra };
  }

  /** Closes only the renderer-side socket (used before reconnecting). */
  private static closeRendererObsSocket() {
    if (!this.obsWs) return;
    try {
      this.sendObsSetInputSettings('LivePsalms_Slide', { text: '' });
      this.sendObsSetInputSettings('LivePsalms_Title', { text: '' });
      this.sendObsSetInputSettings('LivePsalms_Ticker', { text: '' });
      this.obsWs.close();
    } catch {
      /* already closed */
    }
    this.obsWs = null;
  }

  public static connectObsWebSocket(url?: string, password = '') {
    if (!this.isObsEnabled()) {
      this.notifyObsStatus(false, 'The OBS integration is disabled in Settings.');
      return;
    }
    const defaultHost = typeof window !== 'undefined' && window.location.hostname ? window.location.hostname : '127.0.0.1';
    const targetUrl = url || localStorage.getItem('live_psalms_obs_ws_url') || `ws://${defaultHost}:4455`;
    const targetPw = password || localStorage.getItem('live_psalms_obs_ws_pw') || '';

    this.closeRendererObsSocket();

    // In the desktop app the main process owns the one OBS connection: it can
    // authenticate, reconnect with backoff and validate responses.  Opening a
    // second WebSocket here would race with it and duplicate source updates.
    const ipc = getElectronIpc();
    if (ipc) {
      ipc
        .invoke('obs-connect', { url: targetUrl, password: targetPw })
        .then((result: { connected?: boolean; error?: string }) => {
          if (result?.connected) {
            this.notifyObsStatus(true);
            this.syncObsDirectOutput(this.lastObsData);
          } else {
            this.notifyObsStatus(false, result?.error || 'OBS did not accept the connection.');
          }
        })
        .catch((error: Error) => this.notifyObsStatus(false, error?.message));
      return;
    }

    // Browser dev server: use the same bridge through the Vite middleware.
    if (typeof window !== 'undefined' && typeof fetch === 'function') {
      fetch('/api/obs/connect', {
        method: 'POST',
        headers: this.lanHeaders({ 'Content-Type': 'application/json' }),
        body: JSON.stringify({ url: targetUrl, password: targetPw })
      })
        .then(r => r.json())
        .then(res => {
          if (res?.connected) {
            this.notifyObsStatus(true);
            this.syncObsDirectOutput(this.lastObsData);
          }
        })
        .catch(() => {});
      // The Vite middleware owns the socket and source provisioning.  Opening
      // a renderer-side WebSocket as well would duplicate the connection and
      // its message listeners.
      return;
    }

    try {
      const ws = new WebSocket(targetUrl);
      this.obsWs = ws;

      ws.onmessage = async (event) => {
        try {
          const msg = JSON.parse(event.data);
          // OpCode 0 = Hello from OBS WebSocket v5
          if (msg.op === 0) {
            const auth = msg.d?.authentication;
            let authString: string | undefined;
            if (auth && auth.challenge && auth.salt) {
              authString = await this.computeObsAuthResponse(targetPw, auth.salt, auth.challenge);
            }
            // Send OpCode 1 = Identify
            ws.send(JSON.stringify({
              op: 1,
              d: {
                rpcVersion: 1,
                ...(authString ? { authentication: authString } : {})
              }
            }));
          } else if (msg.op === 2) {
            // OpCode 2 = Identified (Connected!)
            this.notifyObsStatus(true);
            this.ensureObsTextSources();
          }
        } catch (e) {}
      };

      ws.onerror = () => {
        // Only report error if the server-side bridge is also not connected
        setTimeout(() => {
          if (!this.obsConnected) {
            this.notifyObsStatus(false, 'Could not connect to OBS WebSocket. Make sure OBS Studio WebSocket Server (Tools → WebSocket Server Settings) is enabled.');
          }
        }, 600);
      };

      ws.onclose = () => {};
    } catch (err: any) {
      if (!this.obsConnected) {
        this.notifyObsStatus(false, err?.message || 'Invalid WebSocket URL');
      }
    }
  }

  public static disconnectObsWebSocket() {
    const ipc = getElectronIpc();
    if (ipc) {
      ipc.invoke('obs-disconnect').catch(() => {});
    } else if (typeof window !== 'undefined' && typeof fetch === 'function') {
      fetch('/api/obs/disconnect', { method: 'POST', headers: this.lanHeaders() }).catch(() => {});
    }
    this.closeRendererObsSocket();
    this.notifyObsStatus(false);
  }

  private static sendObsRequest(requestType: string, requestData: any = {}) {
    if (!this.obsWs || this.obsWs.readyState !== WebSocket.OPEN) return;
    this.obsWs.send(JSON.stringify({
      op: 6,
      d: {
        requestType,
        requestId: `lp-${Date.now()}-${Math.random().toString(36).substring(2, 6)}`,
        requestData
      }
    }));
  }

  private static sendObsSetInputSettings(inputName: string, inputSettings: any) {
    this.sendObsRequest('SetInputSettings', {
      inputName,
      inputSettings,
      overlay: true
    });
  }

  public static ensureObsTextSources() {
    if (!this.obsWs || this.obsWs.readyState !== WebSocket.OPEN) return;
    // Query current program scene so we can auto-create LivePsalms_Slide if needed
    const reqId = `scene-${Date.now()}`;
    let timeout: ReturnType<typeof setTimeout> | null = null;
    const cleanup = () => {
      if (timeout !== null) clearTimeout(timeout);
      timeout = null;
      this.obsWs?.removeEventListener('message', listener);
    };
    const listener = (evt: MessageEvent) => {
      try {
        const msg = JSON.parse(evt.data);
        if (msg.op === 7 && msg.d?.requestId === reqId && msg.d?.requestStatus?.result) {
          const sceneName = msg.d.responseData?.currentProgramSceneName;
          if (sceneName) {
            const hidden = !!(this.lastObsData.isBlack || this.lastObsData.isClear);
            const titleText = hidden ? '' : (this.lastObsData.title || '');
            const bodyText = hidden ? '' : (this.lastObsData.content || '');
            const subText = hidden ? '' : (this.lastObsData.subtitle || '');
            const slideBodyText = [bodyText, subText].filter(Boolean).join('\n');
            const tickerText = hidden ? '' : (this.lastObsData.ticker || '');

            // Try both FreeType2 (Linux/macOS/Windows) and GDI+ (Windows) text sources
            ['text_gdiplus_v2', 'text_ft2_source_v2'].forEach(inputKind => {
              this.sendObsRequest('CreateInput', {
                sceneName,
                inputName: 'LivePsalms_Slide',
                inputKind,
                inputSettings: {
                  text: slideBodyText,
                  font: { face: 'Sans Serif', size: 48, flags: 1, style: 'Bold' },
                  word_wrap: true,
                  custom_width: 1600,
                  drop_shadow: true,
                  outline: true
                },
                sceneItemEnabled: false
              });
              this.sendObsRequest('CreateInput', {
                sceneName,
                inputName: 'LivePsalms_Title',
                inputKind,
                inputSettings: {
                  text: titleText,
                  font: { face: 'Sans Serif', size: 36, flags: 1, style: 'Bold' },
                  word_wrap: true,
                  custom_width: 1600,
                  drop_shadow: true,
                  outline: true
                },
                sceneItemEnabled: false
              });
              this.sendObsRequest('CreateInput', {
                sceneName,
                inputName: 'LivePsalms_Ticker',
                inputKind,
                inputSettings: {
                  text: tickerText,
                  font: { face: 'Sans Serif', size: 32, flags: 1, style: 'Bold' },
                  word_wrap: true,
                  custom_width: 1600,
                  drop_shadow: true,
                  outline: true
                },
                sceneItemEnabled: false
              });
            });

            // Also update existing sources if they already exist
            setTimeout(() => {
              this.syncObsDirectOutput(this.lastObsData);
            }, 300);
          }
          cleanup();
        }
      } catch (e) {}
    };
    this.obsWs.addEventListener('message', listener);
    // Never leave a request listener behind when OBS does not answer.
    timeout = setTimeout(cleanup, 3000);
    this.obsWs.send(JSON.stringify({
      op: 6,
      d: {
        requestType: 'GetCurrentProgramScene',
        requestId: reqId
      }
    }));
  }

  public static syncObsDirectOutput(data: {
    title?: string;
    content?: string;
    subtitle?: string;
    ticker?: string;
    isBlack?: boolean;
    isClear?: boolean;
  }) {
    this.lastObsData = data;
    // The desktop app owns OBS in the main process: write the Read-from-file
    // text and push the same data over the single WebSocket connection there.
    const ipc = getElectronIpc();
    if (ipc) {
      try {
        ipc.send('write-obs-files', data);
        ipc.invoke('obs-sync', data).catch(() => {});
      } catch {
        /* IPC not available after a reload */
      }
      return;
    }

    // Browser dev server: write files and let the Vite bridge talk to OBS.
    if (typeof window !== 'undefined' && typeof fetch === 'function') {
      fetch('/api/obs/sync', {
        method: 'POST',
        headers: this.lanHeaders({ 'Content-Type': 'application/json' }),
        body: JSON.stringify(data)
      }).catch(() => {});
      return;
    }

    // Direct WebSocket (browser only), when the dev bridge is unavailable.
    if (this.obsConnected && this.obsWs && this.obsWs.readyState === WebSocket.OPEN) {
      const hidden = !!(data.isBlack || data.isClear);
      const titleText = hidden ? '' : (data.title || '');
      const bodyText = hidden ? '' : (data.content || '');
      const subText = hidden ? '' : (data.subtitle || '');
      const slideBodyText = [bodyText, subText].filter(Boolean).join('\n');
      const tickerText = hidden ? '' : (data.ticker || '');

      this.sendObsSetInputSettings('LivePsalms_Slide', { text: slideBodyText });
      this.sendObsSetInputSettings('LivePsalms_Title', { text: titleText });
      this.sendObsSetInputSettings('LivePsalms_Ticker', { text: tickerText });
    }
  }

  public static isAudienceOpen(): boolean {
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      return this.electronWindowStates.audience;
    }
    return !!(this.audienceWindow && !this.audienceWindow.closed);
  }

  public static isStageOpen(): boolean {
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      return this.electronWindowStates.stage;
    }
    return !!(this.stageWindow && !this.stageWindow.closed);
  }

  public static isLedOpen(): boolean {
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      return this.electronWindowStates.led;
    }
    return !!(this.ledWindow && !this.ledWindow.closed);
  }

  public static isMultiviewOpen(): boolean {
    const ipc = getElectronIpc();
    if (ipc) {
      this.initIpcStatusPolling();
      return this.electronWindowStates.multiview;
    }
    return !!(this.multiviewWindow && !this.multiviewWindow.closed);
  }
}
