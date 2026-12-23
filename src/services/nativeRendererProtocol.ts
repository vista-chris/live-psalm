import type { SceneDocument, SceneElement } from '../scene/types';
import { resolveElementAnimation } from '../scene/animation';

export interface NativeSceneProtocol {
  supported: boolean;
  lines: string[];
  reason?: string;
}

const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const ANIMATION_PRESET_CODE: Record<string, number> = {
  none: 0,
  'fade-in': 1,
  'slide-in-left': 2,
  'slide-in-right': 3,
  'slide-up': 4,
  'slide-down': 5,
  'zoom-in': 6,
  pulse: 7,
  float: 8,
  spin: 9,
  shake: 10
};

/** UTF-8 base64 without depending on browser btoa quirks for non-Latin text. */
export function nativeBase64(value: string): string {
  return nativeBase64Bytes(new TextEncoder().encode(value));
}

export function nativeBase64Bytes(bytes: Uint8Array): string {
  let output = '';
  for (let index = 0; index < bytes.length; index += 3) {
    const a = bytes[index];
    const b = bytes[index + 1];
    const c = bytes[index + 2];
    output += B64[a >> 2];
    output += B64[((a & 0x03) << 4) | ((b ?? 0) >> 4)];
    output += b === undefined ? '=' : B64[((b & 0x0f) << 2) | ((c ?? 0) >> 6)];
    output += c === undefined ? '=' : B64[c & 0x3f];
  }
  return output;
}

/** Parses scene colours into 0..255 RGBA channels for the native protocol. */
export function nativeColor(value: string | undefined): [number, number, number, number] | null {
  const input = (value || '').trim().toLowerCase();
  if (input === 'transparent') return [0, 0, 0, 0];
  const hex = input.match(/^#([0-9a-f]{3,8})$/i)?.[1];
  if (hex) {
    if (hex.length === 3 || hex.length === 4) {
      const channels = hex.split('').map(part => parseInt(part + part, 16));
      return [channels[0], channels[1], channels[2], channels[3] ?? 255];
    }
    if (hex.length === 6 || hex.length === 8) {
      return [
        parseInt(hex.slice(0, 2), 16),
        parseInt(hex.slice(2, 4), 16),
        parseInt(hex.slice(4, 6), 16),
        hex.length === 8 ? parseInt(hex.slice(6, 8), 16) : 255
      ];
    }
  }
  const rgb = input.match(/^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,\s/]+([\d.]+%?))?\s*\)$/);
  if (rgb) {
    const channels = rgb.slice(1, 4).map(part => Math.max(0, Math.min(255, Math.round(Number(part)))));
    let alpha = 255;
    if (rgb[4]) {
      alpha = rgb[4].endsWith('%')
        ? Math.round(Number(rgb[4].slice(0, -1)) * 2.55)
        : Math.round(Number(rgb[4]) * 255);
      alpha = Math.max(0, Math.min(255, alpha));
    }
    return [channels[0], channels[1], channels[2], alpha];
  }
  return null;
}

function normalizeFrame(scene: SceneDocument, element: SceneElement) {
  const { width, height } = scene.canvas;
  const frame = element.frame;
  return [
    frame.x / width,
    frame.y / height,
    frame.width / width,
    frame.height / height
  ].map(value => Number(value.toFixed(6)));
}

function colorTokens(color: [number, number, number, number] | null): string | null {
  return color ? color.map(value => String(value)).join(' ') : null;
}

/**
 * Serializes the visually supported subset of a SceneDocument for the native
 * control host. Unsupported elements return `supported: false` so the caller
 * must keep using the Chromium/WebRTC path for that scene.
 */
