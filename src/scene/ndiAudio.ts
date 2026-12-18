/**
 * NDI audio bridge (native receiver -> Web Audio -> scene-audio mixer).
 *
 * The native NDI receiver sends contiguous stereo float32 PCM over the main
 * process relay. Each NDI scene element gets a small AudioContext whose
 * destination track is injected into the broadcast SceneAudioMixer alongside
 * media and audio-input devices. Chunks are scheduled a little ahead of the
 * audio clock to absorb JS/relay jitter; Source Timing uses the NDI packet
 * timestamp to keep a stable source-relative timeline while Network mode
 * follows arrival time.
 */

import { StorageService } from '../services/storage';
import { subscribeNdiAudio } from './mjpegStreams';

export interface NdiAudioHandle {
  stream: MediaStream;
  dispose: () => void;
}

export function createNdiAudioStream(key: string): NdiAudioHandle {
  const AudioContextCtor =
    window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  const context = new AudioContextCtor();
  const destination = context.createMediaStreamDestination();
  const gain = context.createGain();
  gain.gain.value = 1;
  gain.connect(destination);

  // Keep the destination producing silence before the first NDI packet arrives.
  const silence = context.createConstantSource();
  silence.offset.value = 0;
  silence.connect(gain);
  silence.start();

  let disposed = false;
  let nextTime = 0;
  let lastMode = '';
  let baseContextTime = 0;
  let baseNdiTimestamp = 0;

  const resume = () => {
    if (disposed) return;
    if (context.state === 'suspended') void context.resume().catch(() => {});
  };
  resume();
  window.addEventListener('pointerdown', resume, { passive: true });
  window.addEventListener('keydown', resume);

  const unsubscribe = subscribeNdiAudio(key, packet => {
    if (disposed) return;
    resume();
    let bytes: Uint8Array;
    try {
      const binary = atob(packet.pcm);
      bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    } catch {
      return;
    }
    if (bytes.byteLength < 8) return;
    const interleaved = new Float32Array(bytes.buffer, bytes.byteOffset, bytes.byteLength / 4);
    const channels = Math.max(1, Math.min(8, Math.floor(packet.channels) || 2));
    const frames = Math.floor(interleaved.length / channels);
    if (frames <= 0) return;
    const sampleRate = Math.min(96000, Math.max(8000, Math.round(packet.sampleRate) || 48000));

    let buffer: AudioBuffer;
    try {
      buffer = context.createBuffer(2, frames, sampleRate);
    } catch {
      return;
    }
    const left = buffer.getChannelData(0);
    const right = buffer.getChannelData(1);
    if (channels === 1) {
      for (let i = 0; i < frames; i += 1) {
        const sample = interleaved[i];
        left[i] = sample;
        right[i] = sample;
      }
    } else {
      for (let i = 0; i < frames; i += 1) {
        left[i] = interleaved[i * channels];
        right[i] = interleaved[i * channels + 1];
      }
    }

    let mode: string = 'source_timing';
    try {
      mode = StorageService.getSettings().ndiAvSync ?? 'source_timing';
    } catch {
      /* keep the default */
    }
    if (mode !== lastMode) {
      lastMode = mode;
      nextTime = 0;
      baseContextTime = 0;
      baseNdiTimestamp = 0;
    }

    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(gain);
    const now = context.currentTime;
    const duration = frames / sampleRate;
    let target: number;
    const ndiTimestamp = packet.timestamp;
    if (
      mode === 'source_timing' &&
      typeof ndiTimestamp === 'number' &&
      Number.isFinite(ndiTimestamp) &&
      ndiTimestamp > 0 &&
      Number.isSafeInteger(ndiTimestamp)
    ) {
      if (baseContextTime === 0) {
        baseContextTime = now + 0.08;
        baseNdiTimestamp = ndiTimestamp;
      }
      target = baseContextTime + (ndiTimestamp - baseNdiTimestamp) / 10_000_000;
      if (target < now + 0.02) {
        // Late packet or timestamp reset: establish a fresh source-relative base.
        baseContextTime = now + 0.08;
        baseNdiTimestamp = ndiTimestamp;
        target = baseContextTime;
      }
    } else {
      if (nextTime < now + 0.02) nextTime = now + 0.08;
      target = nextTime;
      nextTime += duration;
    }
    try {
      source.start(target);
    } catch {
      try {
        source.disconnect();
      } catch {}
    }
  });

  return {
    stream: destination.stream,
    dispose: () => {
      if (disposed) return;
      disposed = true;
      unsubscribe();
      window.removeEventListener('pointerdown', resume);
      window.removeEventListener('keydown', resume);
      try {
        silence.stop();
      } catch {}
      try {
        silence.disconnect();
      } catch {}
      try {
        gain.disconnect();
      } catch {}
      try {
        destination.disconnect();
      } catch {}
      void context.close().catch(() => {});
    }
  };
}
