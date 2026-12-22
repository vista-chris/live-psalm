import { describe, expect, it } from 'vitest';
import {
  createBrowserElement,
  createCameraElement,
  createMediaElement,
  createScene,
  createSceneSourceElement
} from '../src/scene/types';
import { SceneActivationGraph } from '../src/scene/sceneActivation';

describe('scene activation graph', () => {
  it('marks only visible elements as active and exposes required source keys', () => {
    const graph = new SceneActivationGraph();
    const camera = createCameraElement({ deviceId: 'cam-a' });
    const hiddenBrowser = createBrowserElement({ url: 'ndi://Hidden', visible: false });
    const hiddenMedia = createMediaElement({ visible: false });
    const scene = createScene('Sunday', { elements: [camera, hiddenBrowser, hiddenMedia] });

    graph.updateSurface('broadcast', scene, {});
    let snapshot = graph.getSnapshot();
    expect(snapshot.elementsBySurface.broadcast).toEqual([camera.id]);
    expect(snapshot.activeSourceKeys).toEqual(['camera:cam-a']);
    expect(snapshot.activeSceneIds).toEqual([scene.id]);

    const visibleBrowser = { ...hiddenBrowser, visible: true };
    graph.updateSurface('broadcast', { ...scene, elements: [camera, visibleBrowser, hiddenMedia] }, {});
    snapshot = graph.getSnapshot();
    expect(snapshot.elementsBySurface.broadcast).toEqual([camera.id, visibleBrowser.id]);
    expect(snapshot.activeSourceKeys).toContain(`browser:${visibleBrowser.id}:ndi://Hidden`);
  });

  it('follows visible nested scenes and ignores hidden scene sources', () => {
    const graph = new SceneActivationGraph();
    const nestedCamera = createCameraElement({ deviceId: 'nested-cam' });
    const nested = createScene('Nested', { elements: [nestedCamera] });
    const nestedSource = createSceneSourceElement({ sceneId: nested.id });
    const hiddenSource = createSceneSourceElement({ sceneId: nested.id, visible: false });
    const root = createScene('Root', { elements: [nestedSource, hiddenSource] });

    graph.updateSurface('preview', root, { [nested.id]: nested });
    let snapshot = graph.getSnapshot();
    expect(snapshot.activeSceneIds.sort()).toEqual([root.id, nested.id].sort());
    expect(snapshot.activeSourceKeys).toEqual(['camera:nested-cam']);

    graph.updateSurface('preview', { ...root, elements: [{ ...nestedSource, visible: false }, hiddenSource] }, {
      [nested.id]: nested
    });
    snapshot = graph.getSnapshot();
    expect(snapshot.activeSceneIds).toEqual([root.id]);
    expect(snapshot.activeSourceKeys).toEqual([]);
  });

  it('references are shared across surfaces and released with the surface', () => {
    const graph = new SceneActivationGraph();
    const camera = createCameraElement({ deviceId: 'cam-shared' });
    const scene = createScene('Shared', { elements: [camera] });

    graph.updateSurface('preview', scene, {});
    graph.updateSurface('multiview', scene, {});
    let snapshot = graph.getSnapshot();
    expect(snapshot.elementsBySurface.broadcast).toBeUndefined();
    expect(snapshot.elementsBySurface.preview).toEqual([camera.id]);
    expect(snapshot.elementsBySurface.multiview).toEqual([camera.id]);
    expect(snapshot.activeSourceKeys).toEqual(['camera:cam-shared']);

    graph.removeSurface('preview');
    snapshot = graph.getSnapshot();
    expect(snapshot.elementsBySurface.preview).toBeUndefined();
    expect(snapshot.activeSourceKeys).toEqual(['camera:cam-shared']);
    graph.removeSurface('multiview');
    expect(graph.getSnapshot().activeSourceKeys).toEqual([]);
  });

  it('does not loop forever on cyclic nested scenes', () => {
    const graph = new SceneActivationGraph();
    const a = createScene('A');
    const b = createScene('B', { elements: [createSceneSourceElement({ sceneId: a.id })] });
    a.elements.push(createSceneSourceElement({ sceneId: b.id }));
    graph.updateSurface('editor', a, { [a.id]: a, [b.id]: b });
    expect(graph.getSnapshot().activeSceneIds.sort()).toEqual([a.id, b.id].sort());
  });

  it('keeps an unaffected surface element list stable while the editor draft changes', () => {
    const graph = new SceneActivationGraph();
    const camera = createCameraElement({ deviceId: 'broadcast-cam' });
    const broadcast = createScene('Broadcast', { elements: [camera] });
    const draft = createScene('Draft');
    graph.updateSurface('broadcast', broadcast, {});
    graph.updateSurface('editor', draft, {});

    const before = graph.getSurfaceElements('broadcast');
    const draftBefore = graph.getSurfaceElements('editor');
    let notifications = 0;
    const unsubscribe = graph.subscribeSurface(() => {
      notifications += 1;
    });

    const browser = createBrowserElement({ url: 'https://example.com/overlay' });
    graph.updateSurface('editor', { ...draft, elements: [...draft.elements, browser] }, {});
    expect(notifications).toBe(1);
    expect(graph.getSurfaceElements('broadcast')).toBe(before);
    expect(graph.getSurfaceElements('editor')).not.toBe(draftBefore);
    expect(graph.getSurfaceElements('editor')).toEqual([browser.id]);
    unsubscribe();
  });
});