export function buildNativeSceneProtocol(
  scene: SceneDocument,
  options?: {
    resolvedImageById?: Record<string, string>;
    resolvedMediaById?: Record<string, string>;
    resolvedNdiById?: Record<string, string>;
    resolvedBrowserById?: Record<string, string>;
    resolvedPresentationById?: Record<string, string>;
    resolvedTextById?: Record<string, string>;
    resolvedBackgroundImage?: string;
  }
): NativeSceneProtocol {
  const background = scene.canvas.background;
  const lines = [`scene-begin ${scene.canvas.width} ${scene.canvas.height}`];
  if (background.type === 'gradient') {
    const from = nativeColor(background.from);
    const to = nativeColor(background.to);
    if (!from || !to) {
      return { supported: false, lines: [], reason: 'Unsupported gradient scene background colour.' };
    }
    lines.push(`background-gradient ${from.join(' ')} ${to.join(' ')} ${background.angle ?? 135}`);
  } else if (background.type === 'solid') {
    const color = nativeColor(background.color);
    if (!color) return { supported: false, lines: [], reason: 'Unsupported scene background colour.' };
  lines.push(`background ${color.join(' ')}`);
  } else if (background.type === 'image') {
    let source = options?.resolvedBackgroundImage || background.src || '';
    if (!source) return { supported: false, lines: [], reason: 'Image scene background source is missing.' };
    if (source.startsWith('file://')) {
      try {
        source = decodeURIComponent(new URL(source).pathname).replace(/^\/([A-Za-z]:)/, '$1');
      } catch {
        return { supported: false, lines: [], reason: 'Invalid scene background image URL.' };
      }
    }
    if (!/^[A-Za-z]:[\\/]/.test(source) && !source.startsWith('\\\\')) {
      return { supported: false, lines: [], reason: 'Image scene backgrounds need native asset resolution.' };
    }
    lines.push(`background-image ${nativeBase64(source)}`);
  } else {
    return { supported: false, lines: [], reason: 'Unsupported scene background type.' };
  }
  const elements = [...scene.elements].sort((a, b) => a.zIndex - b.zIndex);
  const hasPresentation = elements.some(element => element.type === 'presentation' && element.visible);
  let layerIndex = 0;
  for (const element of elements) {
    if (!element.visible || element.type === 'audioInput') continue;
    if (hasPresentation && element.type === 'text' && element.binding?.startsWith('slide.')) {
      continue;
    }
    const frame = element.frame;
    if ((frame.rotation || 0) !== 0 || (frame.opacity ?? 1) !== 1) {
      return { supported: false, lines: [], reason: `Transformed ${element.type} elements are not native yet.` };
    }
    if ((element.blur ?? 0) > 0 && element.type !== 'image') {
      return { supported: false, lines: [], reason: `Blurred ${element.type} elements are not native yet.` };
    }
    const rect = normalizeFrame(scene, element).join(' ');
    let emitted = false;
    if (element.type === 'text') {
      if ((element.letterSpacing ?? 0) !== 0) {
        return { supported: false, lines: [], reason: 'Letter-spaced text is not native yet.' };
      }
      let content = element.content;
      if (element.binding) {
        const resolved = options?.resolvedTextById?.[element.id];
        if (resolved === undefined) {
          return { supported: false, lines: [], reason: `Text binding ${element.binding} is not resolved yet.` };
        }
        content = resolved;
      }
      const color = nativeColor(element.color);
      if (!color) return { supported: false, lines: [], reason: 'Unsupported text colour.' };
      const rawWeight = String(element.fontWeight).toLowerCase();
      const weight =
        rawWeight === 'bold' ? 700 :
        rawWeight === 'normal' ? 400 :
        rawWeight === 'medium' ? 500 :
        rawWeight === 'semibold' ? 600 : Math.round(Number(rawWeight) || 600);
      const align = element.align === 'left' ? 0 : element.align === 'right' ? 2 : 1;
      content = element.uppercase ? content.toUpperCase() : content;
      let textLine =
        `layer-text ${rect} ${element.fontSize} ${weight} ${align} ${element.shadow ? 1 : 0} ` +
        `${color.join(' ')} ${nativeBase64(element.fontFamily || 'Segoe UI')} ${nativeBase64(content)} ` +
        `${Math.max(0, element.padding ?? 0)} ${element.lineHeight ?? 1.25} ` +
        `${element.verticalAlign === 'top' ? 0 : element.verticalAlign === 'bottom' ? 2 : 1}`;
      if ((element.backgroundOpacity ?? 0) > 0) {
        const background = nativeColor(element.backgroundColor || '#000000');
        if (!background) return { supported: false, lines: [], reason: 'Unsupported text background colour.' };
        textLine += ` ${element.backgroundOpacity} ${background.join(' ')} ${Math.max(0, element.radius ?? 0)}`;
      }
      lines.push(textLine);
      emitted = true;
    } else if (element.type === 'shape') {
      if (element.kind !== 'rect' && element.kind !== 'circle') {
        return { supported: false, lines: [], reason: 'Only rectangle and ellipse shapes are native so far.' };
      }
      const circleFlag = element.kind === 'circle' ? 1 : 0;
      const fillOpacity = element.fillOpacity ?? 1;
      const withOpacity = (color: [number, number, number, number]) =>
        [color[0], color[1], color[2], Math.round(color[3] * fillOpacity)].join(' ');
      if (element.fillType === 'linear' || element.fillType === 'radial') {
        const from = nativeColor(element.gradientFrom || element.fill);
        const to = nativeColor(element.gradientTo || element.fill);
        if (!from || !to) return { supported: false, lines: [], reason: 'Unsupported shape gradient colour.' };
        lines.push(
          `layer-gradient ${rect} ${withOpacity(from)} ${withOpacity(to)} ` +
          `${element.gradientAngle ?? 90} ${Math.max(0, element.radius ?? 0)} ` +
          `${element.fillType === 'radial' ? 2 : 1} ${circleFlag}`
        );
      } else {
        const color = nativeColor(element.fill);
        if (!color) return { supported: false, lines: [], reason: 'Unsupported shape colour.' };
        lines.push(
          `layer-solid ${rect} ${withOpacity(color)} ${Math.max(0, element.radius ?? 0)} ${circleFlag}`
        );
      }
      emitted = true;
    } else if (element.type === 'image') {
      let source = options?.resolvedImageById?.[element.id] || element.src;
      if (!source && element.assetId) {
        return { supported: false, lines: [], reason: 'Media-library images need native asset resolution.' };
      }
      if (source.startsWith('file://')) {
        try {
          source = decodeURIComponent(new URL(source).pathname).replace(/^\/([A-Za-z]:)/, '$1');
        } catch {
          return { supported: false, lines: [], reason: 'Invalid image file URL.' };
        }
      }
      if (!/^[A-Za-z]:[\\/]/.test(source) && !source.startsWith('\\\\')) {
        return { supported: false, lines: [], reason: 'Only local file images are native so far.' };
      }
      lines.push(`layer-image ${rect} ${element.fit === 'cover' ? 1 : 0} ${nativeBase64(source)}`);
      emitted = true;
    } else if (element.type === 'media') {
      let source = options?.resolvedMediaById?.[element.id] || element.src;
      if (!source && element.assetId) {
        return { supported: false, lines: [], reason: 'Media-library video needs native asset resolution.' };
      }
      if (source.startsWith('file://')) {
        try {
          source = decodeURIComponent(new URL(source).pathname).replace(/^\/([A-Za-z]:)/, '$1');
        } catch {
          return { supported: false, lines: [], reason: 'Invalid media file URL.' };
        }
      }
      if (!/^[A-Za-z]:[\\/]/.test(source) && !source.startsWith('\\\\')) {
        return { supported: false, lines: [], reason: 'Only local file video is native so far.' };
      }
      lines.push(
        `layer-media ${rect} ${element.fit === 'cover' ? 1 : 0} ${element.loop ? 1 : 0} ${nativeBase64(source)}`
      );
      emitted = true;
    } else if (element.type === 'display' || element.type === 'window') {
      if (!element.sourceId) {
        return { supported: false, lines: [], reason: 'Capture source id is missing.' };
      }
      lines.push(
        `layer-capture ${rect} ${element.fit === 'cover' ? 1 : 0} ${nativeBase64(element.sourceId)}`
      );
      emitted = true;
    } else if (element.type === 'camera') {
      if (element.deviceId && element.deviceId !== 'default') {
        return { supported: false, lines: [], reason: 'Specific camera device mapping is not native yet.' };
      }
      lines.push(
        `layer-camera ${rect} ${element.fit === 'cover' ? 1 : 0} ${element.mirror ? 1 : 0} 0`
      );
      emitted = true;
    } else if (element.type === 'presentation') {
      const rawUrl = options?.resolvedPresentationById?.[element.id];
      if (!rawUrl) {
        return { supported: false, lines: [], reason: 'Presentation snapshot texture is not available yet.' };
      }
      lines.push(`layer-ndi ${rect} ${element.fit === 'cover' ? 1 : 0} ${nativeBase64(rawUrl)}`);
      emitted = true;
    } else if (element.type === 'browser' && /^ndi:\/\//i.test(element.url)) {
      const rawUrl = options?.resolvedNdiById?.[element.id];
      if (!rawUrl) {
        return { supported: false, lines: [], reason: 'NDI raw stream is not resolved yet.' };
      }
      lines.push(`layer-ndi ${rect} 0 ${nativeBase64(rawUrl)}`);
      emitted = true;
    } else if (element.type === 'browser') {
      const rawUrl = options?.resolvedBrowserById?.[element.id];
      if (!rawUrl) {
        return { supported: false, lines: [], reason: 'Browser source raw texture is not resolved yet.' };
      }
      lines.push(`layer-ndi ${rect} 0 ${nativeBase64(rawUrl)}`);
      emitted = true;
    } else {
      return { supported: false, lines: [], reason: `${element.type} sources are not native yet.` };
    }
    if (emitted) {
      if (element.type === 'image' && (element.blur ?? 0) > 0) {
        lines.push(`layer-blur ${layerIndex} ${element.blur}`);
      }
      if (element.type === 'text' && element.italic) {
        lines.push(`layer-text-style ${layerIndex} 1`);
      }
      if (element.type === 'browser' && element.mirror) {
        lines.push(`layer-mirror ${layerIndex} 1`);
      }
      if ((element.type === 'camera' || element.type === 'browser' ||
           element.type === 'display' || element.type === 'window') && element.flipVertical) {
        lines.push(`layer-flip-vertical ${layerIndex} 1`);
      }
      if (element.type !== 'text' && element.type !== 'shape' && 'radius' in element &&
          Number(element.radius) > 0) {
        lines.push(`layer-clip ${layerIndex} ${Number(element.radius)}`);
      }
      const crop = element.crop;
      if (crop && ((crop.left ?? 0) > 0 || (crop.top ?? 0) > 0 ||
          (crop.right ?? 0) > 0 || (crop.bottom ?? 0) > 0)) {
        lines.push(
          `layer-crop ${layerIndex} ${Math.max(0, crop.left ?? 0)} ${Math.max(0, crop.top ?? 0)} ` +
          `${Math.max(0, crop.right ?? 0)} ${Math.max(0, crop.bottom ?? 0)}`
        );
      }
      const animation = resolveElementAnimation(element, scene.groups);
      if (animation && animation.preset !== 'none') {
        lines.push(
          `layer-animation ${layerIndex} ${ANIMATION_PRESET_CODE[animation.preset] ?? 0} ` +
          `${Math.max(1, animation.durationMs)} ${Math.max(0, animation.delayMs || 0)} ` +
          `${animation.loop ? 1 : 0} ${animation.easing === 'linear' ? 0 : animation.easing === 'ease-in-out' ? 2 : 1}`
        );
      }
      layerIndex += 1;
    }
  }
  const transition = scene.transition;
  if (transition && transition.type !== 'cut' && transition.durationMs > 0) {
    const transitionCode =
      transition.type === 'slide-left' ? 2 :
      transition.type === 'zoom' ? 3 : 1;
    lines.push(`transition ${transitionCode} ${Math.max(0, transition.durationMs)}`);
  }
  lines.push('scene-commit');
  return { supported: true, lines };
}
