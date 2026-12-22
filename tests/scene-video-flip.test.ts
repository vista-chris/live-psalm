import { describe, expect, it } from 'vitest';
import { createVideoDeviceElement, normaliseScene } from '../src/scene/types';

describe('video capture fit and vertical flip', () => {
  it('keeps the whole capture frame by default and migrates legacy v1 cover defaults to contain', () => {
    const fresh = createVideoDeviceElement();
    expect(fresh.fit).toBe('contain');
    expect(fresh.flipVertical).toBeUndefined();

    const legacy = normaliseScene({
      version: 1 as never,
      name: 'Legacy capture',
      elements: [createVideoDeviceElement({ fit: 'cover', flipVertical: true })] as never
    });
    expect((legacy.elements[0] as ReturnType<typeof createVideoDeviceElement>).fit).toBe('contain');
    expect(legacy.version).toBe(2);

    const explicit = normaliseScene({
      version: 2 as never,
      name: 'Explicit cover',
      elements: [createVideoDeviceElement({ fit: 'cover' })] as never
    });
    expect((explicit.elements[0] as ReturnType<typeof createVideoDeviceElement>).fit).toBe('cover');
  });

  it('preserves the vertically flipped flag through scene normalisation', () => {
    const scene = normaliseScene({
      name: 'Flip',
      elements: [createVideoDeviceElement({ flipVertical: true })] as never
    });
    expect((scene.elements[0] as ReturnType<typeof createVideoDeviceElement>).flipVertical).toBe(true);
  });
});
