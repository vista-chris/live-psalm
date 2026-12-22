import type { Slide, Theme } from '../types/presentation';
import { getElectronIpc } from './electronBridge';
import { loadAssetUrls } from '../scene/assetUrls';
import { drawPresentationSlideIntoFrame } from '../presentation/raster';

export const NATIVE_PRESENTATION_SOURCE_URL = 'https://live-psalms.local/native-presentation';

let currentSlide: Slide | null = null;
let currentTheme: Theme | null = null;
let publishStarted = false;
let publishToken = 0;
let canvas: HTMLCanvasElement | null = null;
const listeners = new Set<() => void>();

export function getNativePresentationSlide(): Slide | null {
  return currentSlide;
}

export function getNativePresentationTheme(): Theme | null {
  return currentTheme;
}

export function subscribeNativePresentationChanges(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Publishes a design-snapshot slide as an RGBA raw texture for the native
 * renderer. Lyric slides without a snapshot remain on the Chromium fallback.
 */
async function publishPresentationSlide(slide: Slide | null) {
  if (!slide?.presentation) return;
  const ipc = getElectronIpc();
  if (!ipc) return;
  const token = ++publishToken;
  const payload = slide.presentation;
  if (payload.width <= 0 || payload.height <= 0) return;
  const scale = Math.min(1, 1280 / payload.width, 720 / payload.height);
  const target = canvas || (canvas = document.createElement('canvas'));
  target.width = Math.max(1, Math.round(payload.width * scale));
  target.height = Math.max(1, Math.round(payload.height * scale));
  const context = target.getContext('2d', { willReadFrequently: true });
  if (!context) return;
  try {
    const assets = await loadAssetUrls();
    if (token !== publishToken) return;
    context.clearRect(0, 0, target.width, target.height);
    drawPresentationSlideIntoFrame(
      context,
      payload,
      { x: 0, y: 0, width: target.width, height: target.height },
      'contain',
      assets
    );
    const pixels = context.getImageData(0, 0, target.width, target.height).data;
    ipc.send('native-browser-source-frame', {
      url: NATIVE_PRESENTATION_SOURCE_URL,
      width: target.width,
      height: target.height,
      data: pixels
    });
  } catch {
    /* presentation raw texture is best-effort; Chromium remains the fallback */
  }
}

export function setNativePresentationSlide(slide: Slide | null) {
  if (currentSlide === slide) return;
  currentSlide = slide;
  listeners.forEach(listener => listener());
}

export function setNativePresentationTheme(theme: Theme | null) {
  if (currentTheme === theme) return;
  currentTheme = theme;
  listeners.forEach(listener => listener());
}

export function refreshNativePresentationTexture(): Promise<void> {
  return publishPresentationSlide(currentSlide);
}

export function startNativePresentationPublisher(): () => void {
  publishStarted = true;
  const listener = () => {
    void publishPresentationSlide(currentSlide);
  };
  listeners.add(listener);
  if (currentSlide) void publishPresentationSlide(currentSlide);
  return () => {
    listeners.delete(listener);
    publishStarted = false;
  };
}
