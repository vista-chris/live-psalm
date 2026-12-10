import { describe, expect, it } from 'vitest';
import { createNdiElement } from '../src/scene/types';

describe('createNdiElement', () => {
  it('creates a full-frame browser source with an encoded ndi:// url', () => {
    const element = createNdiElement('CAM 1 · Stage');
    expect(element.type).toBe('browser');
    expect(element.name).toBe('NDI · CAM 1 · Stage');
    expect(element.url).toBe(`ndi://${encodeURIComponent('CAM 1 · Stage')}`);
    expect(element.url.startsWith('ndi://')).toBe(true);
    expect(element.radius).toBe(0);
    expect(element.frame).toEqual({ x: 0, y: 0, width: 1920, height: 1080 });
    expect(element.frameRate).toBe(30);
    expect(element.visible).toBe(true);
  });

  it('leaves room for overrides without losing the ndi:// url', () => {
    const element = createNdiElement('Camera', { name: 'Altar NDI', zIndex: 4 });
    expect(element.name).toBe('Altar NDI');
    expect(element.zIndex).toBe(4);
    expect(element.url).toBe('ndi://Camera');
  });
});
