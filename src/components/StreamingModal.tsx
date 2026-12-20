/**
 * StreamingModal — Live stream & record Broadcast Scenes to YouTube, Twitch, or Facebook Live.
 * Powered by the Native C Broadcast Engine (native/live_psalms_engine.c) and WebCodecs / FFmpeg CBR,
 * capturing the live Broadcast Scene canvas (canvas[data-scene-role="broadcast"]) with real-time telemetry.
 */
import React, { useState, useEffect, useRef } from 'react';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from './ui/dialog';
import { Button } from './ui/button';
import { Input } from './ui/input';
import { Field, FieldGroup } from './ui/field';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select';
import { Tabs, TabsList, TabsTrigger } from './ui/tabs';
import { Badge } from './ui/badge';
import { ListHeader } from './ui/primitives';
import { Switch } from './ui/switch';
import { Slider } from './ui/slider';
import { Label } from './ui/label';
import { useAudioSettings } from '../hooks/useAudio';
import { streamStatus, type StreamStats } from '../services/streamStatus';
import { notifyBroadcastResolutionChange } from '../services/broadcastOutput';
import { getActiveScene, useSceneLibrary } from '../scene/store';
import {
  getSceneAudioStream,
  getSceneAudioTracks,
  sceneAudioInputOptions,
  subscribeSceneAudio
} from '../scene/sceneAudio';
import { WebCodecsStreamer } from '../services/webcodecsStreamer';
import { BroadcastManager } from '../services/broadcastManager';
import { AudioInputGraph } from '../services/audioInputGraph';
import {
  AdaptiveBitrateController,
  MAX_RECONNECT_ATTEMPTS,
  reconnectDelayMs
} from '../services/streamRecovery';
import {
  MediaTransportSender,
  RecorderPacketPump,
  stopMediaRecorder
} from '../services/mediaTransportSender';
import { loadMonitorSettings, saveMonitorSettings, MonitorSettings } from '../services/audioMonitorOut';
import { getSceneCanvas } from '../services/sceneCanvas';
import type { Slide, Theme } from '../types/presentation';
import { getElectronIpc } from '../services/electronBridge';

// Platform configurations
const PLATFORMS = {
  youtube: {
    id: 'youtube',
    name: 'YouTube Live',
    rtmpBase: 'rtmp://a.rtmp.youtube.com/live2',
    keyPlaceholder: 'xxxx-xxxx-xxxx-xxxx-xxxx',
    keyHelp: 'YouTube Studio → Go Live → Stream key',
    docsUrl: 'https://support.google.com/youtube/answer/2907883',
    quality: '1080p' as const,
  },
  twitch: {
    id: 'twitch',
    name: 'Twitch',
    rtmpBase: 'rtmp://live.twitch.tv/live',
    keyPlaceholder: 'live_xxxxxxxxxxxxxxxxxxxxxxxxxx',
    keyHelp: 'Twitch Dashboard → Settings → Stream → Primary stream key',
    docsUrl: 'https://dashboard.twitch.tv/u/YOUR_USERNAME/settings/stream',
    quality: '720p60' as const,
  },
  facebook: {
    id: 'facebook',
    name: 'Facebook Live',
    rtmpBase: 'rtmps://live-api-s.facebook.com:443/rtmp',
    keyPlaceholder: 'FB-xxxxxxxxxxxxxxxxxxxx-x-xxxxxxxxxx',
    keyHelp: 'Facebook → Create a live video → Use stream key',
    docsUrl: 'https://www.facebook.com/live/producer',
    quality: '720p' as const,
  },
} as const;

type PlatformId = keyof typeof PLATFORMS;

const QUALITY_OPTIONS = [
  { label: '1080p 60fps', value: '1080p60', bitrate: 4500, res: '1920x1080', fps: 60 },
  { label: '1080p 30fps', value: '1080p', bitrate: 3500, res: '1920x1080', fps: 30 },
  { label: '720p 60fps', value: '720p60', bitrate: 3500, res: '1280x720', fps: 60 },
  { label: '720p 30fps', value: '720p', bitrate: 2500, res: '1280x720', fps: 30 },
  { label: '480p 30fps', value: '480p', bitrate: 1500, res: '854x480', fps: 30 },
];

interface StreamKey {
  key: string;
  customRtmp: string;
  quality: string;
}

interface StreamingModalProps {
  isOpen: boolean;
  onClose: () => void;
  liveSlide?: Slide | null;
  theme?: Theme;
  countdownSeconds?: number;
  onOpenBroadcastDock?: () => void;
}

function getIpc() {
  return getElectronIpc();
}

/** Log lines carry their own level marker; colour is state, never decoration. */
function logLineClass(line: string): string {
  if (line.startsWith('✅')) return 'text-success';
  if (line.startsWith('❌')) return 'text-destructive';
  if (line.startsWith('⚠')) return 'text-warning';
  if (line.startsWith('▶') || line.startsWith('[C Engine]')) return 'text-foreground';
  return 'text-muted-foreground';
}

export interface StreamingModalHandle {
  start: () => Promise<boolean>;
  stop: () => Promise<void>;
}

