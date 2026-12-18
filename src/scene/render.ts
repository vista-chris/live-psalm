import { Slide, Theme } from '../types/presentation';
import { resolveSource } from './assetUrls';
import { drawPresentationSlideIntoFrame } from '../presentation/raster';
import { resolveEffectiveBackground } from '../services/slideBackground';
import type { BackgroundLayer } from '../services/slideBackground';
import { evaluateElementAnimation, resolveElementAnimation } from './animation';
import {
  BrowserElement,
  CaptureElement,
  MediaElement,
  SceneDocument,
  SceneElement,
  PresentationElement,
  SceneSourceElement,
  TextElement,
  VideoDeviceElement
} from './types';

const imageCache = new Map<string, HTMLImageElement>();

function getImage(src: string): HTMLImageElement | null {
  if (!src) return null;
  const cached = imageCache.get(src);
  if (cached && cached.complete && cached.naturalWidth > 0) return cached;
  if (cached) return null;
  const image = new Image();
  image.crossOrigin = 'anonymous';
  image.onload = () => imageCache.set(src, image);
  image.src = src;
  imageCache.set(src, image);
  return null;
}

function croppedSource(
  naturalWidth: number,
  naturalHeight: number,
  crop?: { left?: number; top?: number; right?: number; bottom?: number }
) {
  const clamp = (value: number | undefined, max: number) =>
    Math.min(max, Math.max(0, value ?? 0));
  const left = clamp(crop?.left, 0.9);
  const top = clamp(crop?.top, 0.9);
  const right = clamp(crop?.right, 0.9 - left);
  const bottom = clamp(crop?.bottom, 0.9 - top);
  return {
    sx: naturalWidth * left,
    sy: naturalHeight * top,
    sw: Math.max(1, naturalWidth * (1 - left - right)),
    sh: Math.max(1, naturalHeight * (1 - top - bottom))
  };
}

export interface SceneRenderContext {
  slide: Slide | null;
  theme: Theme;
  /** Optional shared clock for deterministic animation tests. */
  timeMs?: number;
  videos?: Record<string, HTMLVideoElement | null>;
  /** Media and capture videos, keyed by element id. */
  media?: Record<string, HTMLVideoElement | null>;
  /** Browser frames, keyed by element id. */
  browsers?: Record<string, HTMLImageElement | ImageBitmap | null>;
  /** Scene documents available for nested scene sources. */
  scenes?: Record<string, SceneDocument>;
  /** Nested scene depth, to stop a scene referencing itself. */
  depth?: number;
  /** Media library asset id to object URL. */
  assets?: Record<string, string>;
  /** Service backgrounds independent of the theme/slide settings. */
  itemBackground?: BackgroundLayer | null;
  globalBackground?: BackgroundLayer | null;
}

export function resolveText(element: TextElement, context: SceneRenderContext): string {
  if (!element.binding) return element.content;
  const { slide, theme } = context;
  switch (element.binding) {
    case 'slide.title':
      return slide?.title || element.content;
    case 'slide.content':
      return slide?.content || element.content;
    case 'slide.subtitle':
      return slide?.subtitle || '';
    case 'slide.reference':
      return slide?.bibleMeta
        ? `${slide.bibleMeta.displayBook || slide.bibleMeta.book} ${slide.bibleMeta.chapter}:${slide.bibleMeta.verse}`
        : '';
    case 'theme.name':
      return theme.name;
    default:
      return element.content;
  }
}

function wrapLines(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  const paragraphs = text.split('\n');
  const lines: string[] = [];
  for (const paragraph of paragraphs) {
    const words = paragraph.split(/\s+/).filter(Boolean);
    let current = '';
    for (const word of words) {
      const candidate = current ? `${current} ${word}` : word;
      if (ctx.measureText(candidate).width > maxWidth && current) {
        lines.push(current);
        current = word;
      } else {
        current = candidate;
      }
    }
    if (current) lines.push(current);
  }
  return lines;
}

