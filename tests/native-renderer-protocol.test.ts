import { describe, expect, it } from 'vitest';
import {
  buildNativeSceneProtocol,
  nativeBase64,
  nativeColor
} from '../src/services/nativeRendererProtocol';
import {
  createImageElement,
  createCameraElement,
  createCaptureElement,
  createNdiElement,
  createBrowserElement,
  createPresentationElement,
  createMediaElement,
  createScene,
  createShapeElement,
  createTextElement
} from '../src/scene/types';

function decodeNativeBase64(value: string) {
  return Buffer.from(value, 'base64').toString('utf8');
}

describe('native renderer protocol', () => {
  it('parses scene colours into RGBA protocol channels', () => {
    expect(nativeColor('#0e0e10')).toEqual([14, 14, 16, 255]);
    expect(nativeColor('#fff')).toEqual([255, 255, 255, 255]);
    expect(nativeColor('rgba(10, 20, 30, 0.5)')).toEqual([10, 20, 30, 128]);
    expect(nativeColor('not-a-colour')).toBeNull();
    expect(decodeNativeBase64(nativeBase64('LIVE — Ψαλμοί'))).toBe('LIVE — Ψαλμοί');
  });

  it('serializes solid backgrounds, shapes, text and local images', () => {
    const text = createTextElement({
      content: 'Welcome to worship',
      fontFamily: 'Segoe UI',
      fontSize: 72,
      fontWeight: '700',
      color: '#fefefe',
      shadow: true,
      binding: null,
      letterSpacing: 0,
      backgroundOpacity: 0,
      frame: { x: 160, y: 120, width: 1600, height: 300 },
      zIndex: 2
    });
    const shape = createShapeElement({
      fill: 'rgba(10, 10, 12, 0.72)',
      fillType: 'solid',
      frame: { x: 0, y: 820, width: 1920, height: 180 },
      zIndex: 1
    });
    const image = createImageElement({
      src: 'C:\\Live Psalms\\media\\logo.png',
      fit: 'contain',
      frame: { x: 1600, y: 80, width: 200, height: 120 },
      zIndex: 0
    });
    const scene = createScene('Native protocol test', {
      canvas: { width: 1920, height: 1080, background: { type: 'solid', color: '#0e0e10' } },
      elements: [text, shape, image]
    });
    const result = buildNativeSceneProtocol(scene);
    expect(result.supported).toBe(true);
    expect(result.lines[0]).toBe('scene-begin 1920 1080');
    expect(result.lines[1]).toBe('background 14 14 16 255');
    expect(result.lines[2]).toMatch(/^layer-image 0\.833333 0\.074074 0\.104167 0\.111111 0 /);
    expect(decodeNativeBase64(result.lines[2].split(' ')[6])).toBe('C:\\Live Psalms\\media\\logo.png');
    expect(result.lines.find(line => line.startsWith('layer-solid ')))
      .toBe('layer-solid 0 0.759259 1 0.166667 10 10 12 184 16 0');
    const textLine = result.lines.find(line => line.startsWith('layer-text '))!;
    expect(textLine).toMatch(/^layer-text 0\.083333 0\.111111 0\.833333 0\.277778 72 700 1 1 254 254 254 255 /);
    const textTokens = textLine.split(' ');
    expect(decodeNativeBase64(textTokens[13])).toBe('Segoe UI');
    expect(decodeNativeBase64(textTokens[14])).toBe('Welcome to worship');
    expect(textTokens[15]).toBe('24');
    expect(textTokens[16]).toBe('1.25');
    expect(textTokens[17]).toBe('1');
    expect(result.lines.at(-1)).toBe('scene-commit');
    expect(result.lines).toContain('transition 1 400');
  });

  it('falls back to Chromium when a scene uses unsupported sources', () => {
    const base = {
      canvas: { width: 1920, height: 1080, background: { type: 'solid' as const, color: '#000000' } }
    };
    const media = createMediaElement({ src: 'https://example.com/loop.mp4' });
    expect(buildNativeSceneProtocol(createScene('Media', { ...base, elements: [media] }))).toMatchObject({
      supported: false,
      reason: expect.stringContaining('local file video')
    });
    const gradient = createScene('Gradient', {
      canvas: { width: 1920, height: 1080, background: { type: 'gradient', from: '#000000', to: '#ffffff' } }
    });
    const gradientProtocol = buildNativeSceneProtocol(gradient);
    expect(gradientProtocol.supported).toBe(true);
    expect(gradientProtocol.lines[1]).toBe('background-gradient 0 0 0 255 255 255 255 255 135');
    const imageBackground = createScene('Image background', {
      canvas: { width: 1920, height: 1080, background: { type: 'image', src: 'C:\\images\\bg.jpg' } }
    });
    expect(buildNativeSceneProtocol(imageBackground).supported).toBe(true);
  });

  it('serializes linear and radial shape gradients', () => {
    const linear = createShapeElement({
      fillType: 'linear',
      gradientFrom: '#000000',
      gradientTo: '#ffffff',
      gradientAngle: 90,
      radius: 12,
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const linearResult = buildNativeSceneProtocol(createScene('Linear shape', { elements: [linear] }));
    expect(linearResult.supported).toBe(true);
    expect(linearResult.lines[2]).toBe('layer-gradient 0 0 1 1 0 0 0 255 255 255 255 255 90 12 1 0');

    const radial = createShapeElement({
      fillType: 'radial',
      gradientFrom: '#ff0000',
      gradientTo: '#0000ff',
      radius: 0,
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const radialResult = buildNativeSceneProtocol(createScene('Radial shape', { elements: [radial] }));
    expect(radialResult.lines[2]).toBe('layer-gradient 0 0 1 1 255 0 0 255 0 0 255 255 90 0 2 0');
  });

  it('serializes ellipse shapes with solid and gradient fills', () => {
    const circle = createShapeElement({
      kind: 'circle',
      fill: '#ff0000',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const solid = buildNativeSceneProtocol(createScene('Circle', { elements: [circle] }));
    expect(solid.supported).toBe(true);
    expect(solid.lines[2]).toBe('layer-solid 0 0 1 1 255 0 0 255 16 1');
    const gradientCircle = createShapeElement({
      kind: 'circle',
      fill: '#ff0000',
      fillType: 'radial',
      gradientFrom: '#ff0000',
      gradientTo: '#0000ff',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const radial = buildNativeSceneProtocol(createScene('Gradient circle', { elements: [gradientCircle] }));
    expect(radial.supported).toBe(true);
    expect(radial.lines[2]!.endsWith(' 90 16 2 1')).toBe(true);
  });

  it('uses a pre-resolved local path for a media-vault image', () => {
    const image = createImageElement({
      src: '',
      assetId: 'vault-image-1',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const scene = createScene('Vault image', { elements: [image] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const resolved = buildNativeSceneProtocol(scene, {
      resolvedImageById: { [image.id]: 'C:\\Users\\test\\AppData\\Local\\Temp\\vault.png' }
    });
    expect(resolved.supported).toBe(true);
    expect(decodeNativeBase64(resolved.lines[2].split(' ')[6])).toBe(
      'C:\\Users\\test\\AppData\\Local\\Temp\\vault.png'
    );
  });

  it('serializes per-element and group animation timelines', () => {
    const animated = createTextElement({
      content: 'Animated',
      frame: { x: 100, y: 100, width: 1000, height: 200 },
      zIndex: 0,
      animation: { preset: 'slide-in-left', durationMs: 600, delayMs: 100, loop: false, easing: 'ease-out' }
    });
    const result = buildNativeSceneProtocol(createScene('Animated', { elements: [animated] }));
    expect(result.supported).toBe(true);
    expect(result.lines).toContain('layer-animation 0 2 600 100 0 1');

    const grouped = createTextElement({ content: 'Grouped', zIndex: 0, groupId: 'group-1' });
    const groupScene = createScene('Grouped animation', {
      elements: [grouped],
      groups: [
        {
          id: 'group-1',
          name: 'Group',
          animation: { preset: 'pulse', durationMs: 1000, delayMs: 0, loop: true, easing: 'linear' }
        }
      ]
    });
    expect(buildNativeSceneProtocol(groupScene).lines).toContain('layer-animation 0 7 1000 0 1 0');
  });

  it('serializes a pre-resolved local media file into layer-media', () => {
    const media = createMediaElement({
      src: '',
      assetId: 'vault-video',
      loop: true,
      fit: 'cover',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const scene = createScene('Media', { elements: [media] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const resolved = buildNativeSceneProtocol(scene, {
      resolvedMediaById: { [media.id]: 'C:\\Temp\\clip.mp4' }
    });
    expect(resolved.supported).toBe(true);
    expect(resolved.lines[2]).toMatch(/^layer-media 0 0 1 1 1 1 /);
    expect(decodeNativeBase64(resolved.lines[2].split(' ')[7])).toBe('C:\\Temp\\clip.mp4');
  });

  it('serializes the default camera and falls back for an opaque browser device id', () => {
    const camera = createCameraElement({
      deviceId: '',
      fit: 'cover',
      mirror: true,
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const result = buildNativeSceneProtocol(createScene('Camera', { elements: [camera] }));
    expect(result.supported).toBe(true);
    expect(result.lines[2]).toBe('layer-camera 0 0 1 1 1 1 0');
    const specific = createCameraElement({
      deviceId: 'browser-opaque-device-id',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    expect(buildNativeSceneProtocol(createScene('Specific camera', { elements: [specific] })).supported).toBe(false);
  });

  it('serializes desktop and window capture layers', () => {
    const display = createCaptureElement('display', {
      sourceId: 'screen:1:0',
      fit: 'cover',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const displayResult = buildNativeSceneProtocol(createScene('Display', { elements: [display] }));
    expect(displayResult.supported).toBe(true);
    expect(displayResult.lines[2]).toMatch(/^layer-capture 0 0 1 1 1 /);
    expect(decodeNativeBase64(displayResult.lines[2].split(' ')[6])).toBe('screen:1:0');
    const window = createCaptureElement('window', {
      sourceId: 'window:12345:0',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    expect(buildNativeSceneProtocol(createScene('Window', { elements: [window] })).supported).toBe(true);
  });

  it('serializes a resolved NDI raw-frame stream', () => {
    const ndi = createNdiElement('Studio Camera', {
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const scene = createScene('NDI', { elements: [ndi] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const result = buildNativeSceneProtocol(scene, {
      resolvedNdiById: { [ndi.id]: 'http://127.0.0.1:4567/raw' }
    });
    expect(result.supported).toBe(true);
    expect(result.lines[2]).toMatch(/^layer-ndi 0 0 1 1 0 /);
    expect(decodeNativeBase64(result.lines[2].split(' ')[6])).toBe('http://127.0.0.1:4567/raw');
  });

  it('serializes an Electron browser-source raw texture endpoint', () => {
    const browser = createBrowserElement({
      url: 'https://example.com/animated',
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const scene = createScene('Browser', { elements: [browser] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const result = buildNativeSceneProtocol(scene, {
      resolvedBrowserById: { [browser.id]: 'http://127.0.0.1:5678/browser/abc/raw' }
    });
    expect(result.supported).toBe(true);
    expect(result.lines[2]).toMatch(/^layer-ndi 0 0 1 1 0 /);
    expect(decodeNativeBase64(result.lines[2].split(' ')[6])).toBe(
      'http://127.0.0.1:5678/browser/abc/raw'
    );
  });

  it('serializes a presentation snapshot raw texture and falls back without it', () => {
    const presentation = createPresentationElement({
      showBackground: true,
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    const scene = createScene('Presentation', { elements: [presentation] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const result = buildNativeSceneProtocol(scene, {
      resolvedPresentationById: {
        [presentation.id]: 'http://127.0.0.1:5678/browser/presentation/raw'
      }
    });
    expect(result.supported).toBe(true);
    expect(result.lines[2]).toMatch(/^layer-ndi 0 0 1 1 /);
    const suppressed = createPresentationElement({
      showBackground: false,
      frame: { x: 0, y: 0, width: 1920, height: 1080 }
    });
    expect(buildNativeSceneProtocol(createScene('Snapshot with suppressed page background', { elements: [suppressed] }), {
      resolvedPresentationById: { [suppressed.id]: 'http://127.0.0.1:5678/browser/p/raw' }
    }).supported).toBe(true);
  });

  it('serializes vertical flip for camera, browser and NDI source layers', () => {
    const camera = createCameraElement({ flipVertical: true, frame: { x: 0, y: 0, width: 1920, height: 1080 } });
    const cameraResult = buildNativeSceneProtocol(createScene('Flipped camera', { elements: [camera] }));
    expect(cameraResult.supported).toBe(true);
    expect(cameraResult.lines).toContain('layer-flip-vertical 0 1');

    const ndi = createNdiElement('Studio Camera', { flipVertical: true });
    const ndiResult = buildNativeSceneProtocol(createScene('Flipped NDI', { elements: [ndi] }), {
      resolvedNdiById: { [ndi.id]: 'http://127.0.0.1:4567/raw' }
    });
    expect(ndiResult.lines).toContain('layer-flip-vertical 0 1');

    const browser = createBrowserElement({ url: 'https://example.com', flipVertical: true });
    const browserResult = buildNativeSceneProtocol(createScene('Flipped browser', { elements: [browser] }), {
      resolvedBrowserById: { [browser.id]: 'http://127.0.0.1:5678/browser/abc/raw' }
    });
    expect(browserResult.lines).toContain('layer-flip-vertical 0 1');

    const normal = createCameraElement({ frame: { x: 0, y: 0, width: 1920, height: 1080 } });
    expect(buildNativeSceneProtocol(createScene('Normal camera', { elements: [normal] })).lines)
      .not.toContain('layer-flip-vertical 0 1');
  });

  it('serializes horizontal mirror for browser and NDI source layers', () => {
    const ndi = createNdiElement('Studio Camera', { mirror: true });
    const ndiResult = buildNativeSceneProtocol(createScene('Mirrored NDI', { elements: [ndi] }), {
      resolvedNdiById: { [ndi.id]: 'http://127.0.0.1:4567/raw' }
    });
    expect(ndiResult.supported).toBe(true);
    expect(ndiResult.lines).toContain('layer-mirror 0 1');

    const browser = createBrowserElement({ url: 'https://example.com', mirror: true });
    const browserResult = buildNativeSceneProtocol(createScene('Mirrored browser', { elements: [browser] }), {
      resolvedBrowserById: { [browser.id]: 'http://127.0.0.1:5678/browser/abc/raw' }
    });
    expect(browserResult.supported).toBe(true);
    expect(browserResult.lines).toContain('layer-mirror 0 1');

    const normal = createBrowserElement({ url: 'https://example.com' });
    expect(buildNativeSceneProtocol(createScene('Normal browser', { elements: [normal] }), {
      resolvedBrowserById: { [normal.id]: 'http://127.0.0.1:5678/browser/abc/raw' }
    }).lines).not.toContain('layer-mirror 0 1');
  });

  it('serializes native scene transition types and duration', () => {
    const base = createScene('Transitions', {
      elements: [],
      transition: { type: 'slide-left', durationMs: 250 }
    });
    const slide = buildNativeSceneProtocol(base);
    expect(slide.lines).toContain('transition 2 250');
    expect(slide.lines.at(-1)).toBe('scene-commit');
    const cut = buildNativeSceneProtocol({
      ...base,
      transition: { type: 'cut', durationMs: 500 }
    });
    expect(cut.lines.some(line => line.startsWith('transition '))).toBe(false);
    const zoom = buildNativeSceneProtocol({
      ...base,
      transition: { type: 'zoom', durationMs: 300 }
    });
    expect(zoom.lines).toContain('transition 3 300');
  });

  it('serializes resolved live slide/theme text bindings', () => {
    const bound = createTextElement({
      content: 'Fallback',
      binding: 'slide.content',
      frame: { x: 100, y: 100, width: 1600, height: 500 },
      zIndex: 0
    });
    const scene = createScene('Bound lyric', { elements: [bound] });
    expect(buildNativeSceneProtocol(scene).supported).toBe(false);
    const result = buildNativeSceneProtocol(scene, {
      resolvedTextById: { [bound.id]: 'Amazing grace, how sweet the sound' }
    });
    expect(result.supported).toBe(true);
    const textLine = result.lines.find(line => line.startsWith('layer-text '))!;
    expect(decodeNativeBase64(textLine.split(' ')[14])).toBe('Amazing grace, how sweet the sound');
  });

  it('serializes native image blur/crop and falls back for non-image blur', () => {
    const image = createImageElement({
      src: 'C:\\media\\background.png',
      frame: { x: 0, y: 0, width: 1920, height: 1080 },
      blur: 8
    });
    const blurred = buildNativeSceneProtocol(createScene('Blurred', { elements: [image] }));
    expect(blurred.supported).toBe(true);
    expect(blurred.lines).toContain('layer-blur 0 8');
    const blurredText = createTextElement({
      content: 'Soft', blur: 4, frame: { x: 0, y: 0, width: 800, height: 120 }
    });
    expect(buildNativeSceneProtocol(createScene('Blurred text', { elements: [blurredText] })))
      .toMatchObject({ supported: false, reason: expect.stringContaining('Blurred text') });
    const cropped = createImageElement({
      src: 'C:\\media\\background.png',
      frame: { x: 0, y: 0, width: 1920, height: 1080 },
      radius: 24,
      crop: { left: 0.1, top: 0, right: 0, bottom: 0 }
    });
    const croppedResult = buildNativeSceneProtocol(createScene('Cropped', { elements: [cropped] }));
    expect(croppedResult.supported).toBe(true);
    expect(croppedResult.lines).toContain('layer-crop 0 0.1 0 0 0');
    expect(croppedResult.lines).toContain('layer-clip 0 24');
  });

  it('serializes rounded background-backed text', () => {
    const backed = createTextElement({
      content: 'Caption',
      backgroundColor: '#112233',
      backgroundOpacity: 0.6,
      radius: 20,
      frame: { x: 100, y: 800, width: 1000, height: 160 },
      zIndex: 0
    });
    const result = buildNativeSceneProtocol(createScene('Backed text', { elements: [backed] }));
    expect(result.supported).toBe(true);
    const textLine = result.lines.find(line => line.startsWith('layer-text '))!;
    expect(textLine.endsWith('0.6 17 34 51 255 20')).toBe(true);
  });

  it('serializes a native image scene background or falls back until resolved', () => {
    const base = {
      elements: [],
      transition: { type: 'cut' as const, durationMs: 0 }
    };
    const local = buildNativeSceneProtocol(createScene('Local image background', {
      ...base,
      canvas: { width: 1920, height: 1080, background: { type: 'image', src: 'C:\\media\\bg.png' } }
    }));
    expect(local.supported).toBe(true);
    expect(local.lines[1]).toBe(`background-image ${Buffer.from('C:\\media\\bg.png').toString('base64')}`);
    const remote = createScene('Remote image background', {
      ...base,
      canvas: { width: 1920, height: 1080, background: { type: 'image', src: 'blob:remote-bg' } }
    });
    expect(buildNativeSceneProtocol(remote).supported).toBe(false);
    const resolved = buildNativeSceneProtocol(remote, { resolvedBackgroundImage: 'C:\\cache\\bg.png' });
    expect(resolved.supported).toBe(true);
    expect(decodeNativeBase64(resolved.lines[1].split(' ')[1])).toBe('C:\\cache\\bg.png');
  });

  it('serializes italic text and falls back for letter spacing', () => {
    const italic = createTextElement({ content: 'Italic', italic: true, frame: { x: 0, y: 0, width: 800, height: 120 } });
    const italicResult = buildNativeSceneProtocol(createScene('Italic', { elements: [italic] }));
    expect(italicResult.supported).toBe(true);
    expect(italicResult.lines).toContain('layer-text-style 0 1');
    const spaced = createTextElement({ content: 'Spaced', letterSpacing: 2.5, frame: { x: 0, y: 0, width: 800, height: 120 } });
    expect(buildNativeSceneProtocol(createScene('Spaced', { elements: [spaced] })))
      .toMatchObject({ supported: false, reason: expect.stringContaining('Letter-spaced') });
  });
});
