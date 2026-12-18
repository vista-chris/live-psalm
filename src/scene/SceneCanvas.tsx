import React from 'react';
import { Slide, Theme } from '../types/presentation';
import { drawScene } from './render';
import { sceneAnimationSignature } from './animation';
import { MediaElement, SceneDocument } from './types';
import type { MediaAsset } from '../types/presentation';
import { captureDesktop } from './sources';
import { acquireStream, releaseStream } from './sourceStreams';
import { acquireMjpegStream, resolveDirectMjpegUrls } from './mjpegStreams';
import { createNdiAudioStream } from './ndiAudio';
import { sceneActivation } from './sceneActivation';
import { StorageService } from '../services/storage';
import { getElectronIpc } from '../services/electronBridge';
import { useSceneLibrary } from './store';
import { setSceneAudioTracks } from './sceneAudio';
import { SceneAudioMixer } from './sceneAudioMix';
import { rawAudioConstraints } from '../services/audioConstraints';
import { loadAssetUrls, resolveSource } from './assetUrls';
import { resolveEffectiveBackground } from '../services/slideBackground';

let nextSceneSurfaceId = 1;

interface SceneCanvasProps {
  scene: SceneDocument;
  slide: Slide | null;
  theme: Theme;
  className?: string;
  onCanvasReady?: (canvas: HTMLCanvasElement | null) => void;
  /** Preview surfaces can run without requesting capture access. */
  enableCamera?: boolean;
  /** Broadcast surfaces add scene audio inputs to the stream. */
  enableAudio?: boolean;
  /** Marks the canvas so the encoder can find it in the document. */
  sceneRole?: string;
  /** Library assets available to image and media elements. */
  mediaList?: MediaAsset[];
  /** Scoped service backgrounds, independent of the theme/slide settings. */
  itemVideoBgUrl?: string | null;
  itemVideoBgType?: 'image' | 'video' | null;
  globalVideoBgUrl?: string | null;
  globalVideoBgType?: 'image' | 'video' | null;
  /** Cap the canvas backing store to the broadcast output (e.g. 1280x720). */
  outputWidth?: number;
  outputHeight?: number;
}

interface WebviewImage {
  toDataURL: () => string;
  toJPEG?: (quality: number) => Uint8Array;
}

interface WebviewElement extends HTMLElement {
  src: string;
  getWebContentsId?: () => number;
  capturePage?: () => Promise<WebviewImage>;
}

function publishSceneAudio(mixer: SceneAudioMixer | null) {
  const track = mixer?.hasSources() ? mixer.track : null;
  setSceneAudioTracks(track ? [track] : []);
}