function roundedPath(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  width: number,
  height: number,
  radius: number
) {
  const r = Math.max(0, Math.min(radius, Math.min(width, height) / 2));
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + width, y, x + width, y + height, r);
  ctx.arcTo(x + width, y + height, x, y + height, r);
  ctx.arcTo(x, y + height, x, y, r);
  ctx.arcTo(x, y, x + width, y, r);
  ctx.closePath();
}

function drawTextElement(ctx: CanvasRenderingContext2D, element: TextElement, context: SceneRenderContext) {
  const frame = element.frame;
  const raw = resolveText(element, context);
  if (!raw) return;
  const content = element.uppercase ? raw.toUpperCase() : raw;

  const fontFor = (size: number) =>
    `${element.italic ? 'italic ' : ''}${element.fontWeight} ${size}px "${element.fontFamily}", system-ui, sans-serif`;
  const innerWidth = Math.max(32, frame.width - element.padding * 2);
  const innerHeight = Math.max(32, frame.height - element.padding * 2);

  let fontSize = element.fontSize;
  let lines: string[] = [];
  for (let attempt = 0; attempt < 24; attempt += 1) {
    ctx.font = fontFor(fontSize);
    lines = wrapLines(ctx, content, innerWidth);
    const total = lines.length * fontSize * element.lineHeight;
    if (total <= innerHeight || fontSize <= 18) break;
    fontSize -= Math.max(2, Math.round(fontSize * 0.06));
  }

  if (element.backgroundOpacity && element.backgroundOpacity > 0) {
    ctx.save();
    ctx.globalAlpha = element.backgroundOpacity;
    roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
    ctx.fillStyle = element.backgroundColor || '#000000';
    ctx.fill();
    ctx.restore();
  }

  ctx.font = fontFor(fontSize);
  ctx.textBaseline = 'middle';
  ctx.textAlign = element.align;
  if (element.shadow) {
    ctx.shadowColor = 'rgba(0,0,0,0.55)';
    ctx.shadowBlur = 12;
    ctx.shadowOffsetY = 4;
  }
  ctx.fillStyle = element.color;

  const lineHeight = fontSize * element.lineHeight;
  const blockHeight = lines.length * lineHeight;
  const startY =
    element.verticalAlign === 'top'
      ? frame.y + element.padding + lineHeight / 2
      : element.verticalAlign === 'bottom'
      ? frame.y + frame.height - element.padding - blockHeight + lineHeight / 2
      : frame.y + frame.height / 2 - blockHeight / 2 + lineHeight / 2;
  const x =
    element.align === 'left'
      ? frame.x + element.padding
      : element.align === 'right'
      ? frame.x + frame.width - element.padding
      : frame.x + frame.width / 2;

  lines.forEach((line, index) => {
    ctx.fillText(line, x, startY + index * lineHeight, innerWidth);
  });

  ctx.shadowColor = 'transparent';
  ctx.shadowBlur = 0;
  ctx.shadowOffsetY = 0;
}

function drawImageElement(ctx: CanvasRenderingContext2D, element: Extract<SceneElement, { type: 'image' }>, context: SceneRenderContext) {
  const frame = element.frame;
  const image = getImage(resolveSource(element.src, element.assetId, context.assets));
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.clip();
  if (!image) {
    ctx.fillStyle = 'rgba(255,255,255,0.05)';
    ctx.fillRect(frame.x, frame.y, frame.width, frame.height);
    ctx.restore();
    return;
  }
  const source = croppedSource(image.naturalWidth, image.naturalHeight, element.crop);
  const scale =
    element.fit === 'cover'
      ? Math.max(frame.width / source.sw, frame.height / source.sh)
      : Math.min(frame.width / source.sw, frame.height / source.sh);
  const width = source.sw * scale;
  const height = source.sh * scale;
  const blur = Math.min(40, Math.max(0, element.blur ?? 0));
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.clip();
  if (blur > 0) ctx.filter = `blur(${blur}px)`;
  ctx.drawImage(
    image,
    source.sx,
    source.sy,
    source.sw,
    source.sh,
    frame.x + (frame.width - width) / 2,
    frame.y + (frame.height - height) / 2,
    width,
    height
  );
  ctx.restore();
  ctx.restore();
}

