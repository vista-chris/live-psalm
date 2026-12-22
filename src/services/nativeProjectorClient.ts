import { getElectronIpc } from './electronBridge';
import { getActiveScene, sceneLibrary } from '../scene/store';
import { loadAssetUrls, resolveSource } from '../scene/assetUrls';
import { resolveDirectMjpegUrls } from '../scene/mjpegStreams';
import {
  getNativePresentationSlide,
  getNativePresentationTheme,
  NATIVE_PRESENTATION_SOURCE_URL,
  refreshNativePresentationTexture,
  subscribeNativePresentationChanges
} from './nativePresentationSource';
import {
  buildNativeSceneProtocol,
  nativeBase64,
  nativeBase64Bytes,
  type NativeSceneProtocol
} from './nativeRendererProtocol';
import { FontVaultService } from './fontVault';

let nativeProjectorOpen = false;
const nativeProjectorOutputs = new Map<string, number>();
const stateListeners = new Set<() => void>();
const cachedNativeFontPaths = new Map<string, string>();

async function resolveNativeFontLines(): Promise<string[]> {
  const ipc = getElectronIpc();
  if (!ipc) return [];
  let fonts: Awaited<ReturnType<typeof FontVaultService.loadAll>> = [];
  try {
    fonts = await FontVaultService.loadAll();
  } catch {
    return [];
  }
  const lines: string[] = [];
  for (const font of fonts) {
    const extension = (font.fileName.split('.').pop() || '').toLowerCase();
    if (!['ttf', 'otf', 'woff', 'woff2'].includes(extension)) continue;
    const match = font.dataUrl.match(/^data:[^;,]*;base64,(.+)$/);
    if (!match) continue;
    try {
      let cachedPath = cachedNativeFontPaths.get(font.dataUrl);
      if (!cachedPath) {
        const cached = await ipc.invoke('native-renderer-cache-image', {
          base64: match[1],
          extension
        });
        if (!cached?.success || !cached.path) continue;
        cachedPath = cached.path;
        cachedNativeFontPaths.set(font.dataUrl, cachedPath!);
      }
      lines.push(`register-font ${nativeBase64(font.family)} ${nativeBase64(cachedPath!)}`);
    } catch {
      /* a malformed font falls back to the system family */
    }
  }
  return lines;
}

function setNativeProjectorOpen(open: boolean) {
  if (nativeProjectorOpen === open) return;
  nativeProjectorOpen = open;
  stateListeners.forEach(listener => listener());
}

export function isNativeProjectorOpen(): boolean {
  return nativeProjectorOpen;
}

export function isNativeProjectorOpenFor(outputType: string): boolean {
  return nativeProjectorOutputs.has(outputType);
}

export function subscribeNativeProjectorState(listener: () => void): () => void {
  stateListeners.add(listener);
  return () => {
    stateListeners.delete(listener);
  };
}

function extensionForMime(mime: string): string | null {
  const normalized = mime.toLowerCase();
  if (normalized.includes('png')) return 'png';
  if (normalized.includes('jpeg') || normalized.includes('jpg')) return 'jpg';
  if (normalized.includes('bmp')) return 'bmp';
  if (normalized.includes('gif')) return 'gif';
  if (normalized.includes('tiff') || normalized.includes('tif')) return 'tiff';
  return null;
}

