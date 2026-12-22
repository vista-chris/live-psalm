/**
 * Shared capture streams.
 *
 * Several scene canvases can show the same camera or display at once (preview,
 * broadcast, programme). Opening a device per canvas fails on most hardware, so
 * the stream is created once and reused until the last canvas releases it.
 * Like an OBS source, a stream already referenced by any saved scene stays
 * open when the preview merely stops showing that scene, so clicking back
 * resumes it instead of reopening the capture device from scratch.
 */

import { collectSceneCaptureKeys } from './captureKeys';
import { sceneLibrary } from './store';

interface Entry {
  stream: MediaStream;
  refs: number;
}

const entries = new Map<string, Entry>();
let referencedKeys = new Set<string>();
let libraryHooked = false;

function disposeEntry(key: string) {
  const entry = entries.get(key);
  if (!entry) return;
  entry.stream.getTracks().forEach(track => track.stop());
  entries.delete(key);
}

function ensureLibraryHook() {
  if (libraryHooked) return;
  libraryHooked = true;
  sceneLibrary.subscribe(library => {
    referencedKeys = collectSceneCaptureKeys(library.scenes);
    for (const [key, entry] of [...entries]) {
      if (entry.refs <= 0 && !referencedKeys.has(key)) disposeEntry(key);
    }
  });
}

export async function acquireStream(key: string, factory: () => Promise<MediaStream>): Promise<MediaStream> {
  ensureLibraryHook();
  const existing = entries.get(key);
  if (existing) {
    existing.refs += 1;
    return existing.stream;
  }
  const stream = await factory();
  entries.set(key, { stream, refs: 1 });
  return stream;
}

export function releaseStream(key: string) {
  ensureLibraryHook();
  const entry = entries.get(key);
  if (!entry) return;
  entry.refs -= 1;
  if (entry.refs > 0) return;
  if (referencedKeys.has(key)) return;
  disposeEntry(key);
}

export function getSourceStreamCounts() {
  return {
    streams: entries.size,
    leases: [...entries.values()].reduce((total, entry) => total + entry.refs, 0)
  };
}
