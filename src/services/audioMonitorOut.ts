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
  private deviceGain: GainNode | null = null;
  private programmeGain: GainNode | null = null;
  private signature = '';
  private sceneStream: MediaStream | null = null;
  private monitoredSceneTrack: MediaStreamTrack | null = null;
  private lastApply: {
    settings: MonitorSettings;
    inputDeviceId: string;
    inputGain: number;
    inputMuted: boolean;
    inputSource: 'mix' | 'device' | 'program' | 'silent';
    inputProgrammeGain: number;
    inputProgrammeMuted: boolean;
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
    if (
      this.lastApply?.settings.enabled &&
      (this.lastApply.inputSource === 'program' || this.lastApply.inputSource === 'mix')
    ) {
      const last = this.lastApply;
      void this.apply(
        last.settings,
        last.inputDeviceId,
        last.inputGain,
        last.inputMuted,
        last.inputSource,
        last.inputProgrammeGain,
        last.inputProgrammeMuted
      );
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
    inputSource: 'mix' | 'device' | 'program' | 'silent' = 'device',
    inputProgrammeGain = 1,
    inputProgrammeMuted = false
  ) {
    const token = ++this.applyToken;
    this.lastApply = {
      settings: { ...settings },
      inputDeviceId,
      inputGain,
      inputMuted,
      inputSource,
      inputProgrammeGain,
      inputProgrammeMuted
    };
    if (!settings.enabled || inputSource === 'silent') {
      this.stopAudio();
      return;
    }
    const wantsDevice = inputSource === 'device' || inputSource === 'mix';
    const wantsProgramme = inputSource === 'program' || inputSource === 'mix';
    const sceneTrack = wantsProgramme ? this.liveSceneTrack() : null;
    // Programme-only mode falls back to the microphone when there is no scene
    // mix yet, preserving the existing confidence-monitor behaviour.
    const needsDevice = wantsDevice || (inputSource === 'program' && !sceneTrack);
    const signature = `${inputSource}|${inputDeviceId}|${settings.outputDeviceId}`;
    if (this.context && this.signature === signature) {
      if (this.gain) {
        this.gain.gain.setTargetAtTime(settings.volume, this.context.currentTime, 0.015);
      }
      if (this.deviceGain) {
        this.deviceGain.gain.setTargetAtTime(
          inputMuted ? 0 : Math.max(0, inputGain),
          this.context.currentTime,
          0.015
        );
      }
      if (this.programmeGain) {
        this.programmeGain.gain.setTargetAtTime(
          inputProgrammeMuted ? 0 : Math.max(0, inputProgrammeGain),
          this.context.currentTime,
          0.015
        );
      }
      if (this.monitoredSceneTrack === sceneTrack) return;
    }
    this.stopAudio();
    try {
      let deviceStream: MediaStream | null = null;
      let owned = false;
      if (needsDevice) {
        try {
          deviceStream = await navigator.mediaDevices.getUserMedia({
            audio: rawAudioConstraints(inputDeviceId || undefined),
            video: false
          });
          owned = true;
        } catch (error) {
          // In combined mode the programme channel can keep playing while the
          // microphone is unavailable.
          if (!(inputSource === 'mix' && sceneTrack)) throw error;
        }
      }
      if (token !== this.applyToken) {
        if (owned) deviceStream?.getTracks().forEach(track => track.stop());
        return;
      }
      const context = new AudioContext({ sampleRate: 48000 });
      if (typeof (context as unknown as { setSinkId?: (id: string) => Promise<void> }).setSinkId === 'function' && settings.outputDeviceId) {
        await (context as unknown as { setSinkId: (id: string) => Promise<void> }).setSinkId(settings.outputDeviceId);
      }
      if (token !== this.applyToken) {
        if (owned) deviceStream?.getTracks().forEach(track => track.stop());
        await context.close().catch(() => {});
        return;
      }
      // Master volume → output destination. Input channels retain their own
      // gain/mute so microphone and programme audio can be balanced together.
      const gain = context.createGain();
      gain.gain.value = settings.volume;
      gain.connect(context.destination);
      let connected = 0;
      if (deviceStream) {
        const deviceGain = context.createGain();
        deviceGain.gain.value = inputMuted ? 0 : Math.max(0, inputGain);
        const source = context.createMediaStreamSource(deviceStream);
        source.connect(deviceGain);
        deviceGain.connect(gain);
        this.deviceGain = deviceGain;
        connected += 1;
      }
      if (sceneTrack && this.sceneStream) {
        const programmeGain = context.createGain();
        programmeGain.gain.value = inputProgrammeMuted ? 0 : Math.max(0, inputProgrammeGain);
        const source = context.createMediaStreamSource(this.sceneStream);
        source.connect(programmeGain);
        programmeGain.connect(gain);
        this.programmeGain = programmeGain;
        connected += 1;
      }
      if (connected === 0) throw new Error('No audio input is available.');
      if (context.state === 'suspended') void context.resume();
      this.stream = deviceStream || this.sceneStream;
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
    this.deviceGain = null;
    this.programmeGain = null;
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
