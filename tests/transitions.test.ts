import { describe, expect, it } from 'vitest';
import {
  MAX_TRANSITION_MS,
  MIN_TRANSITION_MS,
  TRANSITION_TYPES,
  normalizeTransitionType,
  transitionDurationMs,
  viewTransitionAnimations
} from '../src/services/transitions';

describe('transition settings', () => {
  it('accepts every supported type and falls back to fade', () => {
    for (const type of TRANSITION_TYPES) {
      expect(normalizeTransitionType(type)).toBe(type);
    }
    expect(normalizeTransitionType('wipe')).toBe('wipe');
    expect(normalizeTransitionType('explode')).toBe('fade');
    expect(normalizeTransitionType(undefined)).toBe('fade');
  });

  it('clamps the duration to a usable range', () => {
    expect(transitionDurationMs(undefined)).toBe(400);
    expect(transitionDurationMs(Number.NaN)).toBe(400);
    expect(transitionDurationMs(0)).toBe(MIN_TRANSITION_MS);
    expect(transitionDurationMs(999999)).toBe(MAX_TRANSITION_MS);
    expect(transitionDurationMs(650)).toBe(650);
  });

  it('maps each type to distinct old/new keyframes', () => {
    expect(viewTransitionAnimations('fade')).toEqual({ old: 'lp-fade-out', new: 'lp-fade-in' });
    expect(viewTransitionAnimations('dissolve')).toEqual({ old: 'lp-dissolve-out', new: 'lp-dissolve-in' });
    expect(viewTransitionAnimations('wipe')).toEqual({ old: 'lp-hold', new: 'lp-wipe-in' });
    expect(viewTransitionAnimations('slide')).toEqual({ old: 'lp-slide-out-left', new: 'lp-slide-in-right' });
    expect(viewTransitionAnimations('zoom')).toEqual({ old: 'lp-zoom-out', new: 'lp-zoom-in' });
    expect(viewTransitionAnimations('cut')).toEqual({ old: 'none', new: 'none' });
  });
});