function extensionForVideoMime(mime: string, source: string): string | null {
  const normalized = mime.toLowerCase();
  if (normalized.includes('mp4') || normalized.includes('m4v')) return 'mp4';
  if (normalized.includes('webm')) return 'webm';
  if (normalized.includes('quicktime') || normalized.includes('mov')) return 'mov';
  if (normalized.includes('avi') || normalized.includes('msvideo')) return 'avi';
  if (normalized.includes('wmv') || normalized.includes('ms-wmv')) return 'wmv';
  const fromUrl = source.match(/\.([a-z0-9]{2,5})(?:[?#]|$)/i)?.[1]?.toLowerCase();
  if (fromUrl && ['mp4', 'm4v', 'mov', 'avi', 'wmv', 'webm'].includes(fromUrl)) {
    return fromUrl === 'm4v' ? 'mp4' : fromUrl;
  }
  return null;
}

/**
 * Media-vault images are blob URLs in the renderer. Materialize those (and
 * data/http images) as content-addressed files the native WIC decoder can
 * open, without changing the persisted SceneDocument.
 */
async function resolveNativeImagePaths(): Promise<Record<string, string> | null> {
  const ipc = getElectronIpc();
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene || !ipc) return null;
  const images = scene.elements.filter(
    element => element.type === 'image' && element.visible
  );
  const background = scene.canvas.background;
  if (images.length === 0 && !(background.type === 'image' && background.src)) return {};
  let assets: Record<string, string> = {};
  try {
    assets = await loadAssetUrls();
  } catch {
    assets = {};
  }
  const resolved: Record<string, string> = {};
  for (const image of images) {
    if (image.type !== 'image') continue;
    const source = resolveSource(image.src, image.assetId, assets);
    if (!source) continue;
    if (/^[A-Za-z]:[\\/]/.test(source) || source.startsWith('\\\\') || source.startsWith('file://')) {
      continue;
    }
    const dataMimeMatch = source.match(/^data:([^;,]+)/);
    let mime = dataMimeMatch ? dataMimeMatch[1] : '';
    try {
      const response = await fetch(source);
      if (!response.ok) continue;
      if (!mime) mime = response.headers.get('content-type') || '';
      const extension = extensionForMime(mime) || extensionForMime((await response.clone().blob()).type);
      if (!extension) continue;
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (bytes.length === 0 || bytes.length > 40 * 1024 * 1024) continue;
      const cached = await ipc.invoke('native-renderer-cache-image', {
        base64: nativeBase64Bytes(bytes),
        extension
      });
      if (cached?.success && cached.path) resolved[image.id] = cached.path;
    } catch {
      /* leave unresolved so the scene can stay on Chromium fallback */
    }
  }
  if (background.type === 'image' && background.src &&
      !/^[A-Za-z]:[\\/]/.test(background.src) && !background.src.startsWith('\\\\') &&
      !background.src.startsWith('file://')) {
    try {
      const response = await fetch(background.src);
      if (response.ok) {
        let mime = response.headers.get('content-type') || '';
        if (!mime) mime = (await response.clone().blob()).type;
        const extension = extensionForMime(mime);
        const bytes = new Uint8Array(await response.arrayBuffer());
        if (extension && bytes.length > 0 && bytes.length <= 40 * 1024 * 1024) {
          const cached = await ipc.invoke('native-renderer-cache-image', {
            base64: nativeBase64Bytes(bytes),
            extension
          });
          if (cached?.success && cached.path) resolved['__scene-background__'] = cached.path;
        }
      }
    } catch {
      /* background stays on Chromium fallback if it cannot be cached */
    }
  }
  return resolved;
}

async function resolveNativeMediaPaths(): Promise<Record<string, string> | null> {
  const ipc = getElectronIpc();
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene || !ipc) return null;
  const mediaElements = scene.elements.filter(element => element.type === 'media' && element.visible);
  if (mediaElements.length === 0) return {};
  let assets: Record<string, string> = {};
  try {
    assets = await loadAssetUrls();
  } catch {
    assets = {};
  }
  const resolved: Record<string, string> = {};
  for (const media of mediaElements) {
    if (media.type !== 'media') continue;
    const source = resolveSource(media.src, media.assetId, assets);
    if (!source) continue;
    if (/^[A-Za-z]:[\\/]/.test(source) || source.startsWith('\\\\') || source.startsWith('file://')) {
      continue;
    }
    const dataMimeMatch = source.match(/^data:([^;,]+)/);
    let mime = dataMimeMatch ? dataMimeMatch[1] : '';
    try {
      const response = await fetch(source);
      if (!response.ok) continue;
      if (!mime) mime = response.headers.get('content-type') || '';
      const extension = extensionForVideoMime(mime, source);
      if (!extension) continue;
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (bytes.length === 0 || bytes.length > 250 * 1024 * 1024) continue;
      const cached = await ipc.invoke('native-renderer-cache-image', {
        base64: nativeBase64Bytes(bytes),
        extension
      });
      if (cached?.success && cached.path) resolved[media.id] = cached.path;
    } catch {
      /* leave unresolved so the scene can stay on Chromium fallback */
    }
  }
  return resolved;
}

async function resolveNativeNdiPaths(): Promise<Record<string, string> | null> {
  const ipc = getElectronIpc();
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene || !ipc) return null;
  const ndiElements = scene.elements.filter(
    element => element.type === 'browser' && element.visible && /^ndi:\/\//i.test(element.url)
  );
  if (ndiElements.length === 0) return {};
  const resolved: Record<string, string> = {};
  for (const element of ndiElements) {
    if (element.type !== 'browser') continue;
    try {
      const started = await ipc.invoke('mjpeg-start', {
        key: `native-renderer-ndi:${element.id}:${element.url}`,
        urls: [element.url]
      });
      if (started?.native && typeof started.streamUrl === 'string') {
        resolved[element.id] = started.streamUrl.replace(/\/videofeed(?:\?.*)?$/, '/raw');
      }
    } catch {
      /* unresolved NDI keeps this scene on Chromium fallback */
    }
  }
  return resolved;
}