function drawShapeElement(ctx: CanvasRenderingContext2D, element: Extract<SceneElement, { type: 'shape' }>) {
  const frame = element.frame;
  const fillType = element.fillType || 'solid';
  let fill: string | CanvasGradient = element.fill;
  if (fillType === 'linear') {
    const angle = ((element.gradientAngle ?? 90) * Math.PI) / 180;
    const cx = frame.x + frame.width / 2;
    const cy = frame.y + frame.height / 2;
    const half = Math.max(frame.width, frame.height) / 2;
    const dx = Math.cos(angle) * half;
    const dy = Math.sin(angle) * half;
    const gradient = ctx.createLinearGradient(cx - dx, cy - dy, cx + dx, cy + dy);
    gradient.addColorStop(0, element.gradientFrom || element.fill);
    gradient.addColorStop(1, element.gradientTo || element.fill);
    fill = gradient;
  } else if (fillType === 'radial') {
    const cx = frame.x + frame.width / 2;
    const cy = frame.y + frame.height / 2;
    const gradient = ctx.createRadialGradient(cx, cy, 0, cx, cy, Math.max(frame.width, frame.height) / 2);
    gradient.addColorStop(0, element.gradientFrom || element.fill);
    gradient.addColorStop(1, element.gradientTo || element.fill);
    fill = gradient;
  }
  ctx.save();
  ctx.globalAlpha *= Math.min(1, Math.max(0, element.fillOpacity ?? 1));
  const blur = Math.min(80, Math.max(0, element.blur ?? 0));
  if (blur > 0) ctx.filter = `blur(${blur}px)`;
  ctx.fillStyle = fill;
  if (element.kind === 'circle') {
    ctx.beginPath();
    ctx.ellipse(
      frame.x + frame.width / 2,
      frame.y + frame.height / 2,
      frame.width / 2,
      frame.height / 2,
      0,
      0,
      Math.PI * 2
    );
    ctx.fill();
    ctx.restore();
    return;
  }
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.fill();
  ctx.restore();
}

function placeholder(
  ctx: CanvasRenderingContext2D,
  frame: { x: number; y: number; width: number; height: number },
  label: string
) {
  ctx.fillStyle = '#16161a';
  ctx.fillRect(frame.x, frame.y, frame.width, frame.height);
  ctx.fillStyle = 'rgba(255,255,255,0.35)';
  ctx.font = `500 ${Math.max(20, Math.round(frame.height * 0.07))}px system-ui, sans-serif`;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(label, frame.x + frame.width / 2, frame.y + frame.height / 2);
}

function drawVideoSource(
  ctx: CanvasRenderingContext2D,
  element: {
    frame: { x: number; y: number; width: number; height: number };
    fit?: 'cover' | 'contain';
    radius?: number;
    mirror?: boolean;
    crop?: { left?: number; top?: number; right?: number; bottom?: number };
    blur?: number;
  },
  video: HTMLVideoElement | null | undefined,
  label: string
) {
  const frame = element.frame;
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius ?? 0);
  ctx.clip();
  if (!video || video.readyState < 2 || video.videoWidth === 0) {
    placeholder(ctx, frame, label);
    ctx.restore();
    return;
  }
  const source = croppedSource(video.videoWidth, video.videoHeight, element.crop);
  const scale =
    (element.fit ?? 'cover') === 'cover'
      ? Math.max(frame.width / source.sw, frame.height / source.sh)
      : Math.min(frame.width / source.sw, frame.height / source.sh);
  const width = source.sw * scale;
  const height = source.sh * scale;
  const blur = Math.min(30, Math.max(0, element.blur ?? 0));
  if (blur > 0) ctx.filter = `blur(${blur}px)`;
  if (element.mirror) {
    ctx.translate(frame.x + frame.width, frame.y);
    ctx.scale(-1, 1);
    ctx.drawImage(video, source.sx, source.sy, source.sw, source.sh, (frame.width - width) / 2, (frame.height - height) / 2, width, height);
  } else {
    ctx.drawImage(
      video,
      source.sx,
      source.sy,
      source.sw,
      source.sh,
      frame.x + (frame.width - width) / 2,
      frame.y + (frame.height - height) / 2,
      width,
      height
    );
  }
  ctx.restore();
}

