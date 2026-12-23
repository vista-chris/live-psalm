import { describe, expect, it } from 'vitest';
import { sceneHasAudio } from '../src/scene/audioSources';
import {
  createAudioInputElement,
  createBrowserElement,
  createMediaElement,
  createNdiElement,
  createScene,
  createSceneSourceElement
} from '../src/scene/types';

describe('scene audio detection for multiview meters', () => {
  it('detects visible audio inputs and enabled media audio', () => {
    expect(sceneHasAudio(createScene('Audio input', {
      elements: [createAudioInputElement({ visible: false })]
    }))).toBe(false);
    expect(sceneHasAudio(createScene('Audio input', {
      elements: [createAudioInputElement({ visible: true })]
    }))).toBe(true);
    expect(sceneHasAudio(createScene('Muted media', {
      elements: [createMediaElement({ audioEnabled: false })]
    }))).toBe(false);
    expect(sceneHasAudio(createScene('Media audio', {
      elements: [createMediaElement({ audioEnabled: true, src: 'C:\\media\\clip.mp4' })]
    }))).toBe(true);
  });

  it('detects NDI sources and scenes that nest an audio-bearing scene', () => {
    expect(sceneHasAudio(createScene('NDI', { elements: [createNdiElement('Studio Camera')] }))).toBe(true);
    expect(sceneHasAudio(createScene('Browser', {
      elements: [createBrowserElement({ url: 'https://example.com' })]
    }))).toBe(false);

    const nested = createScene('Worship audio', {
      elements: [createMediaElement({ audioEnabled: true, src: 'C:\\media\\clip.mp4' })]
    });
    const wrapper = createScene('Wrapper', {
      elements: [createSceneSourceElement({ sceneId: nested.id })]
    });
    expect(sceneHasAudio(wrapper, { [nested.id]: nested })).toBe(true);
    expect(sceneHasAudio(wrapper, {})).toBe(false);
  });
});
