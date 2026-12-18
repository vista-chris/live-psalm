import type { ElementAnimation, SceneDocument, SceneElement, SceneGroup } from './types';

export interface AnimationState {
  opacity: number;
  translateX: number;
  translateY: number;
  scale: number;
  rotate: number;
}

const IDENTITY: AnimationState = { opacity: 1, translateX: 0, translateY: 0, scale: 1, rotate: 0 };

function ease(progress: number, easing: ElementAnimation['easing']): number {
  const t = Math.max(0, Math.min(1, progress));
  if (easing === 'linear') return t;
  if (easing === 'ease-in-out') return t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2;
  return 1 - Math.pow(1 - t, 3);
}

/**
 * Pure animation evaluation shared by the canvas renderer and tests. Motion
 * durations are milliseconds, delays hold the element at its start state, and
 * looping presets repeat while the surrounding scene keeps painting.
 */
export function evaluateElementAnimation(
  animation: ElementAnimation | null | undefined,
  timeMs: number
): AnimationState {
  if (!animation || animation.preset === 'none') return IDENTITY;
  const duration = Math.max(1, animation.durationMs);
  const raw = (timeMs - Math.max(0, animation.delayMs)) / duration;
  if (raw < 0) return { ...IDENTITY, opacity: 0 };
  const cycle = animation.loop ? raw % 1 : Math.min(1, raw);
  const progress = animation.loop && raw >= 1 ? ((raw % 1) + 1) % 1 : cycle;
  const eased = ease(progress, animation.easing || 'ease-out');
  switch (animation.preset) {
    case 'fade-in':
      return { ...IDENTITY, opacity: eased };
    case 'slide-in-left':
      return { ...IDENTITY, opacity: eased, translateX: -(1 - eased) * 120 };
    case 'slide-in-right':
      return { ...IDENTITY, opacity: eased, translateX: (1 - eased) * 120 };
    case 'slide-up':
      return { ...IDENTITY, opacity: eased, translateY: (1 - eased) * 80 };
    case 'slide-down':
      return { ...IDENTITY, opacity: eased, translateY: -(1 - eased) * 80 };
    case 'zoom-in':
      return { ...IDENTITY, opacity: eased, scale: 0.85 + 0.15 * eased };
    case 'pulse':
      return { ...IDENTITY, scale: 1 + 0.05 * Math.sin(progress * Math.PI * 2) };
    case 'float':
      return { ...IDENTITY, translateY: Math.sin(progress * Math.PI * 2) * 12 };
    case 'spin':
      return { ...IDENTITY, rotate: progress * 360 };
    case 'shake':
      return { ...IDENTITY, translateX: Math.sin(progress * Math.PI * 4) * 12 };
    default:
      return IDENTITY;
  }
}

/** Element animation wins; otherwise a member inherits its group's animation. */
export function resolveElementAnimation(
  element: Pick<SceneElement, 'animation' | 'groupId'>,
  groups: SceneGroup[] | undefined
): ElementAnimation | null {
  if (element.animation && element.animation.preset !== 'none') return element.animation;
  if (!element.groupId) return null;
  return groups?.find(group => group.id === element.groupId)?.animation || null;
}

/**
 * Changes whenever an animation should restart (scene activation, animation
 * selection or scene update). Ordinary text edits keep the same signature so
 * typing does not replay entrance motion.
 */
export function sceneAnimationSignature(
  scene: Pick<SceneDocument, 'id' | 'updatedAt' | 'elements' | 'groups'>
): string {
  const elementPart = scene.elements
    .map(element => `${element.id}:${JSON.stringify(element.animation ?? null)}`)
    .join(';');
  const groupPart = (scene.groups || [])
    .map(group => `${group.id}:${JSON.stringify(group.animation ?? null)}`)
    .join(';');
  return `${scene.id}:${scene.updatedAt}:${elementPart}|${groupPart}`;
}