async function resolveNativeBrowserPaths(): Promise<Record<string, string> | null> {
  const ipc = getElectronIpc();
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene || !ipc) return null;
  const browsers = scene.elements.filter(
    element => element.type === 'browser' && element.visible &&
      /^https?:\/\//i.test(element.url) && !resolveDirectMjpegUrls(element.url).length
  );
  if (browsers.length === 0) return {};
  const resolved: Record<string, string> = {};
  for (const element of browsers) {
    if (element.type !== 'browser') continue;
    try {
      const result = await ipc.invoke('native-browser-source-resolve', element.url);
      if (result?.success && typeof result.url === 'string') resolved[element.id] = result.url;
    } catch {
      /* unresolved browser source keeps this scene on Chromium fallback */
    }
  }
  return resolved;
}

async function resolveNativePresentationPaths(): Promise<Record<string, string> | null> {
  const ipc = getElectronIpc();
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene || !ipc) return null;
  const presentations = scene.elements.filter(
    element => element.type === 'presentation' && element.visible
  );
  if (presentations.length === 0) return {};
  if (!getNativePresentationSlide()?.presentation) return {};
  try {
    const result = await ipc.invoke('native-browser-source-resolve', NATIVE_PRESENTATION_SOURCE_URL);
    if (!result?.success || typeof result.url !== 'string') return {};
    // The loopback server now exists; push the current slide snapshot before
    // the native renderer requests its raw stream.
    await refreshNativePresentationTexture();
    const resolved: Record<string, string> = {};
    for (const element of presentations) resolved[element.id] = result.url;
    return resolved;
  } catch {
    return {};
  }
}

function resolveNativeTextBindings(): Record<string, string> | null {
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene) return null;
  const slide = getNativePresentationSlide();
  const theme = getNativePresentationTheme();
  const resolved: Record<string, string> = {};
  for (const element of scene.elements) {
    if (element.type !== 'text' || !element.visible || !element.binding) continue;
    switch (element.binding) {
      case 'slide.title':
        resolved[element.id] = slide?.title || element.content;
        break;
      case 'slide.content':
        resolved[element.id] = slide?.content || element.content;
        break;
      case 'slide.subtitle':
        resolved[element.id] = slide?.subtitle || '';
        break;
      case 'slide.reference':
        resolved[element.id] = slide?.bibleMeta
          ? `${slide.bibleMeta.displayBook || slide.bibleMeta.book} ${slide.bibleMeta.chapter}:${slide.bibleMeta.verse}`
          : '';
        break;
      case 'theme.name':
        if (theme) resolved[element.id] = theme.name;
        break;
      default:
        // Countdown and unknown bindings keep the Chromium fallback.
        break;
    }
  }
  return resolved;
}

async function protocolForActiveScene(): Promise<NativeSceneProtocol> {
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene) return { supported: false, lines: [], reason: 'No live scene is selected.' };
  const resolvedImageById = (await resolveNativeImagePaths()) || undefined;
  const resolvedMediaById = (await resolveNativeMediaPaths()) || undefined;
  const resolvedNdiById = (await resolveNativeNdiPaths()) || undefined;
  const resolvedBrowserById = (await resolveNativeBrowserPaths()) || undefined;
  const resolvedPresentationById = (await resolveNativePresentationPaths()) || undefined;
  const resolvedTextById = resolveNativeTextBindings() || undefined;
  const protocol = buildNativeSceneProtocol(scene, {
    resolvedImageById,
    resolvedMediaById,
    resolvedNdiById,
    resolvedBrowserById,
    resolvedPresentationById,
    resolvedTextById,
    resolvedBackgroundImage: resolvedImageById?.['__scene-background__']
  });
  if (!protocol.supported) return protocol;
  const fontLines = await resolveNativeFontLines();
  if (fontLines.length === 0) return protocol;
  return {
    supported: true,
    lines: [protocol.lines[0], ...fontLines, ...protocol.lines.slice(1)]
  };
}