/** Renders a scene document to a canvas and exposes it for streaming. */
export const SceneCanvas: React.FC<SceneCanvasProps> = React.memo(({
  scene,
  slide,
  theme,
  className,
  onCanvasReady,
  enableCamera = true,
  enableAudio = false,
  sceneRole,
  mediaList = [],
  itemVideoBgUrl,
  itemVideoBgType,
  globalVideoBgUrl,
  globalVideoBgType,
  outputWidth,
  outputHeight
}) => {
  const canvasRef = React.useRef<HTMLCanvasElement>(null);
  const videosRef = React.useRef<Record<string, HTMLVideoElement>>({});
  const mediaRef = React.useRef<Record<string, HTMLVideoElement>>({});
  const browsersRef = React.useRef<Record<string, HTMLImageElement | ImageBitmap>>({});
  const streamsRef = React.useRef<Record<string, MediaStream>>({});
  const webviewsRef = React.useRef<Record<string, WebviewElement>>({});
  const backgroundVideoRef = React.useRef<HTMLVideoElement | null>(null);
  const hostRef = React.useRef<HTMLDivElement>(null);
  const [sourceError, setSourceError] = React.useState<string | null>(null);
  const [vaultAssets, setVaultAssets] = React.useState<Record<string, string>>({});
  const assets = React.useMemo(() => {
    const map: Record<string, string> = { ...vaultAssets };
    mediaList.forEach(asset => {
      if (asset.id && asset.url) map[asset.id] = asset.url;
    });
    return map;
  }, [vaultAssets, mediaList]);
  const audioStreamsRef = React.useRef<Record<string, MediaStream>>({});
  const ndiAudioHandlesRef = React.useRef<Record<string, { stream: MediaStream; dispose: () => void }>>({});
  const audioMixerRef = React.useRef<SceneAudioMixer | null>(null);
  const sceneSurfaceIdRef = React.useRef('');
  if (!sceneSurfaceIdRef.current) sceneSurfaceIdRef.current = `scene-surface-${nextSceneSurfaceId++}`;
  const syncMediaAudioRef = React.useRef<() => void>(() => {});
  const library = useSceneLibrary();
  const scenesById = React.useMemo(() => {
    const map: Record<string, SceneDocument> = {};
    library.scenes.forEach(item => {
      map[item.id] = item;
    });
    return map;
  }, [library]);

  const liveBackground = React.useMemo(
    () =>
      resolveEffectiveBackground({
        slide,
        theme,
        item: itemVideoBgUrl ? { url: itemVideoBgUrl, type: itemVideoBgType } : null,
        global: globalVideoBgUrl ? { url: globalVideoBgUrl, type: globalVideoBgType } : null
      }),
    [slide, theme, itemVideoBgUrl, itemVideoBgType, globalVideoBgUrl, globalVideoBgType]
  );
  const backgroundVideoUrl = liveBackground?.isVideo ? liveBackground.url : null;
  React.useEffect(() => {
    let video: HTMLVideoElement | null = null;
    if (backgroundVideoUrl) {
      video = document.createElement('video');
      video.muted = true;
      video.loop = !liveBackground?.isPureMedia;
      video.playsInline = true;
      video.autoplay = true;
      video.preload = 'auto';
      video.src = backgroundVideoUrl;
      backgroundVideoRef.current = video;
      video.addEventListener('loadeddata', () => {
        if (backgroundVideoRef.current === video) void video?.play().catch(() => {});
      });
      void video.play().catch(() => {});
    }
    return () => {
      if (backgroundVideoRef.current === video) backgroundVideoRef.current = null;
      if (video) {
        video.pause();
        video.removeAttribute('src');
        video.load();
      }
    };
  }, [backgroundVideoUrl, liveBackground?.isPureMedia]);

  const activationSnapshot = React.useSyncExternalStore(
    sceneActivation.subscribe,
    sceneActivation.getSnapshot,
    sceneActivation.getSnapshot
  );
  React.useEffect(() => {
    const surfaceId = sceneSurfaceIdRef.current;
    sceneActivation.updateSurface(surfaceId, scene, scenesById);
    return () => sceneActivation.removeSurface(surfaceId);
  }, [scene, scenesById]);
  const activeElementIds = React.useMemo(
    () => new Set(activationSnapshot.elementsBySurface[sceneSurfaceIdRef.current] || []),
    [activationSnapshot]
  );

  const audioElements = React.useMemo(
    () => scene.elements.filter(element => element.type === 'audioInput' && activeElementIds.has(element.id)),
    [scene, activeElementIds]
  );
  const audioKey = audioElements.map(element => (element.type === 'audioInput' ? element.id + ':' + element.deviceId : '')).join('|');
  const mediaAudioKey = scene.elements
    .filter((element): element is MediaElement => element.type === 'media' && activeElementIds.has(element.id))
    .map(element => `${element.id}:${element.audioEnabled ? 1 : 0}:${element.volume}`)
    .join('|');

  const canvasWidth = scene.canvas.width;
  const canvasHeight = scene.canvas.height;
  const outputScale =
    outputWidth && outputHeight
      ? Math.min(1, outputWidth / Math.max(1, canvasWidth), outputHeight / Math.max(1, canvasHeight))
      : 1;
  const renderWidth = Math.max(1, Math.round(canvasWidth * outputScale));
  const renderHeight = Math.max(1, Math.round(canvasHeight * outputScale));

  const sourceElements = React.useMemo(
    () =>
      scene.elements.filter(
        element =>
          activeElementIds.has(element.id) &&
          (element.type === 'camera' ||
            element.type === 'videoDevice' ||
            element.type === 'display' ||
            element.type === 'window' ||
            element.type === 'media')
      ),
    [scene, activeElementIds]
  );

  const sourceKey = sourceElements
    .map(element => {
      if (element.type === 'camera' || element.type === 'videoDevice') {
        return `${element.type}:${element.id}:${element.deviceId}`;
      }
      if (element.type === 'display' || element.type === 'window') {
        return `${element.type}:${element.id}:${element.sourceId}`;
      }
      if (element.type === 'media') {
        return `media:${element.id}:${element.src}`;
      }
      return `${element.type}:${element.id}`;
    })
    .join('|');

  const browserElements = React.useMemo(
    () => scene.elements.filter(element => element.type === 'browser' && activeElementIds.has(element.id)),
    [scene, activeElementIds]
  );
  const browserKey = browserElements
    .map(element =>
      element.type === 'browser' ? `${element.id}:${element.url}:${element.frameRate || 30}` : ''
    )
    .join('|');
  const ndiAudioElements = React.useMemo(
    () =>
      browserElements.filter(
        element => element.type === 'browser' && /^ndi:\/\//i.test(element.url)
      ),
    [browserElements]
  );
  const ndiAudioKey = ndiAudioElements
    .map(element => (element.type === 'browser' ? `${element.id}:${element.url}` : ''))
    .join('|');

  syncMediaAudioRef.current = () => {
    const mixer = audioMixerRef.current;
    if (!mixer) return;
    const sources = scene.elements
      .filter(
        (element): element is MediaElement =>
          element.type === 'media' && activeElementIds.has(element.id)
      )
      .map(element => ({
        id: element.id,
        video: mediaRef.current[element.id] || null,
        audioEnabled: element.audioEnabled === true,
        volume: element.volume
      }));
    mixer.syncMedia(sources);
    publishSceneAudio(mixer);
  };

  React.useEffect(() => {
    let active = true;
    void loadAssetUrls().then(map => {
      if (active) setVaultAssets(map);
    });
    return () => {
      active = false;
    };
  }, []);

  React.useEffect(() => {
    onCanvasReady?.(canvasRef.current);
    return () => onCanvasReady?.(null);
  }, [onCanvasReady]);

  // The broadcast surface owns one audio context. Input devices and enabled
  // media elements are mixed into this single destination track.
  React.useEffect(() => {
    if (!enableAudio) return;
    let context: AudioContext;
    try {
      context = new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
    } catch {
      try {
        context = new AudioContext();
      } catch {
        return;
      }
    }
    const mixer = new SceneAudioMixer(context);
    audioMixerRef.current = mixer;
    const resume = () => {
      if (context.state === 'suspended') void context.resume().catch(() => {});
      syncMediaAudioRef.current();
    };
    document.addEventListener('pointerdown', resume, { capture: true });
    document.addEventListener('keydown', resume, { capture: true });
    void context.resume().catch(() => {});
    syncMediaAudioRef.current();

    return () => {
      document.removeEventListener('pointerdown', resume, { capture: true });
      document.removeEventListener('keydown', resume, { capture: true });
      if (audioMixerRef.current === mixer) audioMixerRef.current = null;
      mixer.dispose();
      setSceneAudioTracks([]);
    };
  }, [enableAudio]);

  // Volume and enable changes update the existing gain nodes; they do not
  // recreate the videos or their MediaElementAudioSourceNodes.
  React.useEffect(() => {
    syncMediaAudioRef.current();
  }, [mediaAudioKey]);

  // Cameras, capture devices and media files.
  React.useEffect(() => {
    if (!enableCamera) return;
    let cancelled = false;

    const videoFor = (stream: MediaStream) => {
      const video = document.createElement('video');
      video.playsInline = true;
      video.muted = true;
      video.autoplay = true;
      video.srcObject = stream;
      void video.play().catch(() => {});
      return video;
    };

    const start = async () => {
      for (const element of sourceElements) {
        if (cancelled) return;
        try {
          if (element.type === 'camera') {
            const key = `camera:${element.deviceId || 'default'}`;
            if (streamsRef.current[key]) continue;
            const stream = await acquireStream(key, () =>
              navigator.mediaDevices.getUserMedia({
                video: element.deviceId ? { deviceId: { exact: element.deviceId } } : true,
                audio: false
              })
            );
            if (cancelled) {
              releaseStream(key);
              continue;
            }
            streamsRef.current[key] = stream;
            videosRef.current[key] = videoFor(stream);
          } else if (element.type === 'videoDevice') {
            const key = `video:${element.deviceId || 'default'}`;
            if (streamsRef.current[element.id]) continue;
            const stream = await acquireStream(key, () =>
              navigator.mediaDevices.getUserMedia({
                video: element.deviceId ? { deviceId: { exact: element.deviceId } } : true,
                audio: false
              })
            );
            if (cancelled) {
              releaseStream(key);
              continue;
            }
            streamsRef.current[element.id] = stream;
            mediaRef.current[element.id] = videoFor(stream);
          } else if (element.type === 'display' || element.type === 'window') {
            if (!element.sourceId || streamsRef.current[element.id]) continue;
            const key = `desktop:${element.sourceId}`;
            const stream = await acquireStream(key, () => captureDesktop(element.sourceId));
            if (cancelled) {
              releaseStream(key);
              continue;
            }
            streamsRef.current[element.id] = stream;
            mediaRef.current[element.id] = videoFor(stream);
          } else if (element.type === 'media') {
            const resolved = resolveSource(element.src, element.assetId, assets);
            if (!resolved || mediaRef.current[element.id]) continue;
            const video = document.createElement('video');
            video.src = resolved;
            video.loop = element.loop;
            // Only the broadcast mixer un-mutes an enabled media element.
            video.muted = true;
            video.playsInline = true;
            video.preload = 'auto';
            mediaRef.current[element.id] = video;
            syncMediaAudioRef.current();
            void video.play().catch(() => {});
          }
          setSourceError(null);
        } catch (error) {
          setSourceError(error instanceof Error ? error.message : 'Capture source unavailable');
        }
      }
    };

    void start();

    return () => {
      cancelled = true;
      Object.keys(streamsRef.current).forEach(key => releaseStream(key));
      Object.values(mediaRef.current).forEach(video => {
        video.pause();
        video.srcObject = null;
        video.removeAttribute('src');
      });
      streamsRef.current = {};
      mediaRef.current = {};
      videosRef.current = {};
      syncMediaAudioRef.current();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sourceKey, enableCamera, assets]);


  // Audio-input devices join the same mix as enabled media elements.
  React.useEffect(() => {
    if (!enableAudio) return;
    let cancelled = false;

    const start = async () => {
      const mixer = audioMixerRef.current;
      if (!mixer) return;
      for (const element of audioElements) {
        if (element.type !== 'audioInput') continue;
        try {
          let stream: MediaStream;
          try {
            stream = await navigator.mediaDevices.getUserMedia({
              audio: rawAudioConstraints(element.deviceId || undefined),
              video: false
            });
          } catch {
            stream = await navigator.mediaDevices.getUserMedia({
              audio: rawAudioConstraints(),
              video: false
            });
          }
          if (cancelled) {
            stream.getTracks().forEach(track => track.stop());
            continue;
          }
          audioStreamsRef.current[element.id] = stream;
          mixer.addInput(element.id, stream);
          publishSceneAudio(mixer);
        } catch (error) {
          setSourceError(error instanceof Error ? error.message : 'Audio input unavailable');
        }
      }
    };

    void start();

    return () => {
      cancelled = true;
      const mixer = audioMixerRef.current;
      for (const element of audioElements) {
        if (element.type === 'audioInput') mixer?.removeInput(element.id);
      }
      Object.values(audioStreamsRef.current).forEach(stream => stream.getTracks().forEach(track => track.stop()));
      audioStreamsRef.current = {};
      if (mixer) publishSceneAudio(mixer);
      else setSceneAudioTracks([]);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [audioKey, enableAudio]);

  // NDI audio joins the same broadcast mix. Each route is its own tiny Web
  // Audio destination, fed by PCM packets relayed from the native receiver.
  React.useEffect(() => {
    if (!enableAudio) return;
    const mixer = audioMixerRef.current;
    if (!mixer) return;
    const handles = ndiAudioHandlesRef.current;

    const detach = (elementId: string) => {
      const handle = handles[elementId];
      if (!handle) return;
      mixer.removeInput(`ndi-audio:${elementId}`);
      handle.dispose();
      delete handles[elementId];
    };

    const sync = () => {
      let enabled = true;
      try {
        enabled = StorageService.getSettings().ndiEnableAudio !== false;
      } catch {}
      for (const element of ndiAudioElements) {
        if (element.type !== 'browser') continue;
        if (!enabled) {
          detach(element.id);
          continue;
        }
        if (handles[element.id]) continue;
        try {
          const handle = createNdiAudioStream(element.url);
          handles[element.id] = handle;
          mixer.addInput(`ndi-audio:${element.id}`, handle.stream);
        } catch {
          setSourceError('NDI audio unavailable');
        }
      }
      for (const id of Object.keys(handles)) {
        if (!ndiAudioElements.some(element => element.id === id)) detach(id);
      }
      publishSceneAudio(mixer);
    };

    sync();
    window.addEventListener('app-settings-updated', sync);
    return () => {
      window.removeEventListener('app-settings-updated', sync);
      for (const id of Object.keys(handles)) detach(id);
      publishSceneAudio(mixer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enableAudio, ndiAudioKey]);

  // Browser sources: stream MJPEG feeds via native C proxy when possible, or capture offscreen webviews cleanly.
  React.useEffect(() => {
    if (!enableCamera || browserElements.length === 0) return;
    const host = hostRef.current;
    if (!host) return;
    let disposed = false;
    const ipc = getElectronIpc();
    const timers: number[] = [];
    const mjpegCleanups: Array<() => void> = [];
    const objectUrls: Record<string, string> = {};

    const mountWebview = (elementId: string, url: string, frameRate = 30) => {
      if (disposed || webviewsRef.current[elementId]) return;
      const webview = document.createElement('webview') as WebviewElement;
      webview.src = url;
      webview.style.cssText =
        'position:absolute;left:0;top:0;width:1280px;height:720px;opacity:0.01;pointer-events:none;z-index:-1;';
      webview.setAttribute('allowpopups', 'false');
      host.appendChild(webview);
      webviewsRef.current[elementId] = webview;

      let busy = false;
      let loadFailed = false;
      const grab = async () => {
        if (disposed || busy || loadFailed) return;
        const current = webviewsRef.current[elementId];
        if (!current || typeof current.capturePage !== 'function') return;
        busy = true;
        try {
          const image = await current.capturePage();
          if (disposed) return;

          let nextSrc: string;
          let nextBlobUrl: string | null = null;
          if (typeof image.toJPEG === 'function') {
            const jpegBytes = image.toJPEG(80);
            const copy = new Uint8Array(jpegBytes.byteLength);
            copy.set(jpegBytes);
            nextBlobUrl = URL.createObjectURL(new Blob([copy], { type: 'image/jpeg' }));
            nextSrc = nextBlobUrl;
          } else {
            nextSrc = image.toDataURL();
          }

          const img = new Image();
          img.onload = () => {
            if (disposed) {
              if (nextBlobUrl) URL.revokeObjectURL(nextBlobUrl);
              return;
            }
            if (objectUrls[elementId]) {
              URL.revokeObjectURL(objectUrls[elementId]);
              delete objectUrls[elementId];
            }
            if (nextBlobUrl) objectUrls[elementId] = nextBlobUrl;
            browsersRef.current[elementId] = img;
          };
          img.onerror = () => {
            if (nextBlobUrl) URL.revokeObjectURL(nextBlobUrl);
          };
          img.src = nextSrc;
        } catch {
          /* capture can fail while the page loads */
        } finally {
          busy = false;
        }
      };

      const scheduleNext = () => {
        if (disposed || loadFailed) return;
        const interval = Math.max(1000 / 60, Math.round(1000 / Math.min(60, Math.max(1, frameRate))));
        const timer = window.setTimeout(async () => {
          await grab();
          scheduleNext();
        }, interval);
        timers.push(timer);
      };

      const onReady = () => {
        void grab().then(scheduleNext);
      };
      webview.addEventListener('dom-ready', onReady);
      // Capturing a webview whose document failed to load (offline camera, DNS
      // failure, refused connection) crashes the renderer on Electron 32, so a
      // failed load stops the capture loop instead of retrying it.
      webview.addEventListener('did-fail-load', () => {
        loadFailed = true;
      });
    };

    const mountMjpeg = (elementId: string, elementUrl: string, candidates: string[]) => {
      const release = acquireMjpegStream(
        candidates,
        bitmap => {
          if (!disposed) {
            browsersRef.current[elementId] = bitmap;
            // A recovered NDI receiver (or a reconnected HTTP MJPEG source)
            // has delivered a fresh frame; clear the earlier unavailable note.
            setSourceError(null);
          }
        },
        (message) => {
          if (disposed) return;
          if (elementUrl.startsWith('ndi://')) {
            setSourceError(
              message ||
                'NDI source unavailable. Install NDI Tools (NDI 6 runtime) and make sure the source is online.'
            );
            return;
          }
          // The URL was resolved to a stream, so a webview fallback would try to
          // capture a page that is not there — which crashes the renderer.  An
          // offline camera has to read as an error, not as a crash.
          setSourceError(message || 'Camera stream unavailable. Check that the camera is online.');
        }
      );
      mjpegCleanups.push(release);
    };

    for (const element of browserElements) {
      if (element.type !== 'browser') continue;
      const url = element.url && element.url !== 'https://' ? element.url : '';
      if (!url || webviewsRef.current[element.id]) continue;

      const mjpegCandidates = resolveDirectMjpegUrls(url);
      if (mjpegCandidates.length > 0) {
        mountMjpeg(element.id, url, mjpegCandidates);
      } else if (ipc && /^https?:/i.test(url)) {
        // A camera viewer page wraps a real MJPEG stream, and capturing such a
        // page in a webview crashes the renderer.  Resolve the stream first and
        // only fall back to the webview when it really is a page.
        void ipc
          .invoke('resolve-browser-source', url)
          .then((result: { kind?: string; url?: string } | null) => {
            if (disposed || webviewsRef.current[element.id]) return;
            if (result?.kind === 'mjpeg' && result.url) mountMjpeg(element.id, url, [result.url]);
            else mountWebview(element.id, url, element.frameRate);
          })
          .catch(() => {
            if (!disposed) mountWebview(element.id, url, element.frameRate);
          });
      } else {
        mountWebview(element.id, url, element.frameRate);
      }
    }

    return () => {
      disposed = true;
      timers.forEach(timer => window.clearTimeout(timer));
      mjpegCleanups.forEach(release => release());
      Object.values(objectUrls).forEach(u => URL.revokeObjectURL(u));
      Object.values(webviewsRef.current).forEach(webview => webview.remove());
      webviewsRef.current = {};
      browsersRef.current = {};
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [browserKey, enableCamera]);

  const renderPropsRef = React.useRef({
    scene,
    slide,
    theme,
    scenesById,
    assets,
    itemVideoBgUrl,
    itemVideoBgType,
    globalVideoBgUrl,
    globalVideoBgType
  });
  const dirtyRef = React.useRef(true);
  const animationSignatureRef = React.useRef('');
  const animationStartedAtRef = React.useRef(0);
  renderPropsRef.current = {
    scene,
    slide,
    theme,
    scenesById,
    assets,
    itemVideoBgUrl,
    itemVideoBgType,
    globalVideoBgUrl,
    globalVideoBgType
  };
  dirtyRef.current = true;

  React.useEffect(() => {
    let frame = 0;
    let running = true;
    let lastPaint = 0;

    const paint = (now: number) => {
      if (!running) return;
      frame = requestAnimationFrame(paint);
      const current = renderPropsRef.current;
      const requestedFps = current.scene.elements.reduce(
        (max, element) => (element.type === 'browser' ? Math.max(max, element.frameRate || 30) : max),
        30
      );
      // Paint immediately when content changes; otherwise pace at the highest
      // browser frame rate (30–60) so a 60fps browser source is not halved.
      if (!dirtyRef.current && now - lastPaint < 1000 / Math.min(60, Math.max(30, requestedFps))) return;
      dirtyRef.current = false;
      lastPaint = now;

      const canvas = canvasRef.current;
      const context = canvas?.getContext('2d');
      if (canvas && context) {
        const signature = sceneAnimationSignature(current.scene);
        if (signature !== animationSignatureRef.current) {
          animationSignatureRef.current = signature;
          animationStartedAtRef.current = now;
        }
        const animationTimeMs = Math.max(0, now - animationStartedAtRef.current);
        drawScene(
          context,
          current.scene,
          {
            slide: current.slide,
            theme: current.theme,
            timeMs: animationTimeMs,
            videos: videosRef.current,
            media: mediaRef.current,
            browsers: browsersRef.current,
            backgroundVideo: backgroundVideoRef.current,
            assets: current.assets,
            scenes: current.scenesById,
            itemBackground: current.itemVideoBgUrl
              ? { url: current.itemVideoBgUrl, type: current.itemVideoBgType }
              : null,
            globalBackground: current.globalVideoBgUrl
              ? { url: current.globalVideoBgUrl, type: current.globalVideoBgType }
              : null
          },
          canvas.width,
          canvas.height
        );
      }
    };

    frame = requestAnimationFrame(paint);
    return () => {
      running = false;
      cancelAnimationFrame(frame);
    };
  }, []);

  return (
    <div className={className}>
      <canvas
        ref={canvasRef}
        data-scene-role={sceneRole}
        width={renderWidth}
        height={renderHeight}
        className="block h-full w-full rounded border border-border bg-black"
        style={{ aspectRatio: `${canvasWidth} / ${canvasHeight}` }}
      />
      <div ref={hostRef} aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden" />
      {sourceError && enableCamera && <p className="mt-1 text-2xs text-warning">{sourceError}</p>}
    </div>
  );
});
