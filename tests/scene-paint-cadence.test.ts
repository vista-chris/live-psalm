import { describe, expect, it } from 'vitest';
import { createBrowserElement, createCameraElement, createScene, createTextElement } from '../src/scene/types';
import { scenePaintTargetFps } from '../src/scene/scenePaintCadence';

describe('scene paint cadence', () => {
  it('downshifts static scenes but keeps dynamic sources at the surface cap', () => {
    const staticScene = createScene('Static', { elements: [createTextElement()] });
    expect(scenePaintTargetFps(staticScene)).toBe(2);
    expect(scenePaintTargetFps(staticScene, 20)).toBe(2);

    const cameraScene = createScene('Camera', { elements: [createCameraElement()] });
    expect(scenePaintTargetFps(cameraScene, 60)).toBe(30);
    expect(scenePaintTargetFps(cameraScene, 20)).toBe(20);

    const browserScene = createScene('Browser', {
      elements: [createBrowserElement({ frameRate: 60 })]
    });
    expect(scenePaintTargetFps(browserScene, 60)).toBe(60);
    expect(scenePaintTargetFps(browserScene, 20)).toBe(20);
  });

  it('treats animations as dynamic and hidden sources as static', () => {
    const animated = createScene('Animated', {
      elements: [
        createTextElement({
          animation: { preset: 'fade-in', durationMs: 500, delayMs: 0, loop: false }
        })
      ]
    });
    expect(scenePaintTargetFps(animated, 60)).toBe(30);
    expect(scenePaintTargetFps(animated, 20)).toBe(20);

    const hiddenCamera = createScene('Hidden camera', {
      elements: [createCameraElement({ visible: false })]
    });
    expect(scenePaintTargetFps(hiddenCamera, 20)).toBe(2);
  });
});
