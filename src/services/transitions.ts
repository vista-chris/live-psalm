/**
 * Program transition engine.
 *
 * Slide changes used to run a CSS entrance animation on the incoming slide
 * only: the outgoing slide disappeared instantly, so "dissolve" and "fade"
 * looked nearly the same and a slow transition could flash. Chromium's
 * same-document View Transitions API lets us animate the real outgoing and
 * incoming frames as two snapshots, which gives a true A/B transition on the
 * audience output and on the operator's Program monitor.
 *
 * The API is used when available; otherwise the update is applied immediately
 * so a missing capability can never block going live.
 */

import { flushSync } from 'react-dom';
import type { TransitionSettings, TransitionType } from '../types/presentation';

export type TransitionSurface = 'root' | 'program' | 'audience';

export const TRANSITION_TYPES: TransitionType[] = ['cut', 'fade', 'dissolve', 'wipe', 'slide', 'zoom'];
export const MIN_TRANSITION_MS = 50;
export const MAX_TRANSITION_MS = 5000;

export function normalizeTransitionType(type: unknown): TransitionType {
  return TRANSITION_TYPES.includes(type as TransitionType) ? (type as TransitionType) : 'fade';
}

export function transitionDurationMs(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return 400;
  return Math.max(MIN_TRANSITION_MS, Math.min(MAX_TRANSITION_MS, Math.round(value)));
}

/** CSS keyframe names for the outgoing and incoming snapshots. */
export function viewTransitionAnimations(type: TransitionType): { old: string; new: string } {
  switch (type) {
    case 'fade':
      return { old: 'lp-fade-out', new: 'lp-fade-in' };
    case 'dissolve':
      return { old: 'lp-dissolve-out', new: 'lp-dissolve-in' };
    case 'wipe':
      return { old: 'lp-hold', new: 'lp-wipe-in' };
    case 'slide':
      return { old: 'lp-slide-out-left', new: 'lp-slide-in-right' };
    case 'zoom':
      return { old: 'lp-zoom-out', new: 'lp-zoom-in' };
    case 'cut':
    default:
      return { old: 'none', new: 'none' };
  }
}

interface ViewTransitionLike {
  finished: Promise<void>;
  ready: Promise<void>;
  updateCallbackDone: Promise<void>;
}

type DocumentWithTransitions = Document & {
  startViewTransition?: (callback: () => void | Promise<void>) => ViewTransitionLike;
};

export function supportsViewTransitions(): boolean {
  return (
    typeof document !== 'undefined' &&
    typeof (document as DocumentWithTransitions).startViewTransition === 'function'
  );
}

/**
 * Applies `update` inside a view transition using the current settings.
 *
 * `surface: 'root'` animates the whole document (legacy/stage outputs);
 * `surface: 'program'` animates only the element named `lp-program` (operator
 * Program monitor text content) and leaves the background and rest of the UI
 * static; `surface: 'audience'` likewise scopes the audience transition to
 * `lp-audience-slide` so the background canvas never flashes.
 */
export async function runViewTransition(
  update: () => void,
  settings: Pick<TransitionSettings, 'type' | 'durationMs'> | null | undefined,
  surface: TransitionSurface = 'root'
): Promise<void> {
  const type = normalizeTransitionType(settings?.type);
  const durationMs = transitionDurationMs(settings?.durationMs);
  const doc = typeof document !== 'undefined' ? (document as DocumentWithTransitions) : null;
  const root = doc?.documentElement;

  // A cut, a missing API, or an in-flight transition all fall back to a plain
  // update: the program must never wait for an animation.
  if (!doc || !root || type === 'cut' || !doc.startViewTransition || root.dataset.lpTransition) {
    update();
    return;
  }

  const animations = viewTransitionAnimations(type);
  root.dataset.lpTransition = type;
  root.dataset.lpSurface = surface;
  root.style.setProperty('--lp-transition-ms', `${durationMs}ms`);
  root.style.setProperty('--lp-old-animation', animations.old);
  root.style.setProperty('--lp-new-animation', animations.new);

  const cleanup = () => {
    delete root.dataset.lpTransition;
    delete root.dataset.lpSurface;
    root.style.removeProperty('--lp-transition-ms');
    root.style.removeProperty('--lp-old-animation');
    root.style.removeProperty('--lp-new-animation');
  };

  try {
    const transition = doc.startViewTransition(() => {
      flushSync(update);
    });
    await transition.finished;
  } catch {
    // Chromium can skip a transition (hidden document, rapid updates). The
    // update callback still ran, so the slide is live.
  } finally {
    cleanup();
  }
}
