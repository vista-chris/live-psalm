import type { SceneDocument } from './types';

/**
 * Whether a scene contributes audio to the broadcast mix: a visible audio
 * input, an enabled media element, or an NDI source (which carries audio when
 * NDI audio is enabled). Nested scenes are followed so a scene that embeds an
 * audio-bearing scene is treated the same way.
 */
export function sceneHasAudio(
  scene: SceneDocument | null | undefined,
  scenesById?: Record<string, SceneDocument>,
  visited: Set<string> = new Set()
): boolean {
  if (!scene || visited.has(scene.id)) return false;
  visited.add(scene.id);
  for (const element of scene.elements) {
    if (!element.visible) continue;
    if (element.type === 'audioInput') return true;
    if (element.type === 'media' && element.audioEnabled) return true;
    if (element.type === 'browser' && /^ndi:\/\//i.test(element.url)) return true;
    if (
      element.type === 'scene' &&
      element.sceneId &&
      sceneHasAudio(scenesById?.[element.sceneId], scenesById, visited)
    ) {
      return true;
    }
  }
  return false;
}
