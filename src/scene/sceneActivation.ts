/**
 * Explicit scene/source activation graph.
 *
 * A scene can be rendered by several surfaces (broadcast, preview, multiview,
 * editor). The graph walks each surface's root scene and only marks visible
 * elements as active. Hidden elements release capture devices, browsers, media
 * elements, NDI audio routes and audio-input devices instead of relying on a
 * React component remaining mounted or on an idle timeout.
 */

import type { SceneDocument } from './types';

export interface SceneActivationSnapshot {
  revision: number;
  /** Scene ids reachable from at least one visible scene element. */
  activeSceneIds: string[];
  /** Active visible element ids by surface id (root scene elements). */
  elementsBySurface: Record<string, string[]>;
  /** Logical capture/browser/media source keys currently needed. */
  activeSourceKeys: string[];
}

export interface SurfaceRegistration {
  id: string;
  scene: SceneDocument;
  scenesById?: Record<string, SceneDocument>;
}

const EMPTY_SURFACE_ELEMENTS: string[] = [];

class SceneActivationGraph {
  private surfaces = new Map<string, SurfaceRegistration>();
  /** Stable element-id arrays per surface, so other canvases don't re-render. */
  private surfaceElements = new Map<string, string[]>();
  private listeners = new Set<() => void>();
  private revision = 0;
  private snapshot: SceneActivationSnapshot = {
    revision: 0,
    activeSceneIds: [],
    elementsBySurface: {},
    activeSourceKeys: []
  };

  updateSurface(id: string, scene: SceneDocument, scenesById?: Record<string, SceneDocument>) {
    const previous = this.surfaces.get(id);
    if (previous && previous.scene === scene && previous.scenesById === scenesById) return;
    this.surfaces.set(id, { id, scene, scenesById });
    this.recompute();
  }

  removeSurface(id: string) {
    if (!this.surfaces.delete(id)) return;
    this.recompute();
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): SceneActivationSnapshot => this.snapshot;

  /** Stable until this particular surface's active element list changes. */
  getSurfaceElements = (surfaceId: string): string[] =>
    this.surfaceElements.get(surfaceId) || EMPTY_SURFACE_ELEMENTS;

  subscribeSurface = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private recompute() {
    const elementsBySurface: Record<string, string[]> = {};
    const nextSurfaceElements = new Map<string, string[]>();
    const activeSceneIds = new Set<string>();
    const activeSourceKeys = new Set<string>();
    const visited = new Set<string>();

    const visit = (
      scene: SceneDocument | undefined,
      depth: number,
      rootElements: string[] | null
    ) => {
      if (!scene || depth > 3) return;
      activeSceneIds.add(scene.id);
      const visitKey = `${scene.id}:${depth}`;
      if (rootElements === null && visited.has(visitKey)) return;
      visited.add(visitKey);
      for (const element of scene.elements) {
        if (!element.visible) continue;
        if (rootElements) rootElements.push(element.id);
        if (element.type === 'camera') {
          activeSourceKeys.add(`camera:${element.deviceId || 'default'}`);
        } else if (element.type === 'videoDevice') {
          activeSourceKeys.add(`video:${element.deviceId || 'default'}`);
        } else if (element.type === 'display' || element.type === 'window') {
          if (element.sourceId) activeSourceKeys.add(`desktop:${element.sourceId}`);
        } else if (element.type === 'browser') {
          activeSourceKeys.add(`browser:${element.id}:${element.url}`);
        } else if (element.type === 'media') {
          activeSourceKeys.add(`media:${element.id}`);
        }
      }
      for (const element of scene.elements) {
        if (!element.visible || element.type !== 'scene' || !element.sceneId) continue;
        // Nested scene documents are available through any surface that carries
        // the current scene-library map, not only when the nested scene is the
        // root scene of a surface.
        let nestedScene: SceneDocument | undefined;
        for (const surface of this.surfaces.values()) {
          nestedScene = surface.scenesById?.[element.sceneId];
          if (nestedScene) break;
        }
        visit(nestedScene, depth + 1, null);
      }
    };

    for (const [surfaceId, surface] of this.surfaces) {
      const rootElements: string[] = [];
      visit(surface.scene, 0, rootElements);
      const previous = this.surfaceElements.get(surfaceId);
      const stable =
        previous &&
        previous.length === rootElements.length &&
        previous.every((elementId, index) => elementId === rootElements[index])
          ? previous
          : rootElements;
      nextSurfaceElements.set(surfaceId, stable);
      elementsBySurface[surfaceId] = stable;
    }
    this.surfaceElements = nextSurfaceElements;

    this.revision += 1;
    this.snapshot = {
      revision: this.revision,
      activeSceneIds: [...activeSceneIds],
      elementsBySurface,
      activeSourceKeys: [...activeSourceKeys]
    };
    this.listeners.forEach(listener => listener());
  }
}

export const sceneActivation = new SceneActivationGraph();
export { SceneActivationGraph };
