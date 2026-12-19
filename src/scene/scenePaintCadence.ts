import type { SceneDocument } from './types';
import { resolveElementAnimation } from './animation';

/**
 * How often a SceneCanvas needs to repaint when nothing in React changed.
 * Dynamic sources and animated elements keep their configured frame cadence
 * (capped by the surface), while a purely static scene only needs a slow
 * refresh to pick up asynchronously loaded images/fonts.
 */
export function scenePaintTargetFps(scene: SceneDocument, maxFps = 60): number {
  const requestedFps = scene.elements.reduce(
    (max, element) => (element.type === 'browser' ? Math.max(max, element.frameRate || 30) : max),
    30
  );
  const hasDynamicContent = scene.elements.some(element => {
    if (!element.visible) return false;
    if (
      element.type === 'camera' ||
      element.type === 'videoDevice' ||
      element.type === 'display' ||
      element.type === 'window' ||
      element.type === 'media' ||
      element.type === 'browser' ||
      element.type === 'scene'
    ) {
      return true;
    }
    return Boolean(resolveElementAnimation(element, scene.groups));
  });
  const cap = Math.min(60, Math.max(1, maxFps));
  return hasDynamicContent ? Math.min(cap, Math.max(30, requestedFps)) : Math.min(cap, 2);
}