function drawCameraElement(
  ctx: CanvasRenderingContext2D,
  element: Extract<SceneElement, { type: 'camera' }>,
  context: SceneRenderContext
) {
  drawVideoSource(ctx, element, context.videos?.[element.deviceId || 'default'], 'Camera');
}

function drawCaptureElement(ctx: CanvasRenderingContext2D, element: CaptureElement, context: SceneRenderContext) {
  const label = element.type === 'display' ? 'Display capture' : 'Window capture';
  drawVideoSource(ctx, element, context.media?.[element.id], label);
}

function drawVideoDeviceElement(ctx: CanvasRenderingContext2D, element: VideoDeviceElement, context: SceneRenderContext) {
  drawVideoSource(ctx, element, context.media?.[element.id], 'Video capture device');
}

function drawMediaElement(ctx: CanvasRenderingContext2D, element: MediaElement, context: SceneRenderContext) {
  const hasSource = Boolean(element.src || element.assetId);
  drawVideoSource(ctx, element, context.media?.[element.id], hasSource ? 'Media loading…' : 'Media — choose a file');
}

function drawBrowserElement(ctx: CanvasRenderingContext2D, element: BrowserElement, context: SceneRenderContext) {
  const frame = element.frame;
  const image = context.browsers?.[element.id] || null;
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.clip();
  const naturalW = image ? ('naturalWidth' in image ? image.naturalWidth : image.width) : 0;
  const naturalH = image ? ('naturalHeight' in image ? image.naturalHeight : image.height) : 0;
  if (!image || !naturalW || !naturalH) {
    placeholder(ctx, frame, element.url && element.url !== 'https://' ? 'Browser loading…' : 'Browser — enter a URL');
    ctx.restore();
    return;
  }
  const source = croppedSource(naturalW, naturalH, element.crop);
  const scale = Math.min(frame.width / source.sw, frame.height / source.sh);
  const width = source.sw * scale;
  const height = source.sh * scale;
  ctx.fillStyle = '#000000';
  ctx.fillRect(frame.x, frame.y, frame.width, frame.height);
  const blur = Math.min(40, Math.max(0, element.blur ?? 0));
  if (blur > 0) ctx.filter = `blur(${blur}px)`;
  ctx.drawImage(
    image,
    source.sx,
    source.sy,
    source.sw,
    source.sh,
    frame.x + (frame.width - width) / 2,
    frame.y + (frame.height - height) / 2,
    width,
    height
  );
  ctx.restore();
}

