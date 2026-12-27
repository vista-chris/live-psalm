import React from 'react';
import { Slide, Theme } from '../types/presentation';
import { drawScene } from './render';
import { sceneAnimationSignature } from './animation';
import { scenePaintTargetFps } from './scenePaintCadence';
import {
  isLyricMotionEnabled,
  lyricMotionTimingKey,
  lyricMotionTotalMs
} from '../services/lyricMotion';
import { usePrefersReducedMotion } from '../utils/usePrefersReducedMotion';

/**
 * The slide identity and motion timing restart the lyric entrance, while
 * font/colour edits and unrelated scene changes do not.
 */
function sceneLyricMotionSignature(
  sceneId: string,
  slide: Slide | null,
  theme: Theme,
  reducedMotion: boolean
): string {
  if (
    reducedMotion ||
    !slide?.content ||
    slide.presentation ||
    !isLyricMotionEnabled(theme.lyricMotion)
  ) {
    return '';
  }
  return [
    sceneId,
    slide.id,
    slide.content,
    lyricMotionTimingKey(theme.lyricMotion, slide.content)
  ].join('|');
}

/**
 * Capture cards and cameras default to a small 640×480 stream in Chromium,
 * which then gets upscaled/cropped into a 1920×1080 scene. Ask the device for
 * a high-resolution mode matching the element frame, and disable Chromium's
 * implicit crop/resize so the original aspect ratio reaches the contain/cover
 * renderer intact.
 */
