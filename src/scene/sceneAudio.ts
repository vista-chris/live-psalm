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
 * Chooses the live encoder input after the scene mix changes. Scene sound
 * takes over; when the scene has no audible sources the selected microphone
 * resumes. Programme-only/silent modes keep their existing behaviour.
 */
export function sceneAudioInputOptions(
  sceneStream: MediaStream | null,
  settings: { source: 'device' | 'program' | 'silent'; deviceId: string }
):
  | { source: 'scene'; sceneStream: MediaStream }
  | { source: 'device'; sceneStream: null; deviceId: string }
  | null {
  if (sceneStream) return { source: 'scene', sceneStream };
  if (settings.source === 'device') {
    return { source: 'device', sceneStream: null, deviceId: settings.deviceId };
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