function drawPresentationElement(
  ctx: CanvasRenderingContext2D,
  element: PresentationElement,
  context: SceneRenderContext
) {
  const frame = element.frame;
  const slide = context.slide;
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.clip();

  // A presentation slide carries a self-contained design snapshot. Draw the
  // whole composition (background, text, images, shapes) so the broadcast feed
  // matches the editor instead of falling back to text-only lyrics.
  if (slide?.presentation) {
    drawPresentationSlideIntoFrame(ctx, slide.presentation, frame, element.fit, context.assets);
    ctx.restore();
    return;
  }

  if (element.showBackground) {
    const background = resolveEffectiveBackground({
      slide,
      theme: context.theme,
      item: context.itemBackground,
      global: context.globalBackground
    });
    const image = background && !background.isVideo ? getImage(background.url) : null;
    if (image) {
      const scale = Math.max(frame.width / image.naturalWidth, frame.height / image.naturalHeight);
      const width = image.naturalWidth * scale;
      const height = image.naturalHeight * scale;
      const blur = Math.min(40, Math.max(0, context.theme.blurAmount ?? 0));
      ctx.save();
      if (blur > 0) ctx.filter = `blur(${blur}px)`;
      ctx.drawImage(image, frame.x + (frame.width - width) / 2, frame.y + (frame.height - height) / 2, width, height);
      ctx.restore();
    } else {
      ctx.fillStyle = '#0e0e10';
      ctx.fillRect(frame.x, frame.y, frame.width, frame.height);
    }
    if (background && !background.isPureMedia && slide?.content?.trim()) {
      ctx.fillStyle = `rgba(0,0,0,${context.theme.scrimOpacity ?? 0.45})`;
      ctx.fillRect(frame.x, frame.y, frame.width, frame.height);
    }
  }

  if (!slide) {
    placeholder(ctx, frame, 'Live presentation');
    ctx.restore();
    return;
  }

  // Reuse the text painter with bindings, so the scene shows the live slide.
  const padding = Math.round(frame.height * 0.06);
  const referenceHeight = slide.bibleMeta ? Math.round(frame.height * 0.12) : 0;
  const content: TextElement = {
    type: 'text',
    id: `${element.id}-content`,
    name: 'Live content',
    visible: true,
    locked: true,
    zIndex: 0,
    frame: {
      x: frame.x,
      y: frame.y,
      width: frame.width,
      height: frame.height - referenceHeight
    },
    content: slide.content || '',
    binding: 'slide.content',
    fontFamily: context.theme.fontFamily || 'Inter',
    fontSize: Math.max(24, Math.round(frame.height * 0.11)),
    fontWeight: context.theme.fontWeight || '600',
    italic: context.theme.italic === true,
    color: context.theme.textColor || '#ffffff',
    align: context.theme.align || 'center',
    verticalAlign: context.theme.mainVerticalAlign || 'middle',
    lineHeight: 1.25,
    letterSpacing: 0,
    shadow: true,
    backgroundOpacity: 0,
    padding,
    radius: 0
  };
  drawTextElement(ctx, content, context);

  if (slide.bibleMeta) {
    const reference: TextElement = {
      ...content,
      id: `${element.id}-reference`,
      name: 'Reference',
      zIndex: 0,
      frame: {
        x: frame.x,
        y: frame.y + frame.height - referenceHeight,
        width: frame.width,
        height: referenceHeight
      },
      content: '',
      binding: 'slide.reference',
      fontSize: Math.max(16, Math.round(frame.height * 0.055)),
      color: 'rgba(255,255,255,0.75)',
      shadow: true,
      verticalAlign: 'middle',
      lineHeight: 1.2
    };
    drawTextElement(ctx, reference, context);
  }

  ctx.restore();
}

function drawSceneSourceElement(
  ctx: CanvasRenderingContext2D,
  element: SceneSourceElement,
  context: SceneRenderContext
) {
  const frame = element.frame;
  const nested = element.sceneId ? context.scenes?.[element.sceneId] : undefined;
  const depth = context.depth ?? 0;
  ctx.save();
  roundedPath(ctx, frame.x, frame.y, frame.width, frame.height, element.radius);
  ctx.clip();
  if (!nested || depth > 2) {
    placeholder(ctx, frame, nested ? 'Scene nesting too deep' : 'Scene — choose a scene');
    ctx.restore();
    return;
  }
  const nestedWidth = nested.canvas.width;
  const nestedHeight = nested.canvas.height;
  const scale =
    element.fit === 'contain'
      ? Math.min(frame.width / nestedWidth, frame.height / nestedHeight)
      : Math.max(frame.width / nestedWidth, frame.height / nestedHeight);
  ctx.translate(frame.x + (frame.width - nestedWidth * scale) / 2, frame.y + (frame.height - nestedHeight * scale) / 2);
  ctx.scale(scale, scale);
  drawScene(ctx, nested, { ...context, depth: depth + 1 }, nestedWidth, nestedHeight, false);
  ctx.restore();
}

