/**
 * The scene audio mix published by the active broadcast SceneCanvas.
 *
 * The broadcast scene canvas owns the mixer (audio-input devices plus enabled
 * media elements); the stream encoder and audio meters read the published
 * track from here so scene sound is actually heard and metered on air.
 */

import { audioMonitor } from '../services/audioMonitor';
import { audioOutputMonitor } from '../services/audioMonitorOut';

let tracks: MediaStreamTrack[] = [];
const listeners = new Set<() => void>();

export function setSceneAudioTracks(next: MediaStreamTrack[]) {
  const unchanged = tracks.length === next.length && tracks.every((track, index) => track === next[index]);
  tracks = next;
  if (!unchanged) {
    // The broadcast meter and the encoder input graph read the same published
    // scene mix. Keep the meter in sync with whatever is actually on air.
    const stream = getSceneAudioStream();
    audioMonitor.setSceneStream(stream);
    audioOutputMonitor.setSceneStream(stream);
    listeners.forEach(listener => listener());
  }
}

export function getSceneAudioTracks(): MediaStreamTrack[] {
  return tracks;
}

/** A stream view of the currently published scene mix, if one exists. */
export function getSceneAudioStream(): MediaStream | null {
  if (tracks.length === 0 || typeof MediaStream === 'undefined') return null;
  try {
    return new MediaStream(tracks);
  } catch {
    return null;
  }
}

/**
 * Chooses the live encoder input after the scene mix changes. However the
 * operator's Audio input selection is authoritative:
 *   mix     → selected Microphone / line plus the scene mix when present
 *   device  → always the selected Microphone / line input
 *   program → scene mix when the Broadcast Scene has audio, otherwise the
 *             existing programme-audio fallback
 *   silent  → no audio
 */
export function sceneAudioInputOptions(
  sceneStream: MediaStream | null,
  settings: { source: 'mix' | 'device' | 'program' | 'silent'; deviceId: string }
):
  | { source: 'scene'; sceneStream: MediaStream }
  | { source: 'device'; sceneStream: null; deviceId: string }
  | { source: 'mix'; sceneStream: MediaStream | null; deviceId: string }
  | null {
  if (settings.source === 'mix') {
    return { source: 'mix', sceneStream, deviceId: settings.deviceId };
  }
  if (settings.source === 'device') {
    return { source: 'device', sceneStream: null, deviceId: settings.deviceId };
  }
  if (settings.source === 'program' && sceneStream) {
    return { source: 'scene', sceneStream };
  }
  return null;
}

/** Lets an already-running encoder adopt a scene-audio track when media audio is enabled. */
export function subscribeSceneAudio(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
