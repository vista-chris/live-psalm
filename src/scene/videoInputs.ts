import { useEffect, useState } from 'react';
import {
  createBrowserElement,
  createCameraElement,
  createCaptureElement,
  createScene,
  createVideoDeviceElement,
  SceneDocument,
  SceneElement
} from './types';
import { sceneLibrary } from './store';

export type VideoInputKind = 'camera' | 'videoDevice' | 'browser' | 'display' | 'window';

export interface SavedVideoInput {
  id: string;
  name: string;
  kind: VideoInputKind;
  deviceId?: string;
  url?: string;
}

const STORAGE_KEY = 'live_psalms_video_inputs_v1';

type Listener = (inputs: SavedVideoInput[]) => void;

function loadInputs(): SavedVideoInput[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

class VideoInputStore {
  private inputs: SavedVideoInput[] = loadInputs();
  private listeners = new Set<Listener>();

  constructor() {
    if (typeof window !== 'undefined') {
      window.addEventListener('storage', e => {
        if (e.key === STORAGE_KEY) {
          this.inputs = loadInputs();
          this.listeners.forEach(l => l(this.inputs));
        }
      });
    }
  }

  get(): SavedVideoInput[] {
    return this.inputs;
  }

  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    listener(this.inputs);
    return () => {
      this.listeners.delete(listener);
    };
  }

  private commit(next: SavedVideoInput[]) {
    this.inputs = next;
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch {
      /* ignore storage errors */
    }
    this.listeners.forEach(l => l(next));
  }

  upsert(input: Omit<SavedVideoInput, 'id'> & { id?: string }): SavedVideoInput {
    const existing = this.inputs.find(item => {
      if (input.id && item.id === input.id) return true;
      if (item.kind !== input.kind) return false;
      if (item.kind === 'browser') return (item.url || '').trim() === (input.url || '').trim();
      if (item.kind === 'camera' || item.kind === 'videoDevice') {
        return (item.deviceId || '') === (input.deviceId || '') && item.name === input.name;
      }
      return item.name === input.name;
    });
    if (existing) {
      const updated = { ...existing, ...input, id: existing.id };
      this.commit(this.inputs.map(i => (i.id === existing.id ? updated : i)));
      return updated;
    }
    const created: SavedVideoInput = {
      ...input,
      id: input.id || `vinput-${Math.random().toString(36).slice(2, 9)}`
    };
    this.commit([...this.inputs, created]);
    return created;
  }

  remove(id: string) {
    this.commit(this.inputs.filter(i => i.id !== id));
  }
}

export const videoInputStore = new VideoInputStore();

export function useVideoInputs(): SavedVideoInput[] {
  const [inputs, setInputs] = useState<SavedVideoInput[]>(() => videoInputStore.get());
  useEffect(() => videoInputStore.subscribe(setInputs), []);
  return inputs;
}

export function elementFromVideoInput(input: SavedVideoInput): SceneElement {
  const fullFrame = { x: 0, y: 0, width: 1920, height: 1080 };
  if (input.kind === 'browser') {
    const isNdi = (input.url || '').startsWith('ndi://');
    return createBrowserElement({
      name: input.name,
      url: input.url || 'https://',
      frame: fullFrame,
      zIndex: 0,
      radius: isNdi ? 0 : 8
    });
  }
  if (input.kind === 'videoDevice') {
    return createVideoDeviceElement({ name: input.name, deviceId: input.deviceId || '', frame: fullFrame, zIndex: 0 });
  }
  if (input.kind === 'display' || input.kind === 'window') {
    return createCaptureElement(input.kind, { name: input.name, frame: fullFrame, zIndex: 0 });
  }
  return createCameraElement({ name: input.name, deviceId: input.deviceId || '', frame: fullFrame, zIndex: 0 });
}

/**
 * Selects an existing scene matching this video input, or creates a new full-frame
 * scene for it and puts it into preview.
 */
export function selectVideoInputAsScene(input: SavedVideoInput, takeLive = false): SceneDocument {
  const sceneId = `scene-${input.id}`;
  const lib = sceneLibrary.get();
  const existing = lib.scenes.find(s => s.id === sceneId);
  if (existing) {
    sceneLibrary.setPreviewScene(existing.id);
    if (takeLive) sceneLibrary.setActiveScene(existing.id);
    return existing;
  }
  const scene = createScene(input.name, {
    id: sceneId,
    elements: [elementFromVideoInput(input)]
  });
  sceneLibrary.addScene(scene);
  sceneLibrary.setPreviewScene(scene.id);
  if (takeLive) sceneLibrary.setActiveScene(scene.id);
  return scene;
}
