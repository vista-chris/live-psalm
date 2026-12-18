import { describe, expect, it } from 'vitest';
import { evaluateElementAnimation, resolveElementAnimation } from '../src/scene/animation';
import { normaliseScene } from '../src/scene/types';
import type { ElementAnimation, SceneGroup } from '../src/scene/types';

const fade: ElementAnimation = {
  preset: 'fade-in',
  durationMs: 1000,
  delayMs: 0,
  loop: false,
  easing: 'linear'
};

describe('scene element animations', () => {
  it('returns identity for no animation and evaluates fade-in over its duration', () => {
    expect(evaluateElementAnimation(undefined, 500)).toEqual({
      opacity: 1,
      translateX: 0,
      translateY: 0,
      scale: 1,
      rotate: 0
    });
    expect(evaluateElementAnimation(fade, 0).opacity).toBe(0);
    expect(evaluateElementAnimation(fade, 500).opacity).toBeCloseTo(0.5);
    expect(evaluateElementAnimation(fade, 1000).opacity).toBe(1);
    expect(evaluateElementAnimation(fade, 5000).opacity).toBe(1);
  });

  it('holds a delayed entrance hidden until its delay and loops continuous presets', () => {
    expect(evaluateElementAnimation({ ...fade, delayMs: 500 }, 250).opacity).toBe(0);
    expect(evaluateElementAnimation({ ...fade, delayMs: 500 }, 1000).opacity).toBeCloseTo(0.5);
    const float: ElementAnimation = { preset: 'float', durationMs: 1000, delayMs: 0, loop: true };
    expect(evaluateElementAnimation(float, 250).translateY).toBeCloseTo(12);
    expect(evaluateElementAnimation(float, 1250).translateY).toBeCloseTo(12);
  });

  it('lets an element animation override its group animation and otherwise inherits the group', () => {
    const groups: SceneGroup[] = [
      { id: 'group-a', name: 'Group A', animation: { ...fade, preset: 'pulse', loop: true } }
    ];
    const inherited = resolveElementAnimation({ groupId: 'group-a' }, groups);
    expect(inherited?.preset).toBe('pulse');
    const own = resolveElementAnimation({ groupId: 'group-a', animation: fade }, groups);
    expect(own?.preset).toBe('fade-in');
    expect(resolveElementAnimation({ groupId: 'missing' }, groups)).toBeNull();
  });

  it('normalises documents while keeping groups, crop, blur and animation fields', () => {
    const scene = normaliseScene({
      name: 'Effects',
      groups: [{ id: 'group-a', name: 'Group A' }],
      elements: [
        {
          id: 'image-1',
          type: 'image',
          name: 'Image',
          src: 'https://example.test/photo.jpg',
          fit: 'cover',
          radius: 8,
          visible: true,
          locked: false,
          zIndex: 1,
          frame: { x: 10, y: 20, width: 300, height: 200 },
          crop: { left: 0.1, top: 0, right: 0.2, bottom: 0 },
          blur: 6,
          animation: fade,
          groupId: 'group-a'
        }
      ]
    });
    expect(scene.groups).toEqual([{ id: 'group-a', name: 'Group A' }]);
    expect(scene.elements[0]).toMatchObject({
      crop: { left: 0.1, top: 0, right: 0.2, bottom: 0 },
      blur: 6,
      animation: fade,
      groupId: 'group-a'
    });
  });
});
