/**
 * One decoder per live source, shared by every canvas showing it.
 *
 * OBS renders a source once and lets the preview, program and multiview read
 * the same texture. Creating a separate <video> in every SceneCanvas made the
 * editor opening duplicate every camera/media decode. This small ref-counted
 * pool avoids that while still releasing a decoder when no surface needs it.
 */

import { collectSceneCaptureKeys, isPersistentCaptureKey } from './captureKeys';
import { sceneLibrary } from './store';

interface SharedVideoEntry {
  video: HTMLVideoElement;
  refs: number;
  cleanup: () => void;
}

const videos = new Map<string, SharedVideoEntry>();
let referencedCaptureKeys = new Set<string>();
let libraryHooked = false;

function ensureLibraryHook() {
  if (libraryHooked) return;
  libraryHooked = true;
  sceneLibrary.subscribe(library => {
    referencedCaptureKeys = collectSceneCaptureKeys(library.scenes);
    for (const [key, entry] of [...videos]) {
      if (entry.refs <= 0 && isPersistentCaptureKey(key) && !referencedCaptureKeys.has(key)) {
        entry.cleanup();
        videos.delete(key);
      }
    }
  });
}

export function acquireSharedVideo(
  key: string,
  factory: () => HTMLVideoElement,
  cleanup?: (video: HTMLVideoElement) => void
): HTMLVideoElement {
  ensureLibraryHook();
  const existing = videos.get(key);
  if (existing) {
    existing.refs += 1;
    return existing.video;
  }
  const video = factory();
  videos.set(key, {
    video,
    refs: 1,
    cleanup: () => {
      try {
        video.pause();
      } catch {
        /* source may already be gone */
      }
      if (cleanup) {
        cleanup(video);
      } else {
        video.srcObject = null;
      }
    }
  });
  return video;
}

export function releaseSharedVideo(key: string) {
  ensureLibraryHook();
  const entry = videos.get(key);
  if (!entry) return;
  entry.refs -= 1;
  if (entry.refs > 0) return;
  if (isPersistentCaptureKey(key) && referencedCaptureKeys.has(key)) return;
  entry.cleanup();
  videos.delete(key);
}

/** Exposed for diagnostics and regression tests. */
export function getSharedVideoCounts() {
  return {
    videos: videos.size,
    leases: [...videos.values()].reduce((total, entry) => total + entry.refs, 0)
  };
}
