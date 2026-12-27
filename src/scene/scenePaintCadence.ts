import type { SceneDocument } from './types';
import { resolveElementAnimation } from './animation';

/**
 * How often a SceneCanvas needs to repaint when nothing in React changed.
 * Dynamic sources and animated elements keep their configured frame cadence
 * (capped by the surface), while a purely static scene only needs a slow
 * refresh to pick up asynchronously loaded images/fonts.
 */
export function scenePaintTargetFps(
  scene: SceneDocument,
  maxFps = 60,
  ndiFps = 30,
  targetFps?: number,
  lyricMotionActive = false
): number {
  const requestedFps = scene.elements.reduce(
    (max, element) => {
      if (element.type !== 'browser') return max;
      // NDI browser elements ride the native receiver; paint at the receiver's
      // configured frame rate rather than the generic 30 fps browser default.
      const isNdi = /^ndi:\/\//i.test(element.url);
      const rate = isNdi
        ? Math.max(ndiFps, element.frameRate || 30)
        : element.frameRate || 30;
      return Math.max(max, rate);
    },
    30
  );
  const hasDynamicContent =
    lyricMotionActive ||
    scene.elements.some(element => {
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
  // The broadcast surface must paint every frame the selected stream quality
  // asks for (e.g. 1080p60), even if a source's own cadence would be 30 fps.
  // Preview/editor canvases omit targetFps and keep the old cap behaviour.
  const target = targetFps && Number.isFinite(targetFps) ? Math.max(1, Math.min(60, Math.round(targetFps))) : 30;
  return hasDynamicContent
    ? Math.min(cap, Math.max(target, requestedFps))
    : Math.min(cap, 2);
}