function drawBackground(
  ctx: CanvasRenderingContext2D,
  scene: SceneDocument,
  width: number,
  height: number
) {
  const background = scene.canvas.background;
  if (background.type === 'gradient') {
    const angle = ((background.angle ?? 135) * Math.PI) / 180;
    const x = Math.cos(angle) * width;
    const y = Math.sin(angle) * height;
    const gradient = ctx.createLinearGradient(0, 0, x, y);
    gradient.addColorStop(0, background.from || '#111827');
    gradient.addColorStop(1, background.to || '#020617');
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, width, height);
    return;
  }
  if (background.type === 'image' && background.src) {
    const image = getImage(background.src);
    if (image) {
      const scale = Math.max(width / image.naturalWidth, height / image.naturalHeight);
      const drawWidth = image.naturalWidth * scale;
      const drawHeight = image.naturalHeight * scale;
      ctx.drawImage(image, (width - drawWidth) / 2, (height - drawHeight) / 2, drawWidth, drawHeight);
      return;
    }
  }
  ctx.fillStyle = background.color || '#0e0e10';
  ctx.fillRect(0, 0, width, height);
}

/** Paints only the scene background. Used by the GPU compositor's cached base layer. */
export function drawSceneBackground(
  ctx: CanvasRenderingContext2D,
  scene: SceneDocument,
  width: number,
  height: number
): void {
  drawBackground(ctx, scene, width, height);
}

/** Paints the presentation fallback layer without any scene elements. */
export function drawScenePresentationFallback(
  ctx: CanvasRenderingContext2D,
  scene: SceneDocument,
  context: SceneRenderContext,
  width: number,
  height: number
): void {
  const presentation = context.slide?.presentation;
  if (!presentation) return;
  const hasPresentationElement = scene.elements.some(element => element.type === 'presentation');
  if (hasPresentationElement) return;
  ctx.save();
  ctx.scale(width / scene.canvas.width, height / scene.canvas.height);
  drawPresentationSlideIntoFrame(
    ctx,
    presentation,
    { x: 0, y: 0, width: scene.canvas.width, height: scene.canvas.height },
    'contain',
    context.assets
  );
  ctx.restore();
}

/**
 * Paints one element (with its animation, transform, opacity and type-specific
 * drawing) into a full-canvas transparent layer. The Canvas2D scene renderer and
 * the WebGL2 compositor share this exact drawing code for non-video layers.
 */
export function drawSceneElement(
  ctx: CanvasRenderingContext2D,
  scene: SceneDocument,
  element: SceneElement,
  context: SceneRenderContext,
  width: number,
  height: number
): void {
  ctx.save();
  ctx.scale(width / scene.canvas.width, height / scene.canvas.height);
  const now = context.timeMs ?? (typeof performance !== 'undefined' ? performance.now() : Date.now());
  const motion = evaluateElementAnimation(resolveElementAnimation(element, scene.groups), now);
  const opacity = (element.frame.opacity ?? 1) * motion.opacity;
  ctx.save();
  ctx.globalAlpha = opacity;
  const centerX = element.frame.x + element.frame.width / 2 + motion.translateX;
  const centerY = element.frame.y + element.frame.height / 2 + motion.translateY;
  ctx.translate(centerX, centerY);
  ctx.rotate(((element.frame.rotation ?? 0) + motion.rotate) * (Math.PI / 180));
  ctx.scale(motion.scale, motion.scale);
  ctx.translate(
    -(element.frame.x + element.frame.width / 2),
    -(element.frame.y + element.frame.height / 2)
  );
  if (element.type === 'text') drawTextElement(ctx, element, context);
  else if (element.type === 'image') drawImageElement(ctx, element, context);
  else if (element.type === 'shape') drawShapeElement(ctx, element);
  else if (element.type === 'camera') drawCameraElement(ctx, element, context);
  else if (element.type === 'display' || element.type === 'window') drawCaptureElement(ctx, element, context);
  else if (element.type === 'videoDevice') drawVideoDeviceElement(ctx, element, context);
  else if (element.type === 'media') drawMediaElement(ctx, element, context);
  else if (element.type === 'scene') drawSceneSourceElement(ctx, element, context);
  else if (element.type === 'presentation') drawPresentationElement(ctx, element, context);
  else if (element.type === 'browser') drawBrowserElement(ctx, element, context);
  ctx.restore();
  ctx.restore();
}