export const StreamingModal = React.forwardRef<StreamingModalHandle, StreamingModalProps>(function StreamingModal(
  { isOpen, onClose, onOpenBroadcastDock },
  ref
) {
  const [activePlatform, setActivePlatform] = useState<PlatformId>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_active_stream_platform') as PlatformId | null;
      return saved && saved in PLATFORMS ? saved : 'youtube';
    } catch {
      return 'youtube';
    }
  });
  const [streamKeys, setStreamKeys] = useState<Record<PlatformId, StreamKey>>(() => {
    try {
      return JSON.parse(localStorage.getItem('live_psalms_stream_keys_v1') || '{}');
    } catch { return {} as any; }
  });
  // The broadcast scene canvas follows the selected stream quality.
  React.useEffect(() => {
    try {
      localStorage.setItem('live_psalms_active_stream_platform', activePlatform);
    } catch {}
    notifyBroadcastResolutionChange();
  }, [activePlatform, streamKeys]);

  const [isStreaming, setIsStreaming] = useState(false);
  const [isRecording, setIsRecording] = useState(false);
  const [lastRecordPath, setLastRecordPath] = useState<string>('');
  const [streamingPlatform, setStreamingPlatform] = useState<PlatformId | null>(null);
  const [streamStartTime, setStreamStartTime] = useState<Date | null>(null);
  const [elapsed, setElapsed] = useState('00:00:00');
  const [ffmpegStatus, setFfmpegStatus] = useState<'checking' | 'available' | 'missing' | 'desktop'>('checking');
  const [ffmpegInfo, setFfmpegInfo] = useState<{ path?: string | null; version?: string | null; error?: string | null } | null>(null);
  const [nativeEngine, setNativeEngine] = useState<{ available: boolean; version?: string; cores?: number; v4l2?: boolean; alsa?: boolean } | null>(null);
  const [nativeBench, setNativeBench] = useState<{ fps: number; throughputMBps: number; elapsedMs: number } | null>(null);
  const [streamLog, setStreamLog] = useState<string[]>([]);
  const [showKey, setShowKey] = useState<Record<string, boolean>>({});
  const [copied, setCopied] = useState<string | null>(null);
  const [audio, updateAudio] = useAudioSettings();
  const audioSettingsRef = React.useRef(audio);
  audioSettingsRef.current = audio;
  const [audioDevices, setAudioDevices] = useState<MediaDeviceInfo[]>([]);
  const [lutPath, setLutPath] = useState<string>(() => localStorage.getItem('live_psalms_stream_lut') || '');
  const [encoder, setEncoder] = useState<string>(() => localStorage.getItem('live_psalms_stream_encoder') || 'libx264');
  const [engine, setEngine] = useState<'native-c' | 'stable' | 'copy' | 'webcodecs'>(() => {
    const stored = localStorage.getItem('live_psalms_stream_engine');
    return stored === 'copy' || stored === 'webcodecs' || stored === 'stable' || stored === 'native-c'
      ? stored
      : 'native-c';
  });
  const [audioDelayMs, setAudioDelayMs] = useState<number>(() => Number(localStorage.getItem('live_psalms_audio_delay_ms') || 0));
  const [monitor, setMonitor] = useState<MonitorSettings>(() => loadMonitorSettings());
  const [outputDevices, setOutputDevices] = useState<MediaDeviceInfo[]>([]);

  const sceneLibrary = useSceneLibrary();
  const activeScene = getActiveScene(sceneLibrary);

  const recorderRef = useRef<MediaRecorder | null>(null);
  const localRecRecorderRef = useRef<MediaRecorder | null>(null);
  const recordingAudioGraphRef = useRef<AudioInputGraph | null>(null);
  const sceneStreamRef = useRef<MediaStream | null>(null);
  const audioGraphRef = useRef<AudioInputGraph | null>(null);
  const streamSendersRef = useRef<MediaTransportSender[]>([]);
  const streamRecorderPumpRef = useRef<RecorderPacketPump | null>(null);
  const recordingRecorderPumpRef = useRef<RecorderPacketPump | null>(null);
  const recordingSenderRef = useRef<MediaTransportSender | null>(null);
  const stopCapturePromiseRef = useRef<Promise<void> | null>(null);

  React.useEffect(() => {
    // Live gain/mute for both encoder paths. The A/V delay is applied once by
    // the encoder backend (native audio filter or WebCodecs' timestamped
    // FFmpeg input), so the capture graph never delays samples twice.
    audioGraphRef.current?.setOptions({
      gain: audio.gain,
      muted: audio.muted,
      sceneGain: audio.programmeGain,
      sceneMuted: audio.programmeMuted,
      delayMs: 0
    });
  }, [audio.gain, audio.muted, audio.programmeGain, audio.programmeMuted, audioDelayMs, engine]);
  React.useEffect(() => {
    const syncSceneAudio = () => {
      const graph = audioGraphRef.current;
      if (!graph) return;
      const sceneStream = getSceneAudioStream();
      // A non-null scene stream takes over. When all scene media/inputs are
      // removed or disabled, the selected microphone resumes immediately
      // instead of leaving the encoder on a track that may have ended with
      // the old scene canvas.
      const settings = audioSettingsRef.current;
      const nextOptions = sceneAudioInputOptions(sceneStream, settings);
      if (nextOptions) {
        graph.setOptions({
          ...nextOptions,
          gain: settings.gain,
          muted: settings.muted,
          sceneGain: settings.programmeGain,
          sceneMuted: settings.programmeMuted,
          delayMs: 0
        });
      }
    };
    const unsubscribe = subscribeSceneAudio(syncSceneAudio);
    syncSceneAudio();
    return unsubscribe;
  }, []);
  const streamerRef = useRef<WebCodecsStreamer | null>(null);
  const adaptiveBitrateRef = useRef<AdaptiveBitrateController | null>(null);
  const adaptiveKbpsRef = useRef<number | null>(null);
  const broadcastManagerRef = useRef<BroadcastManager | null>(null);
  const framePumpRef = useRef<number | null>(null);
  const reconnectAttemptRef = useRef(0);
  const reconnectTimerRef = useRef<number | null>(null);
  const manualStopRef = useRef(false);
  const startStreamRef = useRef<((reconnecting?: boolean) => Promise<boolean>) | null>(null);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const ipc = getIpc();

  const stopCapture = ({ discard = false }: { discard?: boolean } = {}): Promise<void> => {
    if (stopCapturePromiseRef.current) return stopCapturePromiseRef.current;
    const promise = (async () => {
      if (framePumpRef.current !== null) {
        window.clearInterval(framePumpRef.current);
        framePumpRef.current = null;
      }

      const streamer = streamerRef.current;
      streamerRef.current = null;
      adaptiveBitrateRef.current = null;
      if (streamer) {
        try {
          await streamer.stop();
        } catch {
          /* encoder shutdown already reported */
        }
      }

      const recorder = recorderRef.current;
      recorderRef.current = null;
      if (recorder) await stopMediaRecorder(recorder);

      const recorderPump = streamRecorderPumpRef.current;
      streamRecorderPumpRef.current = null;
      if (recorderPump && !discard) {
        try {
          await recorderPump.flush();
        } catch (error) {
          setStreamLog(prev => [
            ...prev,
            `❌ Media recorder finalization failed: ${
              error instanceof Error ? error.message : 'unknown error'
            }`
          ]);
        }
      }

      const senders = streamSendersRef.current;
      streamSendersRef.current = [];
      if (senders.length > 0) {
        if (!discard) {
          const results = await Promise.allSettled(
            senders.map(sender => sender.flush(3000))
          );
          results.forEach((result, index) => {
            if (result.status === 'rejected') {
              setStreamLog(prev => [
                ...prev,
                `❌ Media transport finalization failed: ${
                  result.reason instanceof Error ? result.reason.message : 'unknown error'
                }`
              ]);
              senders[index].close({ discard: true });
            }
          });
        }
        for (const sender of senders) sender.close({ discard });
      }

      sceneStreamRef.current?.getTracks().forEach(track => track.stop());
      sceneStreamRef.current = null;
      void audioGraphRef.current?.dispose();
      audioGraphRef.current = null;
      broadcastManagerRef.current = null;
    })().finally(() => {
      if (stopCapturePromiseRef.current === promise) stopCapturePromiseRef.current = null;
    });
    stopCapturePromiseRef.current = promise;
    return promise;
  };

  async function stopStreamSessionInternal(options: { error?: string; discard?: boolean } = {}) {
    manualStopRef.current = true;
    if (reconnectTimerRef.current) {
      window.clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
    await stopCapture({ discard: options.discard });
    let finalError = options.error;
    if (ipc) {
      const result = await (
        options.error
          ? ipc.invoke('stop-stream', { error: options.error })
          : ipc.invoke('stop-stream')
      ).catch((error: unknown) => ({
        success: false,
        error: error instanceof Error ? error.message : 'could not stop the stream encoder'
      }));
      if (result?.error) {
        if (!finalError) finalError = String(result.error);
        else if (String(result.error) !== finalError) {
          setStreamLog(prev => [...prev, `Stream finalization error: ${result.error}`]);
        }
      }
      if (result?.media?.flushed) {
        const bytes = (result.media.transports || []).reduce(
          (total: number, entry: { stats?: { bytesWritten?: number } }) =>
            total + (entry.stats?.bytesWritten || 0),
          0
        );
        setStreamLog(prev => [
          ...prev,
          `Media transport finalized (${Math.round(bytes / 1024)} KiB delivered).`
        ]);
      }
    }
    setIsStreaming(false);
    setStreamingPlatform(null);
    setStreamStartTime(null);
    if (finalError) {
      streamStatus.finish(finalError);
      setStreamLog(prev => [...prev, `❌ ${finalError}`]);
    } else {
      streamStatus.finish();
      setStreamLog(prev => [...prev, '⏹ Stream stopped by operator.']);
    }
  }

  // Probe Native C Broadcast Engine status
  useEffect(() => {
    if (!isOpen) return;
    if (ipc) {
      ipc.invoke('get-native-engine-status').then((res: any) => {
        if (res) setNativeEngine(res);
      }).catch(() => {});
    } else {
      fetch('/api/system/native-engine')
        .then(r => r.json())
        .then(res => setNativeEngine(res))
        .catch(() => {});
    }
  }, [isOpen, ipc]);

  // Enumerate audio inputs and outputs on open, and follow device hot-plug
  useEffect(() => {
    if (!isOpen || !navigator.mediaDevices?.enumerateDevices) return;
    let cancelled = false;
    const loadDevices = () => {
      navigator.mediaDevices
        .enumerateDevices()
        .then(devices => {
          if (cancelled) return;
          setAudioDevices(devices.filter(device => device.kind === 'audioinput'));
          setOutputDevices(devices.filter(device => device.kind === 'audiooutput'));
        })
        .catch(() => {});
    };
    loadDevices();
    navigator.mediaDevices.addEventListener?.('devicechange', loadDevices);
    return () => {
      cancelled = true;
      navigator.mediaDevices.removeEventListener?.('devicechange', loadDevices);
    };
  }, [isOpen]);

  // Probe the encoder whenever the dialog opens.
  useEffect(() => {
    if (!isOpen) return;
    if (!ipc) {
      setFfmpegStatus('desktop');
      return;
    }
    setFfmpegStatus('checking');
    ipc
      .invoke('check-ffmpeg')
      .then((info: any) => {
        if (typeof info === 'boolean') {
          setFfmpegStatus(info ? 'available' : 'missing');
          return;
        }
        setFfmpegInfo(info || null);
        setFfmpegStatus(info?.available ? 'available' : 'missing');
      })
      .catch(() => setFfmpegStatus('missing'));
  }, [isOpen, ipc]);

  const locateFfmpeg = async () => {
    if (!ipc) return;
    const result = await ipc.invoke('browse-ffmpeg').catch(() => null);
    if (!result || result.canceled) return;
    setFfmpegInfo(result);
    if (result.available) {
      setFfmpegStatus('available');
      setStreamLog(prev => [...prev, `✅ ffmpeg ready: ${result.path}`]);
    } else {
      setFfmpegStatus('missing');
      setStreamLog(prev => [...prev, `❌ ${result.error || 'That file cannot be used as ffmpeg.'}`]);
    }
  };

  // Elapsed timer
  useEffect(() => {
    if (isStreaming && streamStartTime) {
      timerRef.current = setInterval(() => {
        const diff = Math.floor((Date.now() - streamStartTime.getTime()) / 1000);
        const h = Math.floor(diff / 3600).toString().padStart(2, '0');
        const m = Math.floor((diff % 3600) / 60).toString().padStart(2, '0');
        const s = (diff % 60).toString().padStart(2, '0');
        setElapsed(`${h}:${m}:${s}`);
      }, 1000);
    } else {
      if (timerRef.current) clearInterval(timerRef.current);
      setElapsed('00:00:00');
    }
    return () => { if (timerRef.current) clearInterval(timerRef.current); };
  }, [isStreaming, streamStartTime]);

  // Listen for stream status from main process / C engine
  useEffect(() => {
    if (!ipc) return;
    const onStreamLog = (msg: string) => {
      setStreamLog(prev => [...prev.slice(-50), msg]);
    };
    const stopLocal = () => {
      setIsStreaming(false);
      setStreamingPlatform(null);
      setStreamStartTime(null);
    };
    const onStreamEnded = () => {
      streamStatus.finish();
      void stopCapture({ discard: true });
      stopLocal();
      setStreamLog(prev => [...prev, '— Stream ended —']);
    };
    const onRecordingEnded = (info?: { filePath?: string; error?: string }) => {
      const recorder = localRecRecorderRef.current;
      localRecRecorderRef.current = null;
      if (recorder && recorder.state !== 'inactive') {
        try {
          recorder.stop();
        } catch {
          /* already stopped */
        }
      }
      recordingRecorderPumpRef.current = null;
      void recordingAudioGraphRef.current?.dispose();
      recordingAudioGraphRef.current = null;
      const sender = recordingSenderRef.current;
      recordingSenderRef.current = null;
      sender?.close({ discard: true });
      setIsRecording(false);
      if (info?.filePath) {
        setLastRecordPath(info.filePath);
        setStreamLog(prev => [
          ...prev,
          info.error
            ? `⚠ Recording ended with an error: ${info.error} (partial file: ${info.filePath})`
            : `✅ Scene recording saved: ${info.filePath}`
        ]);
      } else if (info?.error) {
        setStreamLog(prev => [...prev, `❌ Recording: ${info.error}`]);
      }
    };
    const onStreamState = (payload: { state?: string; error?: string }) => {
      if (!payload?.state) return;
      if (payload.state === 'live') {
        streamStatus.markLive();
        setIsStreaming(true);
      } else if (payload.state === 'ended' || payload.state === 'error') {
        const reason = payload.error || 'Stream disconnected.';
        if (manualStopRef.current) {
          if (payload.state === 'error') {
            streamStatus.finish(reason);
            setStreamLog(prev => [...prev, `Stream error: ${reason}`]);
          } else {
            streamStatus.finish();
          }
          stopLocal();
          return;
        }
        if (reconnectAttemptRef.current >= MAX_RECONNECT_ATTEMPTS) {
          streamStatus.finish(reason);
          stopLocal();
          setStreamLog(prev => [...prev, `${reason} Reconnect attempts exhausted.`]);
          return;
        }
        reconnectAttemptRef.current += 1;
        const attempt = reconnectAttemptRef.current;
        const delayMs = reconnectDelayMs(attempt);
        setStreamLog(prev => [...prev, `${reason} Reconnecting in ${(delayMs / 1000).toFixed(1)} s (attempt ${attempt}/${MAX_RECONNECT_ATTEMPTS})`]);
        stopLocal();
        void (async () => {
          await stopCapture({ discard: true });
          if (ipc) await ipc.invoke('stop-stream').catch(() => {});
          if (manualStopRef.current) return;
          if (reconnectTimerRef.current) window.clearTimeout(reconnectTimerRef.current);
          reconnectTimerRef.current = window.setTimeout(() => {
            reconnectTimerRef.current = null;
            void startStreamRef.current?.(true);
          }, delayMs);
        })();
      }
    };
    const onStreamStats = (stats: StreamStats) => {
      if (stats) streamStatus.applyStats(stats);
    };
    ipc.on('stream-log', onStreamLog);
    ipc.on('stream-ended', onStreamEnded);
    ipc.on('recording-ended', onRecordingEnded);
    ipc.on('stream-state', onStreamState);
    ipc.on('stream-stats', onStreamStats);
    return () => {
      ipc.removeListener('stream-log', onStreamLog);
      ipc.removeListener('stream-ended', onStreamEnded);
      ipc.removeListener('recording-ended', onRecordingEnded);
      ipc.removeListener('stream-state', onStreamState);
      ipc.removeListener('stream-stats', onStreamStats);
    };
  }, [ipc]);

  const saveKeys = (updated: Record<PlatformId, StreamKey>) => {
    setStreamKeys(updated);
    localStorage.setItem('live_psalms_stream_keys_v1', JSON.stringify(updated));
  };

  const updateKey = (platform: PlatformId, field: keyof StreamKey, value: string) => {
    const updated = {
      ...streamKeys,
      [platform]: { ...(streamKeys[platform] || { key: '', customRtmp: '', quality: '1080p' }), [field]: value }
    };
    saveKeys(updated as Record<PlatformId, StreamKey>);
  };

  const getKey = (platform: PlatformId): StreamKey =>
    streamKeys[platform] || { key: '', customRtmp: '', quality: '1080p' };

  const getRtmpUrl = (platform: PlatformId): string => {
    const p = PLATFORMS[platform];
    const k = getKey(platform);
    const streamKey = String(k.key || '').trim();
    const custom = String(k.customRtmp || '').trim().replace(/\/+$/, '');
    if (custom) return `${custom}/${streamKey}`;
    return `${p.rtmpBase}/${streamKey}`;
  };

  const startStream = async (reconnecting = false): Promise<boolean> => {
    if (reconnectTimerRef.current) {
      window.clearTimeout(reconnectTimerRef.current);
      reconnectTimerRef.current = null;
    }
    if (stopCapturePromiseRef.current) {
      await stopCapturePromiseRef.current;
    }
    if (!reconnecting) {
      const currentState = streamStatus.get().state;
      if (currentState === 'live' || currentState === 'connecting') return true;
      manualStopRef.current = false;
      reconnectAttemptRef.current = 0;
      adaptiveKbpsRef.current = null;
      adaptiveBitrateRef.current = null;
    }
    const key = getKey(activePlatform);
    if (!key.key.trim()) {
      setStreamLog(['❌ Please enter a stream key first.']);
      return false;
    }
    const quality = QUALITY_OPTIONS.find(option => option.value === (key.quality || '1080p')) || QUALITY_OPTIONS[1];
    const supportsH264 =
      typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported('video/webm;codecs=h264');
    const preferredCodec: 'h264' | 'vp8' = supportsH264 ? 'h264' : 'vp8';
    // Keep the latest closed-loop bitrate across reconnects. A fresh operator
    // start begins at the quality profile's configured bitrate.
    const streamBitrate = Math.max(
      400,
      Math.min(quality.bitrate, Math.round(adaptiveKbpsRef.current || quality.bitrate))
    );
    if (!reconnecting) adaptiveKbpsRef.current = streamBitrate;
    const rtmpUrl = getRtmpUrl(activePlatform);

    if (!ipc) {
      streamStatus.finish('Streaming needs the desktop app.');
      setStreamLog(['⚠ Streaming requires the Electron desktop app. Use the RTMP URL below with OBS.']);
      return false;
    }

    const canvas =
      document.querySelector<HTMLCanvasElement>('canvas[data-scene-role="broadcast"]') || getSceneCanvas();
    if (!canvas) {
      setStreamLog(['❌ The broadcast scene canvas is not ready yet.']);
      return false;
    }

    if (engine === 'webcodecs') {
      streamStatus.begin(PLATFORMS[activePlatform].name);
      setStreamLog([`Starting WebCodecs stream to ${PLATFORMS[activePlatform].name}...`]);
      // One stable audio track for the whole stream. The Audio input selection
      // is authoritative: Microphone / line uses the selected device even when
      // the scene has media/NDI audio; Programme audio uses the scene mix when
      // present; Silent captures no audio. The graph applies gain and mute and
      // recovers the input if the device disappears.
      let audioTrack: MediaStreamTrack | null = null;
      const sceneAudioTracks = getSceneAudioTracks();
      const mixMode = audio.source === 'mix';
      const useSceneAudio =
        (audio.source === 'program' || mixMode) && sceneAudioTracks.length > 0;
      if (typeof AudioEncoder !== 'undefined' && (mixMode || useSceneAudio || audio.source === 'device')) {
        const graph = new AudioInputGraph({
          source: mixMode ? 'mix' : useSceneAudio ? 'scene' : 'device',
          sceneStream: useSceneAudio ? new MediaStream(sceneAudioTracks) : null,
          deviceId: audio.deviceId,
          gain: audio.gain,
          muted: audio.muted,
          sceneGain: audio.programmeGain,
          sceneMuted: audio.programmeMuted,
          delayMs: 0
        });
        if (audioGraphRef.current) void audioGraphRef.current.dispose();
        audioGraphRef.current = graph;
        let lastAudioMessage = '';
        graph.onStatus(status => {
          const message = status.error
            ? `Audio: ${status.error}${status.active ? '' : ' Retrying in the background.'}`
            : status.active
            ? `Audio input active: ${
                status.source === 'mix'
                  ? 'microphone + scene'
                  : status.source === 'scene'
                  ? 'scene'
                  : 'microphone'
              }, encoder A/V delay ${audioDelayMs} ms`
            : '';
          if (message && message !== lastAudioMessage) {
            lastAudioMessage = message;
            setStreamLog(prev => [...prev, message]);
          }
        });
        await graph.start();
        audioTrack = graph.track;
        if (!graph.status.active) {
          setStreamLog(prev => [...prev, 'Audio is unavailable; the stream will start with silence and recover automatically.']);
        }
      }
      const hasAudio = Boolean(audioTrack);
      const result = await ipc.invoke('start-stream', {
        rtmpUrl,
        resolution: quality.res,
        fps: quality.fps,
        bitrate: streamBitrate,
        platform: activePlatform,
        mode: 'webcodecs',
        audio: { hasAudio, delayMs: audioDelayMs }
      });
      if (!result.success) {
        void audioGraphRef.current?.dispose();
        audioGraphRef.current = null;
        streamStatus.finish(result.error || 'Could not start the encoder.');
        setStreamLog(prev => [...prev, `Failed: ${result.error}`]);
        return false;
      }
      try {
        const manager = new BroadcastManager({
          onInfo: message => setStreamLog(prev => [...prev, message]),
          onRecoverableError: error =>
            setStreamLog(prev => [...prev, `WebCodecs will retry ${error.stage}: ${error.message}`]),
          onFatalError: error => {
            if (manualStopRef.current) return;
            setStreamLog(prev => [
              ...prev,
              `WebCodecs production failed: ${error.message}. Stopping the whole session to reconnect.`
            ]);
            // Do not set manualStopRef: main emits the terminal stream-state
            // error and the existing reconnect loop stops local capture and
            // reconnects every encoder/transport together.
            void ipc.invoke('stop-stream', { error: error.message }).catch(stopError => {
              setStreamLog(prev => [
                ...prev,
                `Could not stop the failed WebCodecs session: ${
                  stopError instanceof Error ? stopError.message : 'unknown error'
                }`
              ]);
            });
          }
        });
        manager.beginSession();
        broadcastManagerRef.current = manager;
        const streamer = new WebCodecsStreamer();
        streamerRef.current = streamer;
        const adaptive = new AdaptiveBitrateController({
          initialKbps: streamBitrate,
          maxKbps: quality.bitrate
        });
        adaptiveBitrateRef.current = adaptive;
        const videoSender = new MediaTransportSender({
          label: 'WebCodecs video',
          channel: 'stream-video-chunk',
          mode: 'video',
          invoke: (channel, ...args) => ipc.invoke(channel, ...args),
          maxQueuedBytes: 4 * 1024 * 1024,
          maxQueuedPackets: 256,
          onError: message => manager.reportTransportError(message),
          onInfo: message => setStreamLog(prev => [...prev, message]),
          onKeyframeNeeded: () => streamer.requestKeyframe()
        });
        const audioSender = hasAudio
          ? new MediaTransportSender({
              label: 'WebCodecs audio',
              channel: 'stream-audio-chunk',
              mode: 'audio',
              invoke: (channel, ...args) => ipc.invoke(channel, ...args),
              maxQueuedBytes: 512 * 1024,
              maxQueuedPackets: 1024,
              onError: message => manager.reportTransportError(message),
              onInfo: message => setStreamLog(prev => [...prev, message])
            })
          : null;
        streamSendersRef.current = audioSender
          ? [videoSender, audioSender]
          : [videoSender];
        await streamer.start({
          canvas,
          targetWidth: Number(quality.res.split('x')[0]) || canvas.width,
          targetHeight: Number(quality.res.split('x')[1]) || canvas.height,
          fps: quality.fps,
          bitrateKbps: streamBitrate,
          audioTrack: hasAudio ? audioTrack : null,
          sendVideo: (bytes, keyFrame, timing) => videoSender.enqueue(bytes, keyFrame, timing),
          sendAudio: (bytes, timing) => audioSender?.enqueue(bytes, false, timing),
          onError: error => manager.reportEncoderError(error),
          onInfo: message => setStreamLog(prev => [...prev, message]),
          onStats: stats => {
            streamStatus.applyStats({ webcodecs: stats });
            const videoStats = videoSender.getStats();
            const decision = adaptive.sample({
              nowMs: performance.now(),
              video: {
                lastLatencyMs: videoStats.lastLatencyMs,
                averageLatencyMs: videoStats.averageLatencyMs,
                queuedBytes: videoStats.queuedBytes,
                maxQueuedBytes: videoStats.maxQueuedBytes,
                awaitingKeyframe: videoStats.awaitingKeyframe,
                packetsDropped: videoStats.packetsDropped,
                bytesDropped: videoStats.bytesDropped
              },
              encoderQueueSize: stats.queueSize
            });
            if (decision && streamerRef.current === streamer) {
              void streamer
                .setBitrate(decision.kbps)
                .then(applied => {
                  adaptive.markApplied(decision.kbps, applied);
                  if (applied) {
                    adaptiveKbpsRef.current = decision.kbps;
                    setStreamLog(prev => [
                      ...prev,
                      `Adaptive bitrate ${decision.kbps} kbps (${decision.reason}: ${decision.detail}).`
                    ]);
                  }
                })
                .catch(() => adaptive.markApplied(decision.kbps, false));
            }
            ipc.send('broadcast-diagnostics-report', {
              kind: 'stream',
              webcodecs: stats,
              transports: {
                video: videoStats,
                ...(audioSender ? { audio: audioSender.getStats() } : {})
              }
            });
          }
        });
        setIsStreaming(true);
        setStreamingPlatform(activePlatform);
        setStreamStartTime(new Date());
        setStreamLog(prev => [...prev, 'Stream started (WebCodecs engine).']);
        return true;
      } catch (error) {
        await stopCapture({ discard: true });
        await ipc.invoke('stop-stream').catch(() => {});
        streamStatus.finish(error instanceof Error ? error.message : 'WebCodecs encoder failed.');
        setStreamLog(prev => [...prev, `Failed: ${error instanceof Error ? error.message : 'unknown error'}`]);
        return false;
      }
    }

    const isNativeC = engine === 'native-c';
    const isReencode = engine === 'native-c' || engine === 'stable';
    streamStatus.begin(PLATFORMS[activePlatform].name);
    setStreamLog([
      `▶ Starting ${isNativeC ? 'Native C Engine (live_psalms_engine.c)' : 'Broadcast Scene'} stream to ${PLATFORMS[activePlatform].name}...`
    ]);

    try {
      const result = await ipc.invoke('start-stream', {
        rtmpUrl,
        resolution: quality.res,
        fps: quality.fps,
        bitrate: streamBitrate,
        platform: activePlatform,
        mode: isNativeC ? 'native-c' : 'scene',
        codec: preferredCodec,
        reencode: isReencode,
        hardwareEncoder: isReencode ? encoder : 'libx264',
        lut: lutPath,
        encoder,
        audio: {
          source: audio.source,
          device: audioDevices.find(device => device.deviceId === audio.deviceId)?.label || audio.deviceId,
          gain: audio.gain,
          muted: audio.muted,
          delayMs: audioDelayMs
        }
      });

      if (!result.success) {
        streamStatus.finish(result.error || 'Could not start the encoder.');
        setStreamLog(prev => [...prev, `❌ Failed: ${result.error}`]);
        return false;
      }

      const sceneStream = canvas.captureStream(quality.fps);
      sceneStreamRef.current = sceneStream;
      const tracks: MediaStreamTrack[] = [...sceneStream.getVideoTracks()];

      // Use the same resilient input graph as WebCodecs, but with no renderer
      // delay: the native engine / ffmpeg applies `audio.delayMs` to the
      // encoded output, so delaying here as well would double the offset.
      const sceneAudio = getSceneAudioTracks();
      const mixMode = audio.source === 'mix';
      const useSceneAudio = (audio.source === 'program' || mixMode) && sceneAudio.length > 0;
      if (mixMode || useSceneAudio || audio.source === 'device') {
        const graph = new AudioInputGraph({
          source: mixMode ? 'mix' : useSceneAudio ? 'scene' : 'device',
          sceneStream: useSceneAudio ? new MediaStream(sceneAudio) : null,
          deviceId: audio.deviceId,
          gain: audio.gain,
          muted: audio.muted,
          sceneGain: audio.programmeGain,
          sceneMuted: audio.programmeMuted,
          delayMs: 0
        });
        if (audioGraphRef.current) void audioGraphRef.current.dispose();
        audioGraphRef.current = graph;
        let lastAudioMessage = '';
        graph.onStatus(status => {
          const message = status.error
            ? `Audio: ${status.error}${status.active ? '' : ' Retrying in the background.'}`
            : status.active && status.restarts > 0
            ? 'Audio input recovered.'
            : '';
          if (message && message !== lastAudioMessage) {
            lastAudioMessage = message;
            setStreamLog(prev => [...prev, message]);
          }
        });
        await graph.start();
        const graphTrack = graph.track;
        if (graphTrack) {
          tracks.push(graphTrack);
        } else {
          setStreamLog(prev => [...prev, '⚠ Starting without microphone audio.']);
        }
      }

      const liveTracks = tracks.filter(track => track.readyState === 'live');
      setStreamLog(prev => [
        ...prev,
        `▶ Capture: ${liveTracks.filter(track => track.kind === 'video').length} video, ${liveTracks.filter(track => track.kind === 'audio').length} audio (${result.engine || 'ffmpeg'})`
      ]);
      const combined = new MediaStream(liveTracks);
      const hasAudio = liveTracks.some(track => track.kind === 'audio');
      const candidates = hasAudio
        ? preferredCodec === 'h264'
          ? ['video/webm;codecs=h264,opus', 'video/webm;codecs=vp8,opus', 'video/webm']
          : ['video/webm;codecs=vp8,opus', 'video/webm;codecs=vp9,opus', 'video/webm']
        : preferredCodec === 'h264'
          ? ['video/webm;codecs=h264', 'video/webm;codecs=vp8', 'video/webm']
          : ['video/webm;codecs=vp8', 'video/webm;codecs=vp9', 'video/webm'];
      const mimeType =
        candidates.find(candidate => typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported(candidate)) ||
        '';
      const streamSender = new MediaTransportSender({
        label: 'Broadcast WebM',
        channel: 'stream-data',
        mode: 'bytes',
        invoke: (channel, ...args) => ipc.invoke(channel, ...args),
        maxQueuedBytes: 8 * 1024 * 1024,
        maxQueuedPackets: 4096,
        onError: message => {
          void stopStreamSessionInternal({ error: message, discard: true });
        }
      });
      streamSendersRef.current = [streamSender];
      const streamPump = new RecorderPacketPump(streamSender);
      streamRecorderPumpRef.current = streamPump;
      const recorder = new MediaRecorder(combined, {
        ...(mimeType ? { mimeType } : {}),
        videoBitsPerSecond:
          isReencode && preferredCodec === 'h264'
            ? Math.min(10_000_000, Math.max(4_000_000, streamBitrate * 1000))
            : streamBitrate * 1000,
        ...(hasAudio ? { audioBitsPerSecond: 192000 } : {})
      });
      let sentFirstChunk = false;
      recorder.ondataavailable = event => {
        if (!event.data || event.data.size === 0) return;
        streamPump.handle(event.data);
        if (!sentFirstChunk) {
          sentFirstChunk = true;
          setStreamLog(prev => [...prev, `▶ Capturing broadcast scene (${mimeType || 'default webm'}) → ${result.engine || 'encoder'}`]);
        }
      };
      recorder.onerror = event => {
        const message = (event as unknown as { error?: Error }).error?.message || 'recorder error';
        setStreamLog(prev => [...prev, `❌ ${message}`]);
      };
      recorder.start(250);
      recorderRef.current = recorder;
      ipc.send('broadcast-diagnostics-report', {
        kind: 'stream',
        mimeType: recorder.mimeType || mimeType
      });

      const canvasTrack = combined.getVideoTracks()[0] as
        | (MediaStreamTrack & { requestFrame?: () => void })
        | undefined;
      if (canvasTrack && typeof canvasTrack.requestFrame === 'function') {
        const period = Math.max(16, Math.round(1000 / quality.fps));
        framePumpRef.current = window.setInterval(() => {
          try {
            canvasTrack.requestFrame?.();
          } catch {
            /* track ended */
          }
        }, period);
      }

      setIsStreaming(true);
      setStreamingPlatform(activePlatform);
      setStreamStartTime(new Date());
      setStreamLog(prev => [...prev, '✅ Broadcast stream started successfully']);
      return true;
    } catch (error) {
      await stopCapture({ discard: true });
      if (ipc) await ipc.invoke('stop-stream').catch(() => {});
      streamStatus.finish(error instanceof Error ? error.message : 'Could not start streaming.');
      setStreamLog(prev => [...prev, `❌ Error: ${error instanceof Error ? error.message : 'unknown'}`]);
      return false;
    }
  };
  startStreamRef.current = startStream;

  const stopStream = async () => {
    await stopStreamSessionInternal();
  };

  async function stopRecordingSessionInternal(options: { error?: string; discard?: boolean } = {}) {
    const recorder = localRecRecorderRef.current;
    localRecRecorderRef.current = null;
    if (recorder) await stopMediaRecorder(recorder);
    void recordingAudioGraphRef.current?.dispose();
    recordingAudioGraphRef.current = null;

    const pump = recordingRecorderPumpRef.current;
    recordingRecorderPumpRef.current = null;
    let finalError = options.error;
    if (pump && !options.discard) {
      try {
        await pump.flush();
      } catch (error) {
        finalError = finalError || (error instanceof Error ? error.message : 'recording finalization failed');
      }
    }

    const sender = recordingSenderRef.current;
    recordingSenderRef.current = null;
    let senderFailed = false;
    if (sender) {
      if (!options.discard) {
        try {
          await sender.flush(3000);
        } catch (error) {
          senderFailed = true;
          finalError =
            finalError || (error instanceof Error ? error.message : 'recording transport did not flush');
        }
      }
      sender.close({ discard: options.discard || senderFailed });
    }

    if (ipc) {
      const result = await (
        finalError
          ? ipc.invoke('stop-recording', { error: finalError })
          : ipc.invoke('stop-recording')
      ).catch((error: unknown) => ({
        success: false,
        error: error instanceof Error ? error.message : 'could not stop the recording encoder'
      }));
      if (result?.error) {
        if (!finalError) finalError = String(result.error);
        else if (String(result.error) !== finalError) {
          setStreamLog(prev => [...prev, `Recording finalization error: ${result.error}`]);
        }
      }
      if (result?.success === false && !finalError) {
        finalError = result.error || 'recording finalization failed';
      }
      if (result?.media?.flushed) {
        const bytes = (result.media.transports || []).reduce(
          (total: number, entry: { stats?: { bytesWritten?: number } }) =>
            total + (entry.stats?.bytesWritten || 0),
          0
        );
        setStreamLog(prev => [
          ...prev,
          `Recording media finalized (${Math.round(bytes / 1024)} KiB delivered).`
        ]);
      }
    }
    setIsRecording(false);
    if (finalError) setStreamLog(prev => [...prev, `❌ Recording: ${finalError}`]);
  }

  // The footer's Start/End stream control drives this modal even while it is
  // closed, so streaming state lives here rather than in the setup dialog.
  React.useImperativeHandle(ref, () => ({
    start: () => startStream(),
    stop: () => stopStream()
  }));

  const toggleSceneRecording = async () => {
    if (!ipc) return;
    if (isRecording) {
      await stopRecordingSessionInternal();
      return;
    }
    const canvas =
      document.querySelector<HTMLCanvasElement>('canvas[data-scene-role="broadcast"]') || getSceneCanvas();
    if (!canvas) {
      setStreamLog(prev => [...prev, '❌ The broadcast scene canvas is not ready yet.']);
      return;
    }
    const key = getKey(activePlatform);
    const quality = QUALITY_OPTIONS.find(option => option.value === (key.quality || '1080p')) || QUALITY_OPTIONS[1];
    const res = await ipc.invoke('start-recording', {
      format: 'mp4',
      resolution: quality.res,
      fps: quality.fps,
      bitrate: Math.max(6000, quality.bitrate),
      audioBitrate: 192
    });
    if (!res?.success) {
      setStreamLog(prev => [...prev, `❌ Recording failed: ${res?.error || 'unknown error'}`]);
      return;
    }
    try {
      const recordingSender = new MediaTransportSender({
        label: 'Recording WebM',
        channel: 'recording-data',
        mode: 'bytes',
        invoke: (channel, ...args) => ipc.invoke(channel, ...args),
        maxQueuedBytes: 16 * 1024 * 1024,
        maxQueuedPackets: 4096,
        onError: message => {
          void stopRecordingSessionInternal({ error: message, discard: true });
        }
      });
      recordingSenderRef.current = recordingSender;
      const recordingPump = new RecorderPacketPump(recordingSender);
      recordingRecorderPumpRef.current = recordingPump;
      const vStream = canvas.captureStream(quality.fps);
      const recordingTracks: MediaStreamTrack[] = [...vStream.getVideoTracks()];
      const recSceneAudio = getSceneAudioTracks();
      const recMix = audio.source === 'mix';
      const recUseScene = (audio.source === 'program' || recMix) && recSceneAudio.length > 0;
      if (
        audio.source !== 'silent' &&
        (recMix || recUseScene || audio.source === 'device')
      ) {
        const recGraph = new AudioInputGraph({
          source: recMix ? 'mix' : recUseScene ? 'scene' : 'device',
          sceneStream: recUseScene ? new MediaStream(recSceneAudio) : null,
          deviceId: audio.deviceId,
          gain: audio.gain,
          muted: audio.muted,
          sceneGain: audio.programmeGain,
          sceneMuted: audio.programmeMuted,
          delayMs: 0
        });
        await recGraph.start();
        recordingAudioGraphRef.current = recGraph;
        if (recGraph.track) recordingTracks.push(recGraph.track);
      }
      const tracks = recordingTracks;
      const mime = ['video/webm;codecs=h264,opus', 'video/webm;codecs=vp8,opus', 'video/webm']
        .find(m => typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported(m)) || '';
      const rec = new MediaRecorder(new MediaStream(tracks), {
        ...(mime ? { mimeType: mime } : {}),
        videoBitsPerSecond: 10_000_000,
        audioBitsPerSecond: 192_000
      });
      rec.ondataavailable = ev => {
        if (ev.data?.size > 0) recordingPump.handle(ev.data);
      };
      rec.start(250);
      localRecRecorderRef.current = rec;
      ipc.send('broadcast-diagnostics-report', {
        kind: 'recording',
        mimeType: rec.mimeType || mime
      });
      setIsRecording(true);
      setLastRecordPath(res.filePath || '');
      setStreamLog(prev => [...prev, `▶ Recording scene via ${res.engine || 'Native C Engine'} → ${res.filePath}`]);
    } catch (error) {
      await stopRecordingSessionInternal({
        error: error instanceof Error ? error.message : 'could not start the recorder',
        discard: true
      });
    }
  };

  const runNativeBenchmark = async () => {
    if (ipc) {
      const res = await ipc.invoke('benchmark-native-engine', { width: 1920, height: 1080, frames: 60 }).catch(() => null);
      if (res?.ok) {
        setNativeBench({ fps: res.fps, throughputMBps: res.throughputMBps, elapsedMs: res.elapsedMs });
        setStreamLog(prev => [...prev, `✅ Native C 1080p compositor benchmark: ${res.fps} FPS (${res.throughputMBps} MB/s)`]);
      }
    } else {
      fetch('/api/system/native-benchmark')
        .then(r => r.json())
        .then(res => {
          if (res?.ok) setNativeBench({ fps: res.fps, throughputMBps: res.throughputMBps, elapsedMs: res.elapsedMs });
        })
        .catch(() => {});
    }
  };

  const copyToClipboard = (text: string, id: string) => {
    navigator.clipboard.writeText(text).then(() => {
      setCopied(id);
      setTimeout(() => setCopied(null), 1500);
    });
  };

  if (!isOpen) return null;

  const platform = PLATFORMS[activePlatform];
  const keyConfig = getKey(activePlatform);
  const rtmpUrl = getRtmpUrl(activePlatform);
  const qualityObj = QUALITY_OPTIONS.find(q => q.value === (keyConfig.quality || '1080p')) || QUALITY_OPTIONS[1];
  const keyVisible = Boolean(showKey[activePlatform]);

  return (
    <Dialog open={isOpen} onOpenChange={next => !next && onClose()}>
      <DialogContent className="h-[min(88vh,42rem)] max-w-3xl">
        <DialogHeader>
          <DialogTitle>Broadcast &amp; Streaming Setup</DialogTitle>
          <DialogDescription>
            Stream or record the live Broadcast Scene canvas over RTMP using the Native C Broadcast Engine.
          </DialogDescription>
        </DialogHeader>

        {/* Connection & Native C Engine status */}
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border px-5 py-2">
          <Badge variant={isStreaming ? 'live' : 'outline'}>{isStreaming ? 'Live' : 'Idle'}</Badge>
          {isStreaming && streamingPlatform ? (
            <>
              <span className="text-2xs text-muted-foreground">{PLATFORMS[streamingPlatform].name}</span>
              <span className="tabular font-mono text-2xs text-muted-foreground">{elapsed}</span>
            </>
          ) : (
            <span className="text-2xs text-muted-foreground">No stream is running.</span>
          )}
          {isRecording && <Badge variant="live">REC</Badge>}

          <span className="ml-auto flex flex-wrap items-center gap-2">
            {nativeEngine?.available && (
              <Badge variant="success" title="Native C Broadcast & Compositor Engine (native/live_psalms_engine.c)">
                C Engine v{nativeEngine.version || '2.0'} · {nativeEngine.cores || 4} cores{nativeEngine.v4l2 ? ' · V4L2' : ''}
              </Badge>
            )}
            <span className="text-2xs text-muted-foreground">ffmpeg</span>
            <Badge
              variant={
                ffmpegStatus === 'available'
                  ? 'success'
                  : ffmpegStatus === 'missing'
                  ? 'warning'
                  : 'muted'
              }
            >
              {ffmpegStatus === 'checking'
                ? 'Checking'
                : ffmpegStatus === 'available'
                ? 'Ready'
                : ffmpegStatus === 'desktop'
                ? 'Desktop app'
                : 'Not found'}
            </Badge>
          </span>
        </div>

        <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-4">
          {/* Active Broadcast Scene + Native C Engine card */}
          <FieldGroup
            title="Broadcast Scene & Native C Engine"
            description="Scenes are prepared in the Scenes panel and follow the Audience Layout. The stream sends the active Broadcast Scene."
          >
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-muted/20 px-3 py-2">
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <span className="truncate text-xs font-medium text-foreground">{activeScene?.name || 'No scene'}</span>
                  <Badge variant={isStreaming ? 'live' : 'outline'}>{isStreaming ? 'On air' : 'Ready'}</Badge>
                </div>
                <div className="mt-0.5 text-2xs text-muted-foreground">
                  {activeScene
                    ? `${activeScene.elements.length} element${activeScene.elements.length === 1 ? '' : 's'} · ${
                        nativeEngine?.available ? 'Native C Broadcast Pipeline (live_psalms_engine.c)' : 'FFmpeg Broadcast Pipeline'
                      }`
                    : 'Add a scene first'}
                  {nativeBench ? ` · Benchmark: ${nativeBench.fps} FPS (${nativeBench.throughputMBps} MB/s)` : ''}
                </div>
              </div>
              <div className="flex items-center gap-1.5">
                {nativeEngine?.available && (
                  <Button size="xs" variant="outline" onClick={() => void runNativeBenchmark()}>
                    Benchmark C
                  </Button>
                )}
                {ipc && (
                  <Button
                    size="xs"
                    variant={isRecording ? 'destructive' : 'secondary'}
                    onClick={() => void toggleSceneRecording()}
                  >
                    {isRecording ? 'Stop recording' : 'Record scene'}
                  </Button>
                )}
                {onOpenBroadcastDock && (
                  <Button
                    size="xs"
                    variant="ghost"
                    onClick={() => {
                      onClose();
                      onOpenBroadcastDock();
                    }}
                  >
                    Open studio dock
                  </Button>
                )}
              </div>
            </div>
            {lastRecordPath && (
              <p className="truncate font-mono text-2xs text-muted-foreground">Last recording: {lastRecordPath}</p>
            )}
          </FieldGroup>

          <FieldGroup
            title="Look"
            description="A 3D LUT (.cube) is applied by the C broadcast encoder, so it lands in the stream feed."
          >
            <div className="flex flex-wrap items-center gap-2 rounded-md border border-border bg-muted/20 px-3 py-2">
              <span className="min-w-0 flex-1 truncate text-2xs text-muted-foreground">
                {lutPath ? lutPath : 'No LUT — colours pass through unchanged'}
              </span>
              <Button
                size="xs"
                variant="secondary"
                onClick={async () => {
                  if (!ipc) return;
                  const selected = await ipc.invoke('browse-lut');
                  if (selected) {
                    setLutPath(selected);
                    localStorage.setItem('live_psalms_stream_lut', selected);
                  }
                }}
              >
                Choose LUT…
              </Button>
              {lutPath && (
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => {
                    setLutPath('');
                    localStorage.removeItem('live_psalms_stream_lut');
                  }}
                >
                  Clear
                </Button>
              )}
            </div>
          </FieldGroup>

          {/* Encoder status */}
          {ffmpegStatus === 'desktop' && (
            <section className="space-y-2 rounded-md border border-border bg-muted/20 p-3">
              <h3 className="text-xs font-medium text-foreground">Streaming runs from the desktop app</h3>
              <p className="text-2xs leading-relaxed text-muted-foreground">
                This browser preview can render the interface but cannot start the encoder. Open Live Psalms
                from the desktop app to go live, or copy the RTMP endpoint into OBS.
              </p>
            </section>
          )}

          {ffmpegStatus === 'missing' && (
            <section className="space-y-2 rounded-md border border-border bg-muted/20 p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-xs font-medium text-foreground">ffmpeg was not found</h3>
                <Button variant="secondary" size="xs" onClick={locateFfmpeg}>
                  Locate ffmpeg…
                </Button>
              </div>
              <p className="text-2xs leading-relaxed text-muted-foreground">
                {ffmpegInfo?.error
                  ? ffmpegInfo.error
                  : 'Live Psalms looks on PATH and in the usual install folders. Point it at the executable once, or install ffmpeg.'}
              </p>
              <div className="space-y-1">
                {[
                  { os: 'Windows', cmd: 'winget install Gyan.FFmpeg' },
                  { os: 'macOS', cmd: 'brew install ffmpeg' },
                  { os: 'Ubuntu/Debian', cmd: 'sudo apt install ffmpeg' },
                ].map(({ os, cmd }) => (
                  <div key={os} className="flex items-center gap-2">
                    <span className="w-24 shrink-0 text-2xs text-muted-foreground">{os}</span>
                    <code className="min-w-0 flex-1 truncate rounded-sm border border-border bg-background px-2 py-1 font-mono text-2xs text-foreground">
                      {cmd}
                    </code>
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() => copyToClipboard(cmd, `cmd-${os}`)}
                      className="shrink-0"
                    >
                      {copied === `cmd-${os}` ? 'Copied' : 'Copy'}
                    </Button>
                  </div>
                ))}
              </div>
            </section>
          )}

          {ffmpegStatus === 'available' && ffmpegInfo?.path && (
            <section className="flex flex-wrap items-center gap-2 rounded-md border border-border bg-muted/20 px-3 py-2">
              <span className="text-2xs text-muted-foreground">Encoder</span>
              <span className="min-w-0 flex-1 truncate font-mono text-2xs text-foreground/80" title={ffmpegInfo.path}>
                {ffmpegInfo.path}
              </span>
              <Button variant="ghost" size="xs" onClick={locateFfmpeg} className="shrink-0">
                Change
              </Button>
            </section>
          )}

          <div className="grid gap-5 md:grid-cols-2">
            {/* Destination */}
            <FieldGroup title="Destination" description={platform.keyHelp}>
              <Tabs value={activePlatform} onValueChange={value => setActivePlatform(value as PlatformId)}>
                <TabsList className="w-full">
                  {(Object.keys(PLATFORMS) as PlatformId[]).map(pid => (
                    <TabsTrigger key={pid} value={pid}>
                      {PLATFORMS[pid].name}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>

              <Field
                label="Stream key"
                htmlFor="stream-key"
                action={
                  <span className="flex items-center gap-1">
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() =>
                        setShowKey(prev => ({ ...prev, [activePlatform]: !prev[activePlatform] }))
                      }
                    >
                      {keyVisible ? 'Hide' : 'Show'}
                    </Button>
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() => copyToClipboard(keyConfig.key, `key-${activePlatform}`)}
                    >
                      {copied === `key-${activePlatform}` ? 'Copied' : 'Copy'}
                    </Button>
                  </span>
                }
              >
                <Input
                  id="stream-key"
                  type={keyVisible ? 'text' : 'password'}
                  value={keyConfig.key}
                  onChange={e => updateKey(activePlatform, 'key', e.target.value)}
                  placeholder={platform.keyPlaceholder}
                  autoComplete="off"
                  className="font-mono text-xs"
                />
              </Field>

              <Field
                label="RTMP endpoint"
                action={
                  <Button variant="ghost" size="xs" onClick={() => copyToClipboard(rtmpUrl, 'rtmp')}>
                    {copied === 'rtmp' ? 'Copied' : 'Copy'}
                  </Button>
                }
                hint="Read-only. The stream key is appended to this address."
              >
                <div className="break-all rounded-md border border-border bg-muted/30 px-2.5 py-1.5 font-mono text-2xs text-muted-foreground">
                  {rtmpUrl}
                </div>
              </Field>

              <Field
                label="Custom server"
                htmlFor="stream-custom-rtmp"
                hint={`Leave blank to use the ${platform.name} default.`}
              >
                <Input
                  id="stream-custom-rtmp"
                  type="text"
                  value={keyConfig.customRtmp}
                  onChange={e => updateKey(activePlatform, 'customRtmp', e.target.value)}
                  placeholder="rtmp://your-server/live"
                  className="font-mono text-xs"
                />
              </Field>

              <Button variant="ghost" size="xs" asChild className="w-fit px-0">
                <a href={platform.docsUrl} target="_blank" rel="noopener noreferrer">
                  Where to find the stream key
                </a>
              </Button>
            </FieldGroup>

            <div className="space-y-5">
              {/* Encoding */}
              <FieldGroup title="Encoding">
                <Field label="Quality" hint="Higher presets need more upload bandwidth.">
                  <Select
                    value={keyConfig.quality || '1080p'}
                    onValueChange={value => updateKey(activePlatform, 'quality', value)}
                  >
                    <SelectTrigger aria-label="Stream quality">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {QUALITY_OPTIONS.map(q => (
                        <SelectItem key={q.value} value={q.value}>
                          {q.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </Field>

                <Field label="Output" hint="Captured from the live Broadcast Scene canvas.">
                  <div className="rounded-md border border-border bg-muted/30 px-2.5 py-1.5 font-mono text-2xs text-muted-foreground">
                    {qualityObj.res} · {qualityObj.fps} fps · {qualityObj.bitrate} kbps
                  </div>
                </Field>

                <Field
                  label="Input & Output"
                  hint="Audio input, monitor output, streaming engine and encoder are configured in Settings → Input & Output."
                >
                  <div className="rounded-md border border-border bg-muted/30 px-2.5 py-1.5 font-mono text-2xs text-muted-foreground">
                    {engine} · {encoder} · Audio: {audio.source === 'silent' ? 'Silent' : audio.muted ? 'Muted' : audio.source}
                  </div>
                </Field>
              </FieldGroup>
            </div>
          </div>

          {/* Stream log */}
          {streamLog.length > 0 && (
            <section className="space-y-2">
              <ListHeader>Log</ListHeader>
              <div className="h-28 overflow-y-auto rounded-md border border-border bg-background p-2 font-mono text-2xs">
                {streamLog.map((line, i) => (
                  <div key={i} className={logLineClass(line)}>
                    {line}
                  </div>
                ))}
              </div>
            </section>
          )}
        </div>

        <DialogFooter className="justify-between gap-4">
          <p className="max-w-sm text-2xs leading-relaxed text-muted-foreground">
            {ffmpegStatus === 'available'
              ? 'Streams the active Broadcast Scene via the Native C Broadcast Engine.'
              : ffmpegStatus === 'desktop'
              ? 'This preview cannot start the encoder. Use the desktop app, or copy the RTMP endpoint for OBS.'
              : 'Install ffmpeg or locate the executable, then try again.'}
          </p>
          <div className="flex shrink-0 items-center gap-2">
            <Button
              variant="ghost"
              size="sm"
              disabled={ffmpegStatus !== 'available' || !keyConfig.key.trim()}
              onClick={async () => {
                if (!ipc) return;
                const target = getRtmpUrl(activePlatform);
                setStreamLog(prev => [...prev, `🧪 Testing ${target.replace(/\/[^/]*$/, '/…')} via Native C Engine`]);
                const tcpRes = await ipc.invoke('test-rtmp-connection', { rtmpUrl: target }).catch(() => null);
                if (tcpRes?.success && tcpRes?.message) {
                  setStreamLog(prev => [...prev, `[C Engine] ${tcpRes.message}`]);
                }
                const result = await ipc.invoke('test-stream-target', { url: target });
                setStreamLog(prev => [
                  ...prev,
                  result.ok
                    ? '✅ Test succeeded: the server accepted the connection.'
                    : `❌ Test failed: ${result.error || `ffmpeg exited with code ${result.code}`}`
                ]);
                if (!result.ok && /I\/O error|End of file|Connection refused|handshake/i.test(result.error || '')) {
                  setStreamLog(prev => [
                    ...prev,
                    'ℹ This looks like the network blocking the connection: check the firewall and whether the ISP permits RTMP (port 1935) or RTMPS (443).'
                  ]);
                }
              }}
            >
              Test connection
            </Button>
            {isStreaming && streamingPlatform === activePlatform ? (
              <Button variant="secondary" size="sm" onClick={stopStream}>
                Stop stream
              </Button>
            ) : (
              <Button
                variant="default"
                size="sm"
                onClick={() => void startStream()}
                disabled={
                  !keyConfig.key.trim() ||
                  ffmpegStatus !== 'available' ||
                  (isStreaming && streamingPlatform !== activePlatform)
                }
              >
                Go live
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
});
