/**
 * Audio confidence monitoring: routes the selected input to an output device so
 * the operator can hear what is going to air.
 */

import { rawAudioConstraints } from './audioConstraints';

export interface MonitorSettings {
  enabled: boolean;
  outputDeviceId: string;
  volume: number;
}

const STORAGE_KEY = 'live_psalms_audio_monitor_v1';
export const MONITOR_SETTINGS_EVENT = 'live-psalms-monitor-settings';

export const DEFAULT_MONITOR: MonitorSettings = { enabled: false, outputDeviceId: '', volume: 0.7 };

export function loadMonitorSettings(): MonitorSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return { ...DEFAULT_MONITOR };
    const parsed = JSON.parse(raw) as Partial<MonitorSettings>;
    return {
      enabled: Boolean(parsed.enabled),
      outputDeviceId: parsed.outputDeviceId || '',
      volume: typeof parsed.volume === 'number' ? Math.max(0, Math.min(1, parsed.volume)) : DEFAULT_MONITOR.volume
    };
  } catch {
    return { ...DEFAULT_MONITOR };
  }
}

export function saveMonitorSettings(settings: MonitorSettings) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
  } catch {
    /* storage unavailable */
  }
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new CustomEvent(MONITOR_SETTINGS_EVENT, { detail: { ...settings } }));
  }
}

class AudioOutputMonitor {
  private context: AudioContext | null = null;
  private stream: MediaStream | null = null;
  private streamOwned = false;
  private gain: GainNode | null = null;
  private signature = '';
  private sceneStream: MediaStream | null = null;
  private monitoredSceneTrack: MediaStreamTrack | null = null;
  private lastApply: {
    settings: MonitorSettings;
    inputDeviceId: string;
    inputGain: number;
    inputMuted: boolean;
    inputSource: 'device' | 'program' | 'silent';
  } | null = null;
  private applyToken = 0;

  /**
   * The same scene mix the encoder and meters consume. Updating it re-applies
   * the stored monitor settings; only microphone streams we opened ourselves
   * are ever stopped.
   */
  setSceneStream(stream: MediaStream | null) {
    if (this.sceneStream === stream) return;
    this.sceneStream = stream;
    if (this.lastApply?.settings.enabled && this.lastApply.inputSource === 'program') {
      const last = this.lastApply;
      void this.apply(last.settings, last.inputDeviceId, last.inputGain, last.inputMuted, last.inputSource);
    }
  }

  private liveSceneTrack(): MediaStreamTrack | null {
    const tracks = this.sceneStream?.getAudioTracks() || [];
    return tracks.find(track => track.readyState === 'live') || null;
  }

  async apply(
    settings: MonitorSettings,
    inputDeviceId: string,
    inputGain = 1,
    inputMuted = false,
    inputSource: 'device' | 'program' | 'silent' = 'device'
  ) {
    const token = ++this.applyToken;
    this.lastApply = {
      settings: { ...settings },
      inputDeviceId,
      inputGain,
      inputMuted,
      inputSource
    };
    if (!settings.enabled || inputSource === 'silent') {
      this.stopAudio();
      return;
    }
    const effectiveGain = inputMuted ? 0 : Math.max(0, settings.volume * inputGain);
    // Only Programme-audio mode follows the scene mix. An explicit
    // Microphone / line selection must monitor that physical input.
    const sceneTrack = inputSource === 'program' ? this.liveSceneTrack() : null;
    const signature = `${sceneTrack ? 'scene' : `device:${inputDeviceId}`}|${settings.outputDeviceId}`;
    if (this.context && this.signature === signature) {
      if (this.gain) {
        this.gain.gain.setTargetAtTime(effectiveGain, this.context.currentTime, 0.015);
      }
      if (this.monitoredSceneTrack === sceneTrack) return;
    }
    this.stopAudio();
    try {
      let stream = sceneTrack ? this.sceneStream : null;
      let owned = false;
      if (!stream) {
        stream = await navigator.mediaDevices.getUserMedia({
          audio: rawAudioConstraints(inputDeviceId || undefined),
          video: false
        });
        owned = true;
      }
      if (token !== this.applyToken) {
        if (owned) stream.getTracks().forEach(track => track.stop());
        return;
      }
      const context = new AudioContext({ sampleRate: 48000 });
      if (typeof (context as unknown as { setSinkId?: (id: string) => Promise<void> }).setSinkId === 'function' && settings.outputDeviceId) {
        await (context as unknown as { setSinkId: (id: string) => Promise<void> }).setSinkId(settings.outputDeviceId);
      }
      if (token !== this.applyToken) {
        if (owned) stream.getTracks().forEach(track => track.stop());
        await context.close().catch(() => {});
        return;
      }
      const source = context.createMediaStreamSource(stream);
      const gain = context.createGain();
      gain.gain.value = effectiveGain;
      source.connect(gain);
      gain.connect(context.destination);
      if (context.state === 'suspended') void context.resume();
      this.stream = stream;
      this.streamOwned = owned;
      this.context = context;
      this.gain = gain;
      this.signature = signature;
      this.monitoredSceneTrack = sceneTrack;
    } catch {
      if (token === this.applyToken) this.stopAudio();
    }
  }

  private stopAudio() {
    if (this.streamOwned) this.stream?.getTracks().forEach(track => track.stop());
    void this.context?.close().catch(() => {});
    this.stream = null;
    this.streamOwned = false;
    this.context = null;
    this.gain = null;
    this.signature = '';
    this.monitoredSceneTrack = null;
  }

  stop() {
    this.applyToken += 1;
    this.lastApply = null;
    this.stopAudio();
  }
}

export const audioOutputMonitor = new AudioOutputMonitor();