/**
 * Pushes the live scene into the native renderer. Native-supported scenes are
 * rendered once into the shared program texture; unsupported scenes close the
 * native projector rather than showing a stale or partial program.
 */
let sceneSyncQueue: Promise<{ success: boolean; reason?: string }> =
  Promise.resolve({ success: true });

async function syncNativeProjectorSceneNow(): Promise<{ success: boolean; reason?: string }> {
  const ipc = getElectronIpc();
  if (!ipc) return { success: false, reason: 'Native projector needs the desktop app.' };
  const protocol = await protocolForActiveScene();
  if (!protocol.supported) {
    if (nativeProjectorOpen) await closeNativeProgramProjectors();
    return { success: false, reason: protocol.reason || 'This scene is not supported by the native renderer yet.' };
  }
  const result = await ipc.invoke('native-renderer-scene', protocol.lines);
  if (!result?.success) return { success: false, reason: result?.error || 'Native scene update failed.' };
  return { success: true };
}

/**
 * Scene updates can come from both the scene library and the live slide/theme.
 * Serialize them so control-protocol scene events can never cross-resolve.
 */
export function syncNativeProjectorScene(): Promise<{ success: boolean; reason?: string }> {
  const run = sceneSyncQueue.catch(() => ({ success: false })).then(syncNativeProjectorSceneNow);
  sceneSyncQueue = run;
  return run;
}

/** Opens one native D3D11 projector for the live program on the chosen display. */
export async function openNativeProgramProjector(
  displayId?: string,
  outputType: 'manual' | 'audience' | 'led' = 'manual'
): Promise<{ projection: any }> {
  const ipc = getElectronIpc();
  if (!ipc) throw new Error('Native projector needs the desktop app.');
  const synced = await syncNativeProjectorScene();
  if (!synced.success) throw new Error(synced.reason || 'This scene is not supported by the native renderer yet.');
  const added = await ipc.invoke('native-renderer-projector-add', { displayId: displayId || 'auto' });
  if (!added?.success) throw new Error(added?.error || 'Could not create the native projector window.');
  await ipc.invoke('native-renderer-present');
  const projectorIndex = Number(added.projector?.index);
  nativeProjectorOutputs.set(
    outputType,
    Number.isInteger(projectorIndex) && projectorIndex >= 0
      ? projectorIndex
      : Math.max(0, Number(added.projector?.count) - 1)
  );
  setNativeProjectorOpen(true);
  return { projection: added.projector };
}

/** Closes one Audience/LED output while leaving other native projectors open. */
export async function closeNativeProgramProjector(outputType: 'manual' | 'audience' | 'led'): Promise<void> {
  const index = nativeProjectorOutputs.get(outputType);
  if (index === undefined) return;
  const ipc = getElectronIpc();
  if (ipc) {
    const result = await ipc.invoke('native-renderer-projector-remove', index).catch(() => null);
    if (result && result.success === false) return;
  }
  nativeProjectorOutputs.delete(outputType);
  for (const [type, outputIndex] of nativeProjectorOutputs) {
    if (outputIndex > index) nativeProjectorOutputs.set(type, outputIndex - 1);
  }
  // Keep the renderer host alive: it may still own other projectors or the
  // encoder's native frame stream. Idle static scenes do not repaint.
  if (nativeProjectorOutputs.size === 0) setNativeProjectorOpen(false);
}

export async function closeNativeProgramProjectors(): Promise<void> {
  const ipc = getElectronIpc();
  if (ipc) {
    await ipc.invoke('native-renderer-projector-clear').catch(() => {});
    await ipc.invoke('native-renderer-stop').catch(() => {});
  }
  nativeProjectorOutputs.clear();
  setNativeProjectorOpen(false);
}

/** Called once by App while native projection is open; tracks live scene changes. */
export function startNativeSceneSync(): () => void {
  const sync = () => {
    if (!nativeProjectorOpen) return;
    void syncNativeProjectorScene().catch(error => {
      console.warn('Native projector scene sync failed', error);
      void closeNativeProgramProjectors();
    });
  };
  const unsubscribeScene = sceneLibrary.subscribe(sync);
  const unsubscribePresentation = subscribeNativePresentationChanges(sync);
  return () => {
    unsubscribeScene();
    unsubscribePresentation();
  };
}