/** Paints a scene into a 2D context at the requested output size. */
export function drawScene(
  ctx: CanvasRenderingContext2D,
  scene: SceneDocument,
  context: SceneRenderContext,
  width: number,
  height: number,
  clear = true
) {
  if (clear) ctx.clearRect(0, 0, width, height);
  ctx.save();
  ctx.scale(width / scene.canvas.width, height / scene.canvas.height);

  drawBackground(ctx, scene, scene.canvas.width, scene.canvas.height);

  // Saved broadcast scenes commonly express the live slide as two bound text
  // elements. A presentation slide, however, is a complete design. When such a
  // slide is live and the scene has no explicit presentation element, paint the
  // design full-frame and suppress the duplicate bound text, so the stream
  // exactly matches the editor (and the Audience output).
  const presentation = context.slide?.presentation;
  const hasPresentationElement = scene.elements.some(element => element.type === 'presentation');
  const paintPresentationFallback = Boolean(presentation && !hasPresentationElement);
  if (paintPresentationFallback && presentation) {
    drawPresentationSlideIntoFrame(
      ctx,
      presentation,
      { x: 0, y: 0, width: scene.canvas.width, height: scene.canvas.height },
      'contain',
      context.assets
    );
  }

  const ordered = [...scene.elements].filter(element => element.visible).sort((a, b) => a.zIndex - b.zIndex);
  const now = context.timeMs ?? (typeof performance !== 'undefined' ? performance.now() : Date.now());
  for (const element of ordered) {
    if (
      paintPresentationFallback &&
      element.type === 'text' &&
      element.binding &&
      element.binding.startsWith('slide.')
    ) {
      continue;
    }
    ctx.save();
    const motion = evaluateElementAnimation(resolveElementAnimation(element, scene.groups), now);
    const opacity = (element.frame.opacity ?? 1) * motion.opacity;
    ctx.globalAlpha = opacity;
    const centerX = element.frame.x + element.frame.width / 2 + motion.translateX;
    const centerY = element.frame.y + element.frame.height / 2 + motion.translateY;
    ctx.translate(centerX, centerY);
    ctx.rotate(((element.frame.rotation ?? 0) + motion.rotate) * (Math.PI / 180));
    ctx.scale(motion.scale, motion.scale);
    ctx.translate(
      -(element.frame.x + element.frame.width / 2),
      -(element.frame.y + element.frame.height / 2)
    );
    if (element.type === 'text') drawTextElement(ctx, element, context);
    else if (element.type === 'image') drawImageElement(ctx, element, context);
    else if (element.type === 'shape') drawShapeElement(ctx, element);
    else if (element.type === 'camera') drawCameraElement(ctx, element, context);
    else if (element.type === 'display' || element.type === 'window') drawCaptureElement(ctx, element, context);
    else if (element.type === 'videoDevice') drawVideoDeviceElement(ctx, element, context);
    else if (element.type === 'media') drawMediaElement(ctx, element, context);
    else if (element.type === 'scene') drawSceneSourceElement(ctx, element, context);
    else if (element.type === 'presentation') drawPresentationElement(ctx, element, context);
    else if (element.type === 'browser') drawBrowserElement(ctx, element, context);
    ctx.restore();
  }

  ctx.restore();
}

const thumbnailCache = new Map<string, string>();

export function sceneThumbnail(scene: SceneDocument, width = 320, height = 180): string {
  const key = `${scene.id}:${scene.updatedAt}:${width}x${height}`;
  const cached = thumbnailCache.get(key);
  if (cached) return cached;
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  if (!ctx) return '';
  drawScene(
    ctx,
    scene,
    {
      slide: null,
      theme: {
        id: 'thumb',
        name: 'Thumbnail',
        fontFamily: 'Inter',
        fontSize: 48,
        fontWeight: '600',
        textColor: '#ffffff',
        align: 'center',
        scrimOpacity: 0,
        blurAmount: 0,
        shadowColor: 'rgba(0,0,0,0.5)',
        lowerThirdStyle: false,
        accentColor: '#e11d48'
      }
    },
    width,
    height
  );
  const url = canvas.toDataURL('image/png');
  thumbnailCache.set(key, url);
  return url;
}