function cameraTrackConstraints(deviceId: string, frameWidth: number, frameHeight: number): MediaTrackConstraints {
  const aspect = frameWidth > 0 && frameHeight > 0 ? frameWidth / frameHeight : 16 / 9;
  const width = 1920;
  const height = Math.min(2160, Math.max(720, Math.round(width / aspect)));
  return {
    ...(deviceId ? { deviceId: { exact: deviceId } } : {}),
    width: { ideal: width },
    height: { ideal: height },
    frameRate: { ideal: 30 },
    resizeMode: 'none'
  } as MediaTrackConstraints;
}
import { MediaElement, SceneDocument } from './types';
import type { MediaAsset } from '../types/presentation';
import { captureDesktop } from './sources';
import { acquireStream, releaseStream } from './sourceStreams';
import { acquireBrowserSource, BrowserSourceLease } from './browserSources';
import { acquireSharedVideo, releaseSharedVideo } from './sharedVideos';
import { registerSceneMediaVideo } from './sceneMediaRegistry';
import { createNdiAudioStream } from './ndiAudio';
import { sceneActivation } from './sceneActivation';
import { StorageService } from '../services/storage';
import { useSceneScenes } from './store';
import { setSceneAudioTracks } from './sceneAudio';
import { SceneAudioMixer } from './sceneAudioMix';
import { rawAudioConstraints } from '../services/audioConstraints';
import { loadAssetUrls, resolveSource } from './assetUrls';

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
  /** Optional paint cadence cap for editor previews; defaults to 60. */
  maxFps?: number;
  /** Minimum cadence for the broadcast surface, following stream quality. */
  targetFps?: number;
  /** Formatted active countdown text for the Countdown text binding. */
  countdownText?: string;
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
  outputHeight,
  maxFps = 60,
  targetFps,
  countdownText
}) => {
  const canvasRef = React.useRef<HTMLCanvasElement>(null);
  const reducedMotion = usePrefersReducedMotion();
  const videosRef = React.useRef<Record<string, HTMLVideoElement>>({});
  const mediaRef = React.useRef<Record<string, HTMLVideoElement>>({});
  const streamsRef = React.useRef<Record<string, MediaStream>>({});
  const heldVideosRef = React.useRef<Record<string, HTMLVideoElement>>({});
  const browserLeasesRef = React.useRef<Record<string, BrowserSourceLease>>({});
  const [sourceError, setSourceError] = React.useState<string | null>(null);
  const sourceErrorRef = React.useRef<string | null>(null);
  sourceErrorRef.current = sourceError;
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
  const scenes = useSceneScenes();
  const scenesById = React.useMemo(() => {
    const map: Record<string, SceneDocument> = {};
    scenes.forEach(item => {
      map[item.id] = item;
    });
    return map;
  }, [scenes]);

  const activeElementList = React.useSyncExternalStore(
    sceneActivation.subscribeSurface,
    () => sceneActivation.getSurfaceElements(sceneSurfaceIdRef.current),
    () => sceneActivation.getSurfaceElements(sceneSurfaceIdRef.current)
  );
  React.useEffect(() => {
    const surfaceId = sceneSurfaceIdRef.current;
    sceneActivation.updateSurface(surfaceId, scene, scenesById);
    return () => sceneActivation.removeSurface(surfaceId);
  }, [scene, scenesById]);
  const activeElementIds = React.useMemo(
    () => new Set(activeElementList),
    [activeElementList]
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
    const mediaRegistrations: Array<() => void> = [];

    const videoFor = (stream: MediaStream) => {
      const video = document.createElement('video');
      video.playsInline = true;
      video.muted = true;
      video.autoplay = true;
      video.srcObject = stream;
      void video.play().catch(() => {});
      return video;
    };
    const holdVideo = (
      key: string,
      factory: () => HTMLVideoElement,
      cleanup?: (video: HTMLVideoElement) => void
    ) => {
      let video = heldVideosRef.current[key];
      if (!video) {
        video = acquireSharedVideo(key, factory, cleanup);
        heldVideosRef.current[key] = video;
      }
      return video;
    };

    const start = async () => {
      for (const element of sourceElements) {
        if (cancelled) return;
        try {
          if (element.type === 'camera') {
            const key = `camera:${element.deviceId || 'default'}`;
            let stream = streamsRef.current[key];
            if (!stream) {
              stream = await acquireStream(key, () =>
                navigator.mediaDevices.getUserMedia({
                  video: cameraTrackConstraints(element.deviceId, element.frame.width, element.frame.height),
                  audio: false
                })
              );
              if (cancelled) {
                releaseStream(key);
                continue;
              }
              streamsRef.current[key] = stream;
            }
            videosRef.current[element.deviceId || 'default'] = holdVideo(key, () => videoFor(stream!));
          } else if (element.type === 'videoDevice') {
            const key = `video:${element.deviceId || 'default'}`;
            let stream = streamsRef.current[key];
            if (!stream) {
              stream = await acquireStream(key, () =>
                navigator.mediaDevices.getUserMedia({
                  video: cameraTrackConstraints(element.deviceId, element.frame.width, element.frame.height),
                  audio: false
                })
              );
              if (cancelled) {
                releaseStream(key);
                continue;
              }
              streamsRef.current[key] = stream;
            }
            mediaRef.current[element.id] = holdVideo(key, () => videoFor(stream!));
          } else if (element.type === 'display' || element.type === 'window') {
            if (!element.sourceId) continue;
            const key = `desktop:${element.sourceId}`;
            let stream = streamsRef.current[key];
            if (!stream) {
              stream = await acquireStream(key, () => captureDesktop(element.sourceId));
              if (cancelled) {
                releaseStream(key);
                continue;
              }
              streamsRef.current[key] = stream;
            }
            mediaRef.current[element.id] = holdVideo(key, () => videoFor(stream!));
          } else if (element.type === 'media') {
            const resolved = resolveSource(element.src, element.assetId, assets);
            if (!resolved) continue;
            const key = `media:${resolved}:${element.loop ? 1 : 0}`;
            const video = holdVideo(
              key,
              () => {
                const next = document.createElement('video');
                next.src = resolved;
                next.loop = element.loop;
                // Only the broadcast mixer un-mutes an enabled media element.
                next.muted = true;
                next.playsInline = true;
                next.preload = 'auto';
                return next;
              },
              node => {
                node.srcObject = null;
                node.removeAttribute('src');
                node.load();
              }
            );
            mediaRef.current[element.id] = video;
            if (sceneRole === 'broadcast') {
              mediaRegistrations.push(registerSceneMediaVideo(scene.id, element.id, video));
            }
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
      mediaRegistrations.forEach(unregister => unregister());
      Object.keys(heldVideosRef.current).forEach(key => releaseSharedVideo(key));
      heldVideosRef.current = {};
      Object.keys(streamsRef.current).forEach(key => releaseStream(key));
      streamsRef.current = {};
      mediaRef.current = {};
      videosRef.current = {};
      syncMediaAudioRef.current();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sourceKey, enableCamera, assets, sceneRole, scene.id]);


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

  // Browser sources are shared, persistent leases (like OBS' non-duplicated
  // browser source).  Opening an editor/multiview or selecting another scene
  // only adds/removes readers; it never reloads the page itself.
  React.useEffect(() => {
    if (!enableCamera || browserElements.length === 0) return;
    let disposed = false;
    const cleanups: Array<() => void> = [];
    for (const element of browserElements) {
      if (element.type !== 'browser') continue;
      const url = element.url && element.url !== 'https://' ? element.url.trim() : '';
      if (!url || browserLeasesRef.current[element.id]) continue;
      const lease = acquireBrowserSource(url, element.frameRate || 30);
      browserLeasesRef.current[element.id] = lease;
      const unsubscribe = lease.subscribe(() => {
        if (disposed) return;
        const message = lease.getError();
        if (message) {
          sourceErrorRef.current = message;
          setSourceError(message);
        } else if (sourceErrorRef.current !== null) {
          sourceErrorRef.current = null;
          setSourceError(null);
        }
      });
      cleanups.push(() => {
        unsubscribe();
        lease.release();
        if (browserLeasesRef.current[element.id] === lease) {
          delete browserLeasesRef.current[element.id];
        }
      });
    }
    return () => {
      disposed = true;
      cleanups.forEach(cleanup => cleanup());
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
    globalVideoBgType,
    countdownText,
    targetFps,
    ndiFps: 30,
    reducedMotion
  });
  const dirtyRef = React.useRef(true);
  const animationSignatureRef = React.useRef('');
  const animationStartedAtRef = React.useRef(0);
  const lyricMotionSignatureRef = React.useRef('');
  const lyricMotionStartedAtRef = React.useRef(0);
  const lyricMotionActiveRef = React.useRef(false);
  renderPropsRef.current = {
    scene,
    slide,
    theme,
    scenesById,
    assets,
    itemVideoBgUrl,
    itemVideoBgType,
    globalVideoBgUrl,
    globalVideoBgType,
    countdownText,
    targetFps,
    reducedMotion,
    ndiFps: (() => {
      try {
        return StorageService.getSettings().ndiFps ?? 30;
      } catch {
        return 30;
      }
    })()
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
      // Paint immediately when content changes; otherwise pace at the highest
      // browser frame rate (30–60), capped for editor previews. Static scenes
      // only need an occasional refresh to pick up async image loads.
      const lyricSignature = sceneLyricMotionSignature(
        current.scene.id,
        current.slide,
        current.theme,
        current.reducedMotion
      );
      if (lyricSignature !== lyricMotionSignatureRef.current) {
        lyricMotionSignatureRef.current = lyricSignature;
        lyricMotionStartedAtRef.current = now;
      }
      const lyricElapsedMs = lyricSignature
        ? Math.max(0, now - lyricMotionStartedAtRef.current)
        : undefined;
      const lyricTotalMs = lyricSignature
        ? lyricMotionTotalMs(current.theme.lyricMotion, current.slide?.content || '')
        : 0;
      const lyricMotionActive =
        Boolean(lyricSignature) && (lyricElapsedMs ?? 0) < lyricTotalMs;
      // Ensure the settled frame is drawn even when the entrance ends between
      // slow static-scene ticks.
      if (lyricMotionActiveRef.current && !lyricMotionActive) dirtyRef.current = true;
      lyricMotionActiveRef.current = lyricMotionActive;

      const paintFps = scenePaintTargetFps(
        current.scene,
        maxFps,
        current.ndiFps,
        current.targetFps,
        lyricMotionActive
      );
      if (!dirtyRef.current && now - lastPaint < 1000 / paintFps) return;
      dirtyRef.current = false;
      lastPaint = now;

      const canvas = canvasRef.current;
      const context = canvas?.getContext('2d');
      if (canvas && context) {
        const browsers: Record<string, HTMLImageElement | ImageBitmap | HTMLCanvasElement> = {};
        for (const [elementId, lease] of Object.entries(browserLeasesRef.current)) {
          const frame = lease.getFrame();
          if (frame) browsers[elementId] = frame;
        }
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
            countdownText: current.countdownText,
            timeMs: animationTimeMs,
            lyricMotionElapsedMs: lyricElapsedMs,
            lyricMotionReducedMotion: current.reducedMotion,
            videos: videosRef.current,
            media: mediaRef.current,
            browsers,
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
        // Lightweight change signal for cheap mirror/feed copies. Static
        // scenes do not advance this, so consumers can skip redundant work.
        canvas.dataset.paintRevision = String(
          (Number(canvas.dataset.paintRevision) || 0) + 1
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
      {sourceError && enableCamera && <p className="mt-1 text-2xs text-warning">{sourceError}</p>}
    </div>
  );
});
