/**
 * The live/broadcast SceneCanvas publishes the actual media elements it is
 * playing so the operator transport controls act on the same running video
 * (not on the preview, and not on another copy of the media).
 */
const videos = new Map<string, HTMLVideoElement>();
const listeners = new Set<() => void>();

function keyFor(sceneId: string, elementId: string) {
  return `${sceneId}:${elementId}`;
}

export function registerSceneMediaVideo(
  sceneId: string,
  elementId: string,
  video: HTMLVideoElement
): () => void {
  const key = keyFor(sceneId, elementId);
  if (videos.get(key) !== video) {
    videos.set(key, video);
    listeners.forEach(listener => listener());
  }
  return () => {
    if (videos.get(key) === video) {
      videos.delete(key);
      listeners.forEach(listener => listener());
    }
  };
}

export function getSceneMediaVideo(sceneId: string, elementId: string): HTMLVideoElement | null {
  return videos.get(keyFor(sceneId, elementId)) || null;
}

export function subscribeSceneMediaVideos(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Exposed for diagnostics/tests. */
export function getRegisteredSceneMediaCount() {
  return videos.size;
}
