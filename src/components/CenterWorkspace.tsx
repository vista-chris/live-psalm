import React, { useState, useEffect, useRef } from 'react';
import { PlaylistItem, Slide, SectionTag, Theme, AudienceAlert, MediaAsset, ProjectorLayout } from '../types/presentation';
import { BroadcastService } from '../services/broadcast';
import {
  Eye,
  Tv,
  Zap,
  X,
  MonitorPlay,
  Circle,
  LayoutGrid,
  List,
  AlignLeft,
  Scissors,
  Merge,
  Plus,
  Trash2,
  Copy,
  Repeat,
  MessageSquare,
  Bell,
  Music2,
  Volume2,
  Eraser,
  Film,
  Layers,
  BookOpen,
  Globe,
  Pencil
} from 'lucide-react';
import { getFlexibleFontSize } from '../utils/fontSize';
import { StorageService } from '../services/storage';
import { cn } from '../lib/utils';
import { SlideTextBands } from './SlideTextBands';
import { SafeAreaGuide } from './SafeAreaGuide';
import { Button } from './ui/button';
import { Input } from './ui/input';
import { Badge } from './ui/badge';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select';
import { EmptyState } from './ui/primitives';
import { AudioMeterOverlay } from './AudioMeter';
import { LiveSceneMediaControls } from './LiveSceneMediaControls';
import { AudienceCameraLayer } from './AudienceCameraLayer';
import { useAudioLevels, useAudioSettings, useStreamStatus } from '../hooks/useAudio';
import { audioMonitor } from '../services/audioMonitor';
import { useBroadcastResolution } from '../services/broadcastOutput';
import { SceneCanvas } from '../scene/SceneCanvas';
import { ScenePanel } from '../scene/ScenePanel';
import { getActiveScene, getPreviewScene, sceneLibrary, useSceneLibrary } from '../scene/store';
import {
  SCENES_PANEL_BOTTOM_RESERVE,
  SCENES_PANEL_DEFAULT_HEIGHT,
  SCENES_PANEL_MAX_HEIGHT,
  SCENES_PANEL_MIN_HEIGHT,
  clampScenesPanelHeight,
  readScenesPanelHeight,
  saveScenesPanelHeight
} from '../scene/scenesPanelLayout';
import { setSceneCanvas } from '../services/sceneCanvas';
import { PresentationLiveView } from '../presentation/PresentationSlideView';
import { resolveEffectiveBackground, themeBackgroundBlur } from '../services/slideBackground';

const WORKSPACE_QUICK_BIBLE_VERSIONS = [
  { id: 'bible-swahili-suv', abbr: 'SUV (Swahili)' },
  { id: 'bible-swahili-rsuv', abbr: 'RSUV (Swahili)' },
  { id: 'bible-eng-amp', abbr: 'AMP' },
  { id: 'bible-eng-niv', abbr: 'NIV' },
  { id: 'bible-eng-nkjv', abbr: 'NKJV' },
  { id: 'bible-eng-esv', abbr: 'ESV' },
  { id: 'bible-eng-nlt', abbr: 'NLT' },
  { id: 'bible-eng-kjv', abbr: 'KJV' },
  { id: 'bible-eng-nasb', abbr: 'NASB' },
  { id: 'bible-eng-tpt', abbr: 'TPT' },
  { id: 'bible-eng-gnt', abbr: 'GNT' },
  { id: 'bible-eng-asv', abbr: 'ASV' },
  { id: 'bible-eng-rsv', abbr: 'RSV' },
  { id: 'bible-eng-tlb', abbr: 'TLB' }
];

interface CenterWorkspaceProps {
  activeItem: PlaylistItem | null;
  previewSlide: Slide | null;
  liveSlide: Slide | null;
  /** Theme for the selected item’s content kind (Bible or song). */
  previewTheme: Theme;
  /** Theme for what is on air right now. */
  liveTheme: Theme;
  audienceViewMode?: 'near' | 'far';
  lastViewedSlideMap?: Record<string, string>;
  activeTranslationId?: string;
  parallelTranslationId?: string | null;
  targetParallelVersionId?: string | null;
  onTranslateActiveBible?: (targetVersionId?: string, specificSlide?: Slide) => void;
  onSwitchBibleTranslation?: (primaryId: string, parallelId: string | null) => void;
  mediaList?: MediaAsset[];
  /** Media selected in the library — shown in Preview only until presented */
  previewMedia?: MediaAsset | null;
  onPresentPreviewMedia?: (media: MediaAsset) => void;
  onClearPreviewMedia?: () => void;
  /** Global persistent video BG URL for preview (from App state) */
  globalVideoBgUrl?: string | null;
  globalVideoBgType?: 'image' | 'video' | null;
  onSelectSlidePreview: (slide: Slide) => void;
  onSendSlideLive: (slide: Slide) => void;
  onJumpSection: (sectionLabel: SectionTag) => void;
  onTriggerLowerThirdAnnouncement: (slide: Slide) => void;
  onClearLowerThirdAnnouncement: () => void;
  activeLowerThirdText: { title?: string; content?: string } | null;
  /** Show the live ticker on the Preview/Program monitors (audience target). */
  showProgramTicker?: boolean;
  /** Show the live ticker on the Broadcast monitor (stream/OBS target). */
  showBroadcastTicker?: boolean;
  onUpdateItemSlides?: (itemId: string, updatedSlides: Slide[]) => void;
  onClearLiveSlide?: () => void;
  onApplyBackground?: (media: MediaAsset, scope: 'global' | 'item' | 'slide', targetSlide?: Slide) => void;
  onClearBackground?: () => void;
  /** Opens the slide settings sheet. */
  onOpenInspector?: () => void;
  /** Opens the stream setup dialog from the broadcast monitor. */
  onOpenStreamSettings?: () => void;
  /** Updates the active theme (e.g. broadcastLayout, linkLayoutToBroadcast, projectorLayout). */
  onUpdateTheme?: (updated: Partial<Theme>) => void;
  /** Countdown seconds, mirrored into the broadcast scene. */
  countdownSeconds?: number;
  /** Formatted active countdown text for the Countdown scene text binding. */
  countdownText?: string;
  /** Opens the editor for the service item's presentation, when it has one. */
  onEditActivePresentation?: (presentationId: string) => void;
}

function LayerChip({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="h-6 rounded-sm border border-border bg-background/60 px-1.5 text-2xs text-muted-foreground transition-colors hover:border-ring/50 hover:text-foreground"
    >
      {label}
    </button>
  );
}

const SECTION_TAGS: SectionTag[] = [
  'Verse 1',
  'Verse 2',
  'Verse 3',
  'Verse 4',
  'Pre-Chorus',
  'Chorus',
  'Chorus 2',
  'Bridge',
  'Tag',
  'Intro',
  'Outro',
  'Ending',
  'Scripture',
  'Slide',
  'Title'
];

/** ProPresenter-style color-coded group colors */
function getSectionGroupColor(tag?: SectionTag): { bar: string; badge: string; border: string } {
  if (!tag) return { bar: 'bg-slate-600', badge: 'bg-slate-800 text-slate-300 border-slate-600', border: 'border-slate-700' };
  if (tag.startsWith('Chorus')) {
    return { bar: 'bg-rose-500', badge: 'bg-rose-950/90 text-rose-300 border-rose-500/50', border: 'border-rose-500/50' };
  }
  if (tag.startsWith('Verse')) {
    return { bar: 'bg-blue-500', badge: 'bg-blue-950/90 text-blue-300 border-blue-500/50', border: 'border-blue-500/50' };
  }
  if (tag === 'Bridge') {
    return { bar: 'bg-purple-500', badge: 'bg-purple-950/90 text-purple-300 border-purple-500/50', border: 'border-purple-500/50' };
  }
  if (tag === 'Pre-Chorus') {
    return { bar: 'bg-amber-500', badge: 'bg-amber-950/90 text-amber-300 border-amber-500/50', border: 'border-amber-500/50' };
  }
  if (tag === 'Tag' || tag === 'Ending') {
    return { bar: 'bg-pink-500', badge: 'bg-pink-950/90 text-pink-300 border-pink-500/50', border: 'border-pink-500/50' };
  }
  if (tag === 'Intro' || tag === 'Outro') {
    return { bar: 'bg-emerald-500', badge: 'bg-emerald-950/90 text-emerald-300 border-emerald-500/50', border: 'border-emerald-500/50' };
  }
  if (tag === 'Scripture') {
    return { bar: 'bg-yellow-500', badge: 'bg-yellow-950/90 text-yellow-300 border-yellow-500/50', border: 'border-yellow-500/50' };
  }
  return { bar: 'bg-indigo-500', badge: 'bg-indigo-950/90 text-indigo-300 border-indigo-500/50', border: 'border-indigo-500/50' };
}

const PAD_KEYS: { key: string; freq: number }[] = [
  { key: 'C', freq: 130.81 },
  { key: 'C#', freq: 138.59 },
  { key: 'D', freq: 146.83 },
  { key: 'Eb', freq: 155.56 },
  { key: 'E', freq: 164.81 },
  { key: 'F', freq: 174.61 },
  { key: 'F#', freq: 185.0 },
  { key: 'G', freq: 196.0 },
  { key: 'Ab', freq: 207.65 },
  { key: 'A', freq: 220.0 },
  { key: 'Bb', freq: 233.08 },
  { key: 'B', freq: 246.94 }
];

/** Renders a 16:9 slide canvas — shared by both PREVIEW and PROGRAM monitors */
export const SlideCanvas: React.FC<{
  slide: Slide | null;
  theme: Theme;
  label: string;
  isLive: boolean;
  audienceViewMode?: 'near' | 'far';
  dimmed?: boolean;
  itemVideoBgUrl?: string | null;
  itemVideoBgType?: 'image' | 'video' | null;
  globalVideoBgUrl?: string | null;
  globalVideoBgType?: 'image' | 'video' | null;
  transitionName?: string;
  /** Change to replay the lyric entrance on this preview surface. */
  motionReplayKey?: string | number;
  /** Preview-only safe-area guide; never drawn on live outputs. */
  showSafeAreaGuide?: boolean;
}> = ({
  slide,
  theme,
  isLive,
  audienceViewMode = 'near',
  itemVideoBgUrl,
  itemVideoBgType,
  globalVideoBgUrl,
  globalVideoBgType,
  transitionName,
  motionReplayKey,
  showSafeAreaGuide = false
}) => {
  const isFarPreview = isLive && audienceViewMode === 'far';
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [liveTimecode, setLiveTimecode] = useState<{ current: number; duration: number } | null>(null);
  const layout: ProjectorLayout =
    theme.projectorLayout || (theme.lowerThirdStyle ? 'lower_third' : 'centered');
  const isBanner = layout === 'lower_third' || layout === 'top_banner';
  const isBoxed = layout === 'boxed_card';

  const resolvedBackground = resolveEffectiveBackground({
    slide,
    theme,
    item: itemVideoBgUrl ? { url: itemVideoBgUrl, type: itemVideoBgType } : null,
    global: globalVideoBgUrl ? { url: globalVideoBgUrl, type: globalVideoBgType } : null
  });
  const bgUrl = resolvedBackground?.url ?? null;
  const isVideo = resolvedBackground?.isVideo ?? false;
  const isPureMediaSlide = resolvedBackground?.isPureMedia ?? false;
  const isPureForegroundVideo = isPureMediaSlide && isVideo;
  const isPureImageSlide = isPureMediaSlide && !isVideo;
  // Theme blur belongs to decorative backgrounds behind text. A pure media
  // slide is the foreground content itself, so it must stay sharp.
  const backgroundBlur = themeBackgroundBlur(theme, resolvedBackground);
  const backgroundBlurStyle = backgroundBlur > 0
    ? { filter: `blur(${backgroundBlur}px)`, transform: 'scale(1.04)' }
    : undefined;

  // Sync Program Monitor foreground video with MediaPlayerBar transport commands
  useEffect(() => {
    if (!isPureForegroundVideo) {
      setLiveTimecode(null);
      return;
    }
    const unsub = BroadcastService.subscribe(payload => {
      const v = videoRef.current;
      if (!v) return;
      if (payload.type === 'MEDIA_CMD_PAUSE') {
        v.pause();
      } else if (payload.type === 'MEDIA_CMD_RESUME') {
        v.play().catch(() => {});
      } else if (payload.type === 'MEDIA_CMD_SEEK' && payload.mediaCmd?.seekTo !== undefined) {
        v.currentTime = payload.mediaCmd.seekTo;
      } else if (payload.type === 'MEDIA_CMD_SPEED' && payload.mediaCmd?.playbackRate !== undefined) {
        v.playbackRate = payload.mediaCmd.playbackRate;
      } else if (payload.type === 'MEDIA_CMD_LOOP' && payload.mediaCmd?.loop !== undefined) {
        v.loop = payload.mediaCmd.loop;
      } else if (payload.type === 'MEDIA_STATUS' && payload.mediaStatus) {
        setLiveTimecode({
          current: payload.mediaStatus.currentTime,
          duration: payload.mediaStatus.duration
        });
      }
    });
    return () => unsub();
  }, [isPureForegroundVideo]);

  const fmtSec = (s: number) => {
    if (!isFinite(s) || s < 0) return '0:00';
    const m = Math.floor(s / 60);
    const sec = Math.floor(s % 60);
    return `${m}:${sec.toString().padStart(2, '0')}`;
  };

  // Presentation Editor slides are self-contained documents. They render with
  // the same shared component used by the editor, so the monitor is a true
  // representation of the designed slide.
  if (slide?.presentation) {
    return (
      <div className="absolute inset-0 flex items-center justify-center overflow-hidden bg-black">
        <PresentationLiveView payload={slide.presentation} className="absolute inset-0" />
      </div>
    );
  }

  return (
    <div className="absolute inset-0 flex items-center justify-center overflow-hidden bg-black">
      {/* Background layer */}
      {bgUrl &&
        (isVideo ? (
          <video
            ref={videoRef}
            src={bgUrl}
            autoPlay
            loop={!isPureForegroundVideo}
            muted
            playsInline
            style={backgroundBlurStyle}
            className={`absolute inset-0 h-full w-full ${
              isPureForegroundVideo ? 'object-contain opacity-100' : `object-cover ${isLive ? 'opacity-70' : 'opacity-45'}`
            }`}
          />
        ) : (
          <img
            src={bgUrl}
            alt=""
            style={backgroundBlurStyle}
            className={`absolute inset-0 h-full w-full ${
              isPureImageSlide ? 'object-contain opacity-100' : `object-cover ${isLive ? 'opacity-65' : 'opacity-40'}`
            }`}
          />
        ))}
      {!bgUrl && <div className="absolute inset-0 bg-neutral-950" />}

      {/* Live Camera Layer on Audience Screen / Program Monitor */}
      {theme.audienceCameraEnabled && !isPureForegroundVideo && (
        <AudienceCameraLayer
          enabled={Boolean(theme.audienceCameraEnabled)}
          deviceId={theme.audienceCameraDeviceId}
          mirror={theme.audienceCameraMirror !== false}
          layout={layout}
          hasSlideContent={Boolean(slide && !isPureMediaSlide)}
          cameraOnly={theme.audienceCameraMode === 'camera_only'}
        />
      )}

      {/* Scrim (skipped for full-frame media or Camera Only mode) */}
      {!isPureMediaSlide && !(theme.audienceCameraEnabled && theme.audienceCameraMode === 'camera_only') && (() => {
        const isFullFrameCam =
          Boolean(theme.audienceCameraEnabled) &&
          !((layout === 'split_left' || layout === 'split_right') && slide);
        if (isFullFrameCam && (isBanner || isBoxed || !slide)) return null;
        const scrimAlpha = isFullFrameCam
          ? Math.min(theme.scrimOpacity ?? 0.45, 0.2)
          : (theme.scrimOpacity ?? 0.45);
        return (
          <div
            className="absolute inset-0 z-[7]"
            style={{
              backgroundColor: `rgba(0,0,0,${scrimAlpha})`
            }}
          />
        );
      })()}

      {/* Foreground video timecode */}
      {isPureForegroundVideo && liveTimecode && liveTimecode.duration > 0 && (
        <div className="absolute bottom-2 left-2 z-30 rounded-sm border border-white/15 bg-black/70 px-1.5 py-0.5 font-mono text-[10px] text-white/75">
          {fmtSec(liveTimecode.current)} / {fmtSec(liveTimecode.duration)}
        </div>
      )}

      {/* Slide text — one shared band renderer, identical on every screen (hidden in Camera Only mode) */}
      {!(theme.audienceCameraEnabled && theme.audienceCameraMode === 'camera_only') && (
        <SlideTextBands
          slide={slide}
          theme={theme}
          farMode={isFarPreview}
          emptyLabel={isLive ? 'Output clear' : 'No slide selected'}
          viewTransitionName={transitionName}
          motionReplayKey={motionReplayKey}
        />
      )}
      {showSafeAreaGuide && <SafeAreaGuide margins={theme.safeMargins} />}
    </div>
  );
};

/**
 * Broadcast monitor: what is leaving the machine, with a stereo level meter for
 * the audio that is being sent. Sits next to the programme monitor so the
 * operator can compare stage output and stream output at a glance.
 */
const BroadcastAudioMeterOverlay: React.FC = React.memo(() => {
  const levels = useAudioLevels();
  return <AudioMeterOverlay levels={levels} />;
});

const BroadcastAudioDbReadout: React.FC = React.memo(() => {
  const levels = useAudioLevels();
  return (
    <span className={cn('tabular font-mono', levels.peak >= 0.985 && 'text-live')}>
      {levels.connected ? `${levels.peakDb.toFixed(1)} dB` : 'no input'}
    </span>
  );
});

const BroadcastMonitor: React.FC<{
  liveSlide: Slide | null;
  theme: Theme;
  audienceViewMode?: 'near' | 'far';
  itemVideoBgUrl?: string | null;
  itemVideoBgType?: 'image' | 'video' | null;
  globalVideoBgUrl?: string | null;
  globalVideoBgType?: 'image' | 'video' | null;
  activeAlert?: AudienceAlert | null;
  lowerThird?: { title?: string; content?: string; speed?: string } | null;
  countdownSeconds?: number;
  countdownText?: string;
  mediaList?: MediaAsset[];
  onOpenStreamSettings?: () => void;
}> = React.memo(({
  liveSlide,
  theme,
  itemVideoBgUrl,
  itemVideoBgType,
  globalVideoBgUrl,
  globalVideoBgType,
  activeAlert,
  lowerThird,
  countdownText,
  mediaList = [],
  onOpenStreamSettings
}) => {
  const [audio] = useAudioSettings();
  const status = useStreamStatus();
  const library = useSceneLibrary();
  const broadcastResolution = useBroadcastResolution();
  const activeScene = getActiveScene(library) || library.scenes[0];
  const handleCanvasReady = React.useCallback((canvas: HTMLCanvasElement | null) => {
    setSceneCanvas(canvas);
  }, []);

  // Keep the meter running on the Broadcast monitor whenever audio input is enabled.
  React.useEffect(() => {
    if (audio.source === 'silent' && !status.live) return;
    audioMonitor.retain();
    return () => audioMonitor.release();
  }, [audio.source, status.live]);

  const sourceLabel =
    audio.source === 'mix'
      ? 'Microphone + Programme'
      : audio.source === 'program'
      ? 'Programme audio'
      : audio.source === 'silent'
      ? 'Silent'
      : 'Microphone';

  const handleBroadcastMediaDrop = (e: React.DragEvent) => {
    e.preventDefault();
    if (!activeScene) return;
    try {
      const raw = e.dataTransfer.getData('application/livepsalms-media');
      if (!raw) return;
      const asset: MediaAsset = JSON.parse(raw);
      if (!asset?.url) return;
      sceneLibrary.updateScene(activeScene.id, current => ({
        ...current,
        updatedAt: Date.now(),
        canvas: {
          ...current.canvas,
          background: {
            type: 'image',
            src: asset.url,
            assetId: asset.id,
            from: '#0f172a',
            to: '#020617'
          }
        }
      }));
    } catch {
      /* ignore invalid drop */
    }
  };

  return (
    <section className="flex min-w-0 flex-1 flex-col">
      <header className="mb-1.5 flex items-baseline justify-between gap-2">
        <span className="state-label text-foreground">Broadcast</span>
        <span className="min-w-0 truncate text-2xs text-muted-foreground">
          {status.live ? `Live${status.platform ? ` · ${status.platform}` : ''}` : 'Idle'}
        </span>
      </header>

      <div
        onDragOver={e => e.preventDefault()}
        onDrop={handleBroadcastMediaDrop}
        className="relative mx-auto w-full max-w-[calc(26vh*16/9)] overflow-hidden rounded border border-border bg-black"
        style={{ aspectRatio: '16/9', containerType: 'size' }}
        title="What the live stream is sending (drop a background here to set the broadcast scene background)"
      >
        {activeScene && (
          <SceneCanvas
            scene={activeScene}
            slide={liveSlide}
            theme={theme}
            enableAudio
            sceneRole="broadcast"
            mediaList={mediaList}
            itemVideoBgUrl={itemVideoBgUrl}
            itemVideoBgType={itemVideoBgType}
            globalVideoBgUrl={globalVideoBgUrl}
            globalVideoBgType={globalVideoBgType}
            onCanvasReady={handleCanvasReady}
            outputWidth={broadcastResolution.width}
            outputHeight={broadcastResolution.height}
            targetFps={broadcastResolution.fps}
            countdownText={countdownText}
            className="absolute inset-0"
          />
        )}

        {activeAlert && (
          <div className="absolute left-2 top-2 z-30">
            <Badge variant="warning">{activeAlert.code}</Badge>
          </div>
        )}

        {lowerThird?.content && (
          <div className="absolute inset-x-0 bottom-0 z-20 flex items-center gap-2 border-t border-white/10 bg-black/45 px-2 py-1 backdrop-blur-[2px]">
            <div
              className="animate-crawl-line whitespace-nowrap text-2xs font-medium text-white"
              style={{
                animationDuration:
                  lowerThird.speed === 'slow' ? '32s' : lowerThird.speed === 'fast' ? '13s' : '22s'
              }}
            >
              {lowerThird.content}
            </div>
          </div>
        )}

        {/* Stereo meter, right edge, away from the slide text */}
        <BroadcastAudioMeterOverlay />
        <LiveSceneMediaControls scene={activeScene} />
      </div>

      <footer className="mt-2 space-y-1">
        <div className="flex items-center justify-between gap-2">
          <span className="flex min-w-0 items-center gap-1.5 text-2xs text-muted-foreground">
            <BroadcastAudioDbReadout />
            <span aria-hidden>·</span>
            <span className={cn('truncate', audio.muted && 'text-warning')}>
              {sourceLabel}
              {audio.muted ? ' (muted)' : ''}
            </span>
          </span>
          {onOpenStreamSettings && (
            <Button size="xs" variant="ghost" onClick={onOpenStreamSettings}>
              Setup
            </Button>
          )}
        </div>
      </footer>
    </section>
  );
});

/**
 * Pixel-for-pixel copy of the shared broadcast canvas for the Program monitor
 * when "Livestream on Audience" is enabled. It follows every scene frame,
 * including animations, without creating a second scene renderer or another
 * set of camera/media sources.
 */
const BroadcastCanvasMirror: React.FC<{ className?: string }> = ({ className }) => {
  const canvasRef = React.useRef<HTMLCanvasElement | null>(null);
  React.useEffect(() => {
    let frame = 0;
    let stopped = false;
    let lastRevision = '';
    const paint = () => {
      if (stopped) return;
      const source = document.querySelector<HTMLCanvasElement>('canvas[data-scene-role="broadcast"]');
      const destination = canvasRef.current;
      if (source && destination) {
        // Only copy a frame the broadcast compositor actually painted. This
        // avoids a second 60 Hz full-size canvas copy when a scene is static.
        const revision = source.dataset.paintRevision || '';
        if (revision !== lastRevision) {
          lastRevision = revision;
          if (destination.width !== source.width || destination.height !== source.height) {
            destination.width = source.width;
            destination.height = source.height;
          }
          const context = destination.getContext('2d', { alpha: false });
          if (context) context.drawImage(source, 0, 0);
        }
      }
      frame = requestAnimationFrame(paint);
    };
    frame = requestAnimationFrame(paint);
    return () => {
      stopped = true;
      cancelAnimationFrame(frame);
    };
  }, []);
  return <canvas ref={canvasRef} aria-label="Broadcast mirror" className={className} />;
};

export const CenterWorkspace: React.FC<CenterWorkspaceProps> = ({
  activeItem,
  previewSlide,
  liveSlide,
  previewTheme,
  liveTheme,
  audienceViewMode = 'near',
  lastViewedSlideMap = {},
  activeTranslationId = 'bible-eng-nkjv',
  parallelTranslationId = null,
  targetParallelVersionId = null,
  onTranslateActiveBible,
  onSwitchBibleTranslation,
  mediaList = [],
  previewMedia = null,
  onPresentPreviewMedia,
  onClearPreviewMedia,
  globalVideoBgUrl,
  globalVideoBgType,
  onSelectSlidePreview,
  onSendSlideLive,
  onJumpSection,
  onTriggerLowerThirdAnnouncement,
  onClearLowerThirdAnnouncement,
  activeLowerThirdText,
  showProgramTicker = true,
  showBroadcastTicker = true,
  onUpdateItemSlides,
  onClearLiveSlide,
  onApplyBackground,
  onClearBackground,
  onOpenInspector,
  onOpenStreamSettings,
  onUpdateTheme,
  countdownSeconds = 0,
  countdownText = '',
  onEditActivePresentation
}) => {
  const slideGridContainerRef = useRef<HTMLDivElement | null>(null);
  const mainRef = useRef<HTMLElement | null>(null);
  const scenesPanelRef = useRef<HTMLDivElement | null>(null);
  const scenesResizeRef = useRef<{
    startY: number;
    startHeight: number;
    maxHeight: number;
  } | null>(null);
  const [scenesPanelHeight, setScenesPanelHeight] = useState<number>(() => readScenesPanelHeight());
  const [resizingScenesPanel, setResizingScenesPanel] = useState(false);

  const scenesPanelMaxHeight = React.useCallback(() => {
    const main = mainRef.current;
    const panel = scenesPanelRef.current;
    if (!main || !panel) return SCENES_PANEL_MAX_HEIGHT;
    const mainRect = main.getBoundingClientRect();
    const panelRect = panel.getBoundingClientRect();
    if (mainRect.height <= 0 || panelRect.height <= 0) return SCENES_PANEL_MAX_HEIGHT;
    const available = Math.floor(mainRect.bottom - panelRect.top - SCENES_PANEL_BOTTOM_RESERVE);
    return Math.max(
      SCENES_PANEL_MIN_HEIGHT,
      Math.min(SCENES_PANEL_MAX_HEIGHT, available)
    );
  }, []);

  // Auto-scroll active preview/live slide card into view when stepping or switching Bible chapters
  useEffect(() => {
    const targetId = previewSlide?.id || liveSlide?.id;
    if (!targetId || !slideGridContainerRef.current) return;
    const el = slideGridContainerRef.current.querySelector(`[data-slide-id="${CSS.escape(targetId)}"]`);
    if (el && typeof (el as HTMLElement).scrollIntoView === 'function') {
      (el as HTMLElement).scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    }
  }, [previewSlide?.id, liveSlide?.id, activeItem?.id]);
  // ProPresenter Workspace View Mode: Grid, List, or Reflow Editor
  const [viewMode, setViewMode] = useState<'grid' | 'list' | 'reflow'>('grid');

  // ProPresenter Auto-Advance Loop Timer (in seconds, 0 = Off)
  const [autoAdvanceSec, setAutoAdvanceSec] = useState<number>(0);

  // ProPresenter Live Operator Dock Tab ('none' | 'bgs' | 'stage-msg' | 'pager' | 'pads')
  const sceneState = useSceneLibrary();
  const previewScene = getPreviewScene(sceneState) || sceneState.scenes[0] || null;
  const liveScene = getActiveScene(sceneState) || sceneState.scenes[0] || null;
  const [previewKind, setPreviewKind] = useState<'slide' | 'scene'>('slide');
  const selectSlidePreview = React.useCallback(
    (slide: Slide) => {
      setPreviewKind('slide');
      onSelectSlidePreview(slide);
    },
    [onSelectSlidePreview]
  );
  const [activeDockTab, setActiveDockTab] = useState<'none' | 'scenes' | 'bgs' | 'stage-msg' | 'pager' | 'pads'>('none');
  const [quickBgScope, setQuickBgScope] = useState<'global' | 'item' | 'slide'>('global');

  useEffect(() => {
    if (!resizingScenesPanel) saveScenesPanelHeight(scenesPanelHeight);
  }, [scenesPanelHeight, resizingScenesPanel]);

  // Keep the Scenes drawer inside the available height when it opens or the
  // window changes size, without discarding the operator's preferred height.
  React.useLayoutEffect(() => {
    if (activeDockTab !== 'scenes') return;
    const clampToViewport = () => {
      setScenesPanelHeight(previous =>
        clampScenesPanelHeight(previous, scenesPanelMaxHeight())
      );
    };
    clampToViewport();
    window.addEventListener('resize', clampToViewport);
    return () => window.removeEventListener('resize', clampToViewport);
  }, [activeDockTab, scenesPanelMaxHeight]);

  useEffect(() => {
    if (!resizingScenesPanel) return;
    const onPointerMove = (event: PointerEvent) => {
      const resize = scenesResizeRef.current;
      if (!resize) return;
      const next = resize.startHeight + (event.clientY - resize.startY);
      setScenesPanelHeight(clampScenesPanelHeight(next, resize.maxHeight));
    };
    const stopResizing = () => {
      scenesResizeRef.current = null;
      setResizingScenesPanel(false);
    };
    const previousCursor = document.body.style.cursor;
    const previousUserSelect = document.body.style.userSelect;
    document.body.style.cursor = 'row-resize';
    document.body.style.userSelect = 'none';
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', stopResizing);
    window.addEventListener('pointercancel', stopResizing);
    return () => {
      document.body.style.cursor = previousCursor;
      document.body.style.userSelect = previousUserSelect;
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('pointerup', stopResizing);
      window.removeEventListener('pointercancel', stopResizing);
    };
  }, [resizingScenesPanel]);

  const beginScenesResize = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const panel = scenesPanelRef.current;
    const startHeight = panel ? panel.getBoundingClientRect().height : scenesPanelHeight;
    scenesResizeRef.current = {
      startY: event.clientY,
      startHeight,
      maxHeight: scenesPanelMaxHeight()
    };
    setResizingScenesPanel(true);
  };

  const handleScenesResizeKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const maxHeight = scenesPanelMaxHeight();
    if (event.key === 'Home') {
      event.preventDefault();
      setScenesPanelHeight(SCENES_PANEL_MIN_HEIGHT);
      return;
    }
    if (event.key === 'End') {
      event.preventDefault();
      setScenesPanelHeight(maxHeight);
      return;
    }
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    const step = (event.key === 'ArrowDown' ? 1 : -1) * (event.shiftKey ? 48 : 16);
    setScenesPanelHeight(previous =>
      clampScenesPanelHeight(previous + step, maxHeight)
    );
  };

  const handleMediaDrop = (e: React.DragEvent, scope: 'global' | 'item' | 'slide', targetSlide?: Slide) => {
    e.preventDefault();
    try {
      const raw = e.dataTransfer.getData('application/livepsalms-media');
      if (!raw || !onApplyBackground) return;
      const asset: MediaAsset = JSON.parse(raw);
      onApplyBackground(asset, scope, targetSlide);
    } catch (err) {}
  };

  // Stage Message state (persisted so Stage Display always receives it even if opened later)
  const [stageMsgInput, setStageMsgInput] = useState('');
  const [stageMsgFlash, setStageMsgFlash] = useState<boolean>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_stage_message_v1');
      if (saved) {
        const parsed = JSON.parse(saved);
        return typeof parsed?.flash === 'boolean' ? parsed.flash : true;
      }
    } catch {}
    return true;
  });
  const [activeStageMsg, setActiveStageMsg] = useState<string | null>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_stage_message_v1');
      if (saved) {
        const parsed = JSON.parse(saved);
        return parsed?.message || null;
      }
    } catch {}
    return null;
  });

  // Nursery / Parent Pager Alert state
  const [pagerCode, setPagerCode] = useState('');
  const [pagerLabel, setPagerLabel] = useState('NURSERY PAGER');
  const [pagerAutoClear, setPagerAutoClear] = useState(true);
  const [activeAlert, setActiveAlert] = useState<AudienceAlert | null>(null);
  const pagerTimerRef = useRef<any>(null);

  // Ambient Worship Synth Pad state (Web Audio API)
  const [activePadKey, setActivePadKey] = useState<string | null>(null);
  const [padVolume, setPadVolume] = useState<number>(0.45);
  const audioCtxRef = useRef<AudioContext | null>(null);
  const masterGainRef = useRef<GainNode | null>(null);
  const padOscsRef = useRef<OscillatorNode[]>([]);

  // Auto-advance timer effect
  useEffect(() => {
    if (!autoAdvanceSec || autoAdvanceSec <= 0 || !activeItem || activeItem.slides.length === 0) return;
    const timer = setInterval(() => {
      const slides = activeItem.slides;
      if (slides.length === 0) return;
      const currentRef = liveSlide || previewSlide || slides[0];
      const idx = slides.findIndex(s => s.id === currentRef?.id);
      const nextIdx = idx >= 0 && idx < slides.length - 1 ? idx + 1 : 0;
      const nextSlide = slides[nextIdx];
      selectSlidePreview(nextSlide);
      onSendSlideLive(nextSlide);
    }, autoAdvanceSec * 1000);
    return () => clearInterval(timer);
  }, [autoAdvanceSec, activeItem, liveSlide, previewSlide]);

  const [audienceShowBroadcast, setAudienceShowBroadcast] = useState<boolean>(() =>
    Boolean(StorageService.getSettings().audienceShowBroadcast)
  );

  useEffect(() => {
    const sync = () => setAudienceShowBroadcast(Boolean(StorageService.getSettings().audienceShowBroadcast));
    window.addEventListener('app-settings-updated', sync);
    window.addEventListener('storage', sync);
    return () => {
      window.removeEventListener('app-settings-updated', sync);
      window.removeEventListener('storage', sync);
    };
  }, []);

  const toggleAudienceShowBroadcast = () => {
    const current = StorageService.getSettings();
    const nextVal = !current.audienceShowBroadcast;
    const next = { ...current, audienceShowBroadcast: nextVal };
    StorageService.saveSettings(next);
    BroadcastService.postMessage({ type: 'APP_SETTINGS_UPDATE', appSettings: next });
    window.dispatchEvent(new CustomEvent('app-settings-updated', { detail: next }));
    setAudienceShowBroadcast(nextVal);
    // One switch for one picture: put the audience on the shared program feed
    // (the same composite the stream encodes) instead of a second render.
    BroadcastService.setMirrorProgram(nextVal);
  };

  // Ambient Worship Synth Pad engine
  const stopWorshipPad = () => {
    try {
      if (masterGainRef.current && audioCtxRef.current) {
        masterGainRef.current.gain.setTargetAtTime(0.0001, audioCtxRef.current.currentTime, 0.35);
      }
      const oldOscs = [...padOscsRef.current];
      padOscsRef.current = [];
      setTimeout(() => {
        oldOscs.forEach(o => {
          try {
            o.stop();
            o.disconnect();
          } catch (e) {}
        });
      }, 450);
    } catch (e) {}
    setActivePadKey(null);
  };

  const playWorshipPad = (keyObj: { key: string; freq: number }) => {
    if (activePadKey === keyObj.key) {
      stopWorshipPad();
      return;
    }

    try {
      // Stop previous oscillators cleanly
      padOscsRef.current.forEach(o => {
        try {
          o.stop();
          o.disconnect();
        } catch (e) {}
      });
      padOscsRef.current = [];

      const AudioCtx = window.AudioContext || (window as any).webkitAudioContext;
      if (!audioCtxRef.current) {
        audioCtxRef.current = new AudioCtx();
      }
      const ctx = audioCtxRef.current;
      if (ctx.state === 'suspended') {
        ctx.resume();
      }

      const masterGain = ctx.createGain();
      masterGain.gain.setValueAtTime(0.001, ctx.currentTime);
      masterGain.gain.setTargetAtTime(padVolume * 0.25, ctx.currentTime, 0.8);
      masterGainRef.current = masterGain;

      // Warm low-pass filter for atmospheric church pad sound
      const filter = ctx.createBiquadFilter();
      filter.type = 'lowpass';
      filter.frequency.setValueAtTime(620, ctx.currentTime);
      filter.Q.setValueAtTime(1.2, ctx.currentTime);

      filter.connect(masterGain);
      masterGain.connect(ctx.destination);

      // Root, Fifth (1.498x), Octave (2x), and detuned shimmer voices
      const ratios = [
        { mult: 0.5, detune: -4, type: 'sine' as OscillatorType },
        { mult: 1.0, detune: -6, type: 'sawtooth' as OscillatorType },
        { mult: 1.0, detune: 6, type: 'triangle' as OscillatorType },
        { mult: 1.4983, detune: -3, type: 'sawtooth' as OscillatorType }, // Perfect 5th
        { mult: 2.0, detune: 5, type: 'sine' as OscillatorType } // Octave
      ];

      const createdOscs: OscillatorNode[] = [];
      ratios.forEach(r => {
        const osc = ctx.createOscillator();
        osc.type = r.type;
        osc.frequency.setValueAtTime(keyObj.freq * r.mult, ctx.currentTime);
        osc.detune.setValueAtTime(r.detune, ctx.currentTime);
        osc.connect(filter);
        osc.start();
        createdOscs.push(osc);
      });

      padOscsRef.current = createdOscs;
      setActivePadKey(keyObj.key);
    } catch (e) {}
  };

  useEffect(() => {
    if (masterGainRef.current && audioCtxRef.current && activePadKey) {
      masterGainRef.current.gain.setTargetAtTime(padVolume * 0.25, audioCtxRef.current.currentTime, 0.15);
    }
  }, [padVolume, activePadKey]);

  // Stage Message handlers
  const handleSendStageMessage = (msgText?: string, flashOverride?: boolean) => {
    const text = (msgText !== undefined ? msgText : stageMsgInput).trim();
    if (!text) return;
    const flash = flashOverride !== undefined ? flashOverride : stageMsgFlash;
    setActiveStageMsg(text);
    setStageMsgInput(text);
    try {
      localStorage.setItem(
        'live_psalms_stage_message_v1',
        JSON.stringify({ message: text, flash })
      );
    } catch {}
    BroadcastService.postMessage({
      type: 'STAGE_MESSAGE_CHANGE',
      stageMessage: text,
      stageMessageFlash: flash
    });
  };

  const handleClearStageMessage = () => {
    setActiveStageMsg(null);
    try {
      localStorage.removeItem('live_psalms_stage_message_v1');
    } catch {}
    BroadcastService.postMessage({
      type: 'STAGE_MESSAGE_CHANGE',
      stageMessage: null,
      stageMessageFlash: false
    });
  };

  // Nursery Pager / Audience Alert handlers
  const handleSendAudienceAlert = () => {
    const code = pagerCode.trim();
    if (!code) return;
    const alertObj: AudienceAlert = {
      code,
      message: pagerLabel.trim() || 'NURSERY PAGER'
    };
    setActiveAlert(alertObj);
    BroadcastService.postMessage({
      type: 'AUDIENCE_ALERT_CHANGE',
      audienceAlert: alertObj
    });
    if (pagerTimerRef.current) clearTimeout(pagerTimerRef.current);
    if (pagerAutoClear) {
      pagerTimerRef.current = setTimeout(() => {
        handleClearAudienceAlert();
      }, 30000);
    }
  };

  const handleClearAudienceAlert = () => {
    if (pagerTimerRef.current) clearTimeout(pagerTimerRef.current);
    setActiveAlert(null);
    BroadcastService.postMessage({
      type: 'AUDIENCE_ALERT_CHANGE',
      audienceAlert: null
    });
  };

  // Reflow Editor Slide Manipulation Handlers
  const updateSlides = (newSlides: Slide[]) => {
    if (!activeItem || !onUpdateItemSlides) return;
    onUpdateItemSlides(activeItem.id, newSlides);
  };

  const handleReflowTextChange = (slideId: string, newContent: string) => {
    if (!activeItem) return;
    const nextSlides = activeItem.slides.map(s => (s.id === slideId ? { ...s, content: newContent } : s));
    updateSlides(nextSlides);
  };

  const handleReflowSectionChange = (slideId: string, newSection: SectionTag) => {
    if (!activeItem) return;
    const nextSlides = activeItem.slides.map(s => (s.id === slideId ? { ...s, sectionLabel: newSection } : s));
    updateSlides(nextSlides);
  };

  const handleSplitSlide = (index: number) => {
    if (!activeItem) return;
    const slide = activeItem.slides[index];
    if (!slide) return;
    const lines = (slide.content || '').split(/\r?\n/);
    const mid = Math.max(1, Math.ceil(lines.length / 2));
    const firstPart = lines.slice(0, mid).join('\n');
    const secondPart = lines.slice(mid).join('\n') || 'New slide line...';

    const updatedFirst: Slide = { ...slide, content: firstPart };
    const newSecond: Slide = {
      ...slide,
      id: `slide-${Date.now()}-${Math.random().toString(36).substring(2, 6)}`,
      content: secondPart
    };
    const nextSlides = [...activeItem.slides];
    nextSlides.splice(index, 1, updatedFirst, newSecond);
    updateSlides(nextSlides);
  };

  const handleMergeWithNext = (index: number) => {
    if (!activeItem || index >= activeItem.slides.length - 1) return;
    const curr = activeItem.slides[index];
    const next = activeItem.slides[index + 1];
    const merged: Slide = {
      ...curr,
      content: [curr.content, next.content].filter(Boolean).join('\n')
    };
    const nextSlides = [...activeItem.slides];
    nextSlides.splice(index, 2, merged);
    updateSlides(nextSlides);
  };

  const handleDuplicateSlide = (index: number) => {
    if (!activeItem) return;
    const curr = activeItem.slides[index];
    const copy: Slide = {
      ...curr,
      id: `slide-${Date.now()}-${Math.random().toString(36).substring(2, 6)}`
    };
    const nextSlides = [...activeItem.slides];
    nextSlides.splice(index + 1, 0, copy);
    updateSlides(nextSlides);
  };

  const handleAddSlideAfter = (index: number) => {
    if (!activeItem) return;
    const refSlide = activeItem.slides[index];
    const added: Slide = {
      id: `slide-${Date.now()}-${Math.random().toString(36).substring(2, 6)}`,
      title: refSlide?.title,
      sectionLabel: refSlide?.sectionLabel || 'Slide',
      content: 'Enter slide lyrics or text...',
      backgroundUrl: refSlide?.backgroundUrl,
      backgroundType: refSlide?.backgroundType
    };
    const nextSlides = [...activeItem.slides];
    nextSlides.splice(index + 1, 0, added);
    updateSlides(nextSlides);
  };

  const handleDeleteSlide = (index: number) => {
    if (!activeItem || activeItem.slides.length <= 1) return;
    const nextSlides = activeItem.slides.filter((_, idx) => idx !== index);
    updateSlides(nextSlides);
  };

  const availableSections: SectionTag[] = Array.from(
    new Set((activeItem?.slides || []).map(s => s.sectionLabel).filter(Boolean) as SectionTag[])
  );

  return (
    <main ref={mainRef} className="flex min-h-0 min-w-0 flex-1 flex-col bg-background">
      {/* Preview and program monitors */}
      <div className="flex shrink-0 items-stretch gap-4 border-b border-border px-4 py-3">
        {/* Preview */}
        <section className="flex min-w-0 flex-1 flex-col">
          <header className="mb-1.5 flex items-baseline justify-between gap-2">
            <span className="state-label text-foreground">Preview</span>
            <span className="min-w-0 truncate text-2xs text-muted-foreground">
              {previewKind === 'scene'
                ? previewScene?.name || 'No scene'
                : previewMedia
                ? previewMedia.name
                : previewSlide?.sectionLabel || previewSlide?.title || 'Nothing selected'}
            </span>
          </header>

          <div
            onDragOver={e => e.preventDefault()}
            onDrop={e => handleMediaDrop(e, 'item')}
            className="relative mx-auto w-full max-w-[calc(26vh*16/9)] overflow-hidden rounded border border-border bg-black"
            style={{ aspectRatio: '16/9', containerType: 'size' }}
            title="Drop a background here to apply it to this item"
          >
            {previewKind === 'scene' ? (
              previewScene ? (
                <SceneCanvas
                  scene={previewScene}
                  slide={previewSlide}
                  theme={previewTheme}
                  sceneRole="preview-scene"
                  mediaList={mediaList}
                  itemVideoBgUrl={activeItem?.videoBackgroundUrl}
                  itemVideoBgType={activeItem?.videoBackgroundType}
                  globalVideoBgUrl={globalVideoBgUrl}
                  globalVideoBgType={globalVideoBgType}
                  countdownText={countdownText}
                  className="absolute inset-0"
                />
              ) : (
                <div className="absolute inset-0 flex items-center justify-center">
                  <span className="text-2xs text-white/30">No scene in preview</span>
                </div>
              )
            ) : previewMedia ? (
              <div
                className="absolute inset-0"
                onDoubleClick={() => onPresentPreviewMedia?.(previewMedia)}
                title={`Double-click to present ${previewMedia.name}`}
              >
                {previewMedia.type === 'video' ? (
                  <video
                    key={previewMedia.id}
                    src={previewMedia.url}
                    className="h-full w-full object-contain"
                    muted
                    loop
                    autoPlay
                    playsInline
                  />
                ) : (
                  <img
                    src={previewMedia.url}
                    alt={previewMedia.name}
                    className="h-full w-full object-contain"
                  />
                )}
                <span className="pointer-events-none absolute bottom-1 left-1 rounded-sm bg-black/70 px-1 text-[10px] leading-4 text-white/80">
                  {previewMedia.type === 'video' ? 'Video · double-click to present' : 'Image · double-click to present'}
                </span>
              </div>
            ) : previewSlide ? (
              <SlideCanvas
                slide={previewSlide}
                theme={previewTheme}
                label="Preview"
                isLive={false}
                dimmed={true}
                itemVideoBgUrl={activeItem?.videoBackgroundUrl}
                itemVideoBgType={activeItem?.videoBackgroundType}
                globalVideoBgUrl={globalVideoBgUrl}
                globalVideoBgType={globalVideoBgType}
              />
            ) : (
              <div className="absolute inset-0 flex items-center justify-center">
                <span className="text-2xs text-white/30">No slide in preview</span>
              </div>
            )}
          </div>

          <footer className="mt-2 flex items-center justify-between gap-2">
            <span className="min-w-0 truncate text-2xs text-muted-foreground">
              {previewKind === 'scene'
                ? previewScene
                  ? `${previewScene.elements.length} elements`
                  : 'Choose a scene in the library'
                : previewMedia
                ? 'Selected media — present it to put it on air'
                : previewSlide?.content?.slice(0, 64) || 'Choose an item in the service'}
            </span>
            <div className="flex shrink-0 items-center gap-1">
              <Button
                size="xs"
                variant="ghost"
                onClick={() => BroadcastService.toggleMultiviewWindow()}
                title="Open or close the multiview on its own display/window"
              >
                <LayoutGrid className="size-3" aria-hidden />
                Multiview
              </Button>
              <div className="flex rounded-sm border border-border bg-background/60 p-0.5">
                <button
                  type="button"
                  onClick={() => {
                    setPreviewKind('slide');
                    onClearPreviewMedia?.();
                  }}
                  className={cn(
                    'h-5 rounded-[2px] px-1.5 text-2xs transition-colors',
                    previewKind === 'slide' ? 'bg-accent text-accent-foreground' : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  Slides
                </button>
                <button
                  type="button"
                  onClick={() => setPreviewKind('scene')}
                  className={cn(
                    'h-5 rounded-[2px] px-1.5 text-2xs transition-colors',
                    previewKind === 'scene' ? 'bg-accent text-accent-foreground' : 'text-muted-foreground hover:text-foreground'
                  )}
                >
                  Scenes
                </button>
              </div>
            {previewKind === 'scene' ? (
              <Button
                size="xs"
                variant="secondary"
                disabled={!previewScene}
                onClick={() => previewScene && sceneLibrary.setActiveScene(previewScene.id)}
              >
                Send to broadcast
              </Button>
            ) : previewMedia ? (
              <Button
                size="xs"
                variant="secondary"
                onClick={() => onPresentPreviewMedia?.(previewMedia)}
              >
                Present
              </Button>
            ) : (
              <Button
                size="xs"
                variant="secondary"
                disabled={!previewSlide}
                onClick={() => previewSlide && onSendSlideLive(previewSlide)}
              >
                Take live
              </Button>
            )}
            </div>
          </footer>
        </section>

        {/* Program */}
        <section className="flex min-w-0 flex-1 flex-col">
          <header className="mb-1.5 flex items-baseline justify-between gap-2">
            <span className="state-label text-foreground">Program</span>
            <span className="min-w-0 truncate text-2xs text-muted-foreground">
              {audienceShowBroadcast
                ? 'Livestream → Audience'
                : liveSlide
                ? null
                : 'Clear'}
            </span>
          </header>

          <div
            onDragOver={e => e.preventDefault()}
            onDrop={e => handleMediaDrop(e, 'global')}
            className="relative mx-auto w-full max-w-[calc(26vh*16/9)] overflow-hidden rounded border border-border bg-black"
            style={{ aspectRatio: '16/9', containerType: 'size' }}
            title="Drop a background here to set the live layer background for every slide"
          >
            {audienceShowBroadcast && liveScene ? (
              <BroadcastCanvasMirror className="absolute inset-0 h-full w-full bg-black object-contain" />
            ) : liveSlide ? (
              <SlideCanvas
                slide={liveSlide}
                theme={liveTheme}
                label="Program"
                isLive={true}
                audienceViewMode={audienceViewMode}
                dimmed={false}
                itemVideoBgUrl={activeItem?.videoBackgroundUrl}
                itemVideoBgType={activeItem?.videoBackgroundType}
                globalVideoBgUrl={globalVideoBgUrl}
                globalVideoBgType={globalVideoBgType}
                transitionName={audienceShowBroadcast ? undefined : 'lp-program'}
              />
            ) : (
              <div className="absolute inset-0 flex flex-col items-center justify-center gap-1">
                <span className="state-label text-white/25">Clear</span>
                <span className="text-2xs text-white/20">Nothing is being projected</span>
              </div>
            )}

            {activeAlert && (
              <div className="absolute right-2 top-2 z-30">
                <Badge variant="warning">{activeAlert.code}</Badge>
              </div>
            )}

            {activeStageMsg && (
              <div
                className={cn(
                  'absolute inset-x-2 top-2 z-30 flex items-center justify-between gap-2 rounded border px-2 py-1 text-2xs font-semibold shadow-lg',
                  stageMsgFlash
                    ? 'animate-pulse border-amber-400 bg-amber-500/95 text-black'
                    : 'border-amber-500/50 bg-black/85 text-amber-300'
                )}
                title="Active Stage Display message (visible on Stage Display)"
              >
                <span className="truncate">STAGE: {activeStageMsg}</span>
                <button
                  type="button"
                  onClick={handleClearStageMessage}
                  className="shrink-0 rounded px-1 opacity-75 hover:opacity-100"
                  title="Clear stage message"
                >
                  ×
                </button>
              </div>
            )}

            {(audienceShowBroadcast ? showBroadcastTicker : showProgramTicker) && activeLowerThirdText && (
              <div className="absolute inset-x-0 bottom-0 z-30 flex items-center gap-2 border-t border-white/10 bg-black/85 px-2 py-1">
                <div
                  className="animate-crawl-line whitespace-nowrap text-2xs font-medium text-white"
                  style={{
                    animationDuration:
                      (activeLowerThirdText as any)?.speed === 'slow'
                        ? '32s'
                        : (activeLowerThirdText as any)?.speed === 'fast'
                        ? '13s'
                        : '22s'
                  }}
                >
                  {activeLowerThirdText.content}{' '}
                </div>
                <button
                  onClick={onClearLowerThirdAnnouncement}
                  className="ml-auto shrink-0 rounded-sm px-1 text-2xs text-white/60 transition-colors hover:text-white"
                  title="Stop the ticker"
                >
                  Stop
                </button>
              </div>
            )}
          </div>

          <footer className="mt-2 flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">
              <button
                type="button"
                onClick={toggleAudienceShowBroadcast}
                aria-pressed={audienceShowBroadcast}
                className={cn(
                  'inline-flex h-6 items-center gap-1.5 rounded-sm border px-2 text-2xs font-medium transition-colors',
                  audienceShowBroadcast
                    ? 'border-live/60 bg-live/15 text-live hover:bg-live/25'
                    : 'border-border bg-background/60 text-muted-foreground hover:bg-accent hover:text-foreground'
                )}
                title="Display what is going to the livestream on the Audience screen (without affecting projector slides)"
              >
                <span
                  className={cn(
                    'h-1.5 w-1.5 rounded-full',
                    audienceShowBroadcast ? 'animate-pulse bg-live' : 'bg-muted-foreground/50'
                  )}
                  aria-hidden
                />
                Livestream on Audience
              </button>
              {liveSlide && onClearLiveSlide && (
                <LayerChip onClick={onClearLiveSlide} label="Clear slide" />
              )}
              {activeLowerThirdText && (
                <LayerChip onClick={onClearLowerThirdAnnouncement} label="Stop ticker" />
              )}
              {activeStageMsg && <LayerChip onClick={handleClearStageMessage} label="Clear stage message" />}
              {activeAlert && <LayerChip onClick={handleClearAudienceAlert} label={`Dismiss ${activeAlert.code}`} />}
              {activePadKey && <LayerChip onClick={stopWorshipPad} label={`Stop pad ${activePadKey}`} />}
            </div>
          </footer>
        </section>

        <BroadcastMonitor
          liveSlide={liveSlide}
          theme={liveTheme}
          audienceViewMode={audienceViewMode}
          itemVideoBgUrl={activeItem?.videoBackgroundUrl}
          itemVideoBgType={activeItem?.videoBackgroundType}
          globalVideoBgUrl={globalVideoBgUrl}
          globalVideoBgType={globalVideoBgType}
          activeAlert={activeAlert}
          lowerThird={showBroadcastTicker ? activeLowerThirdText : null}
          countdownSeconds={countdownSeconds}
          countdownText={countdownText}
          mediaList={mediaList}
          onOpenStreamSettings={onOpenStreamSettings}
        />
      </div>

      {/* Operator toolbar */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-1.5">
        <div className="flex items-center gap-0.5">
          {[
            { id: 'scenes', label: 'Scenes', active: false },
            { id: 'bgs', label: 'Backgrounds', active: Boolean(globalVideoBgUrl || activeItem?.videoBackgroundUrl) },
            { id: 'stage-msg', label: 'Stage message', active: Boolean(activeStageMsg) },
            { id: 'pager', label: 'Pager', active: Boolean(activeAlert) },
            { id: 'pads', label: 'Pads', active: Boolean(activePadKey) }
          ].map(tab => (
            <button
              key={tab.id}
              type="button"
              onClick={() => setActiveDockTab(prev => (prev === tab.id ? 'none' : (tab.id as typeof prev)))}
              className={cn(
                'flex h-7 items-center gap-1.5 rounded-md px-2 text-2xs font-medium transition-colors',
                activeDockTab === tab.id
                  ? 'bg-accent text-accent-foreground'
                  : 'text-muted-foreground hover:bg-accent/50 hover:text-foreground'
              )}
            >
              {tab.label}
              {tab.active && <span className="h-1 w-1 rounded-full bg-foreground/60" aria-hidden />}
            </button>
          ))}
        </div>

        <div className="flex items-center gap-2">
          <label className="flex items-center gap-1.5">
            <span className="field-label">Auto-advance</span>
            <Select value={String(autoAdvanceSec)} onValueChange={value => setAutoAdvanceSec(Number(value))}>
              <SelectTrigger className="h-7 w-[76px] text-2xs" aria-label="Auto-advance interval">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="0">Off</SelectItem>
                <SelectItem value="5">5 s</SelectItem>
                <SelectItem value="8">8 s</SelectItem>
                <SelectItem value="10">10 s</SelectItem>
                <SelectItem value="15">15 s</SelectItem>
                <SelectItem value="30">30 s</SelectItem>
              </SelectContent>
            </Select>
          </label>

          <div className="flex rounded-md border border-border bg-background/60 p-0.5">
            {[
              { id: 'grid', label: 'Slides' },
              { id: 'list', label: 'List' },
              { id: 'reflow', label: 'Reflow' }
            ].map(mode => (
              <button
                key={mode.id}
                type="button"
                onClick={() => setViewMode(mode.id as 'grid' | 'list' | 'reflow')}
                className={cn(
                  'h-6 rounded-sm px-2 text-2xs font-medium transition-colors',
                  viewMode === mode.id
                    ? 'bg-accent text-accent-foreground'
                    : 'text-muted-foreground hover:text-foreground'
                )}
              >
                {mode.label}
              </button>
            ))}
          </div>

          {onOpenInspector && (
            <Button size="xs" variant="secondary" onClick={onOpenInspector}>
              Slide settings
            </Button>
          )}
        </div>
      </div>

      {/* Operator drawers */}
      {activeDockTab === 'scenes' && (
        <div
          ref={scenesPanelRef}
          id="scenes-operator-panel"
          className="flex shrink-0 flex-col overflow-hidden bg-card/60"
          style={{ height: scenesPanelHeight }}
          data-testid="scenes-panel"
        >
          <div className="min-h-0 flex-1 overflow-hidden px-3 pb-1 pt-2">
            <ScenePanel
              className="h-full"
              slide={liveSlide}
              theme={liveTheme}
              mediaList={mediaList}
              countdownText={countdownText}
              onPreviewScene={() => setPreviewKind('scene')}
            />
          </div>
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label="Resize scenes panel"
            aria-controls="scenes-operator-panel"
            aria-valuenow={Math.round(scenesPanelHeight)}
            aria-valuemin={SCENES_PANEL_MIN_HEIGHT}
            aria-valuemax={SCENES_PANEL_MAX_HEIGHT}
            tabIndex={0}
            title="Drag to resize the Scenes panel. Double-click to reset."
            data-testid="scenes-panel-resize-handle"
            onPointerDown={beginScenesResize}
            onDoubleClick={() =>
              setScenesPanelHeight(
                clampScenesPanelHeight(SCENES_PANEL_DEFAULT_HEIGHT, scenesPanelMaxHeight())
              )
            }
            onKeyDown={handleScenesResizeKeyDown}
            className={cn(
              'group relative flex h-3 shrink-0 touch-none select-none items-center justify-center border-y border-border bg-background/50 transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring',
              resizingScenesPanel && 'bg-accent'
            )}
          >
            <span
              className={cn(
                'h-0.5 w-10 rounded-full bg-border transition-colors group-hover:bg-foreground/50',
                resizingScenesPanel && 'bg-foreground/60'
              )}
              aria-hidden
            />
          </div>
        </div>
      )}

      {activeDockTab === 'bgs' && (
        <div className="shrink-0 space-y-2 border-b border-border bg-card/60 px-3 py-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span className="field-label">Apply to</span>
              <div className="flex rounded-md border border-border bg-background/60 p-0.5">
                {(
                  [
                    { id: 'global', label: 'Every slide' },
                    { id: 'item', label: 'This item' },
                    { id: 'slide', label: 'Selected slide' }
                  ] as const
                ).map(scope => (
                  <button
                    key={scope.id}
                    type="button"
                    onClick={() => setQuickBgScope(scope.id)}
                    className={cn(
                      'h-6 rounded-sm px-2 text-2xs font-medium transition-colors',
                      quickBgScope === scope.id
                        ? 'bg-accent text-accent-foreground'
                        : 'text-muted-foreground hover:text-foreground'
                    )}
                  >
                    {scope.label}
                  </button>
                ))}
              </div>
            </div>
            {onClearBackground && (
              <Button size="xs" variant="ghost" className="text-muted-foreground hover:text-destructive" onClick={onClearBackground}>
                Clear background
              </Button>
            )}
          </div>

          <div className="flex items-center gap-2 overflow-x-auto pb-1">
            {mediaList
              .filter(m => m.type !== 'logo')
              .map(m => {
                const isCurrentBg =
                  globalVideoBgUrl === m.url ||
                  activeItem?.videoBackgroundUrl === m.url ||
                  previewSlide?.backgroundUrl === m.url;
                return (
                  <button
                    key={m.id}
                    type="button"
                    draggable
                    onDragStart={e => {
                      e.dataTransfer.setData('application/livepsalms-media', JSON.stringify(m));
                    }}
                    onClick={() => onApplyBackground && onApplyBackground(m, quickBgScope)}
                    className={cn(
                      'group relative h-16 w-28 shrink-0 overflow-hidden rounded-sm border transition-colors',
                      isCurrentBg ? 'border-foreground/60 ring-1 ring-foreground/20' : 'border-border hover:border-ring/60'
                    )}
                    title={`Apply "${m.name}" or drag it onto a slide`}
                  >
                    {m.type === 'video' ? (
                      <video
                        src={m.url}
                        muted
                        loop
                        playsInline
                        onMouseEnter={e => e.currentTarget.play().catch(() => {})}
                        onMouseLeave={e => {
                          e.currentTarget.pause();
                          e.currentTarget.currentTime = 0;
                        }}
                        className="h-full w-full object-cover"
                      />
                    ) : (
                      <img src={m.url} alt={m.name} className="h-full w-full object-cover" />
                    )}
                    <span className="absolute inset-x-0 bottom-0 flex items-center justify-between gap-1 bg-black/70 px-1 py-0.5">
                      <span className="truncate text-[10px] text-white/85">{m.name}</span>
                      <span className="shrink-0 text-[10px] text-white/50">{m.type === 'video' ? 'Motion' : 'Still'}</span>
                    </span>
                  </button>
                );
              })}
          </div>
        </div>
      )}

      {activeDockTab === 'stage-msg' && (
        <div className="shrink-0 space-y-2 border-b border-border bg-card/60 px-3 py-2">
          <div className="flex items-center gap-2">
            <Input
              value={stageMsgInput}
              onChange={e => setStageMsgInput(e.target.value)}
              onKeyDown={e => e.key === 'Enter' && handleSendStageMessage()}
              placeholder="Message for the stage display only"
              className="h-8 flex-1"
              aria-label="Stage message"
            />
            <label className="flex shrink-0 items-center gap-1.5 text-2xs text-muted-foreground">
              <input
                type="checkbox"
                checked={stageMsgFlash}
                onChange={e => {
                  const nextFlash = e.target.checked;
                  setStageMsgFlash(nextFlash);
                  if (activeStageMsg) {
                    handleSendStageMessage(activeStageMsg, nextFlash);
                  }
                }}
                className="accent-foreground"
              />
              Flash
            </label>
            <Button size="xs" onClick={() => handleSendStageMessage()}>
              Send
            </Button>
            {activeStageMsg && (
              <Button size="xs" variant="ghost" className="text-muted-foreground hover:text-destructive" onClick={handleClearStageMessage}>
                Clear
              </Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <span className="field-label mr-1">Presets</span>
            {[
              'Wrap up in 2 minutes',
              'Time is up, please conclude',
              'Worship team come to stage',
              'Check microphone',
              'Pastor coming up next'
            ].map(preset => (
              <button
                key={preset}
                type="button"
                onClick={() => handleSendStageMessage(preset)}
                className="h-6 rounded-sm border border-border px-1.5 text-2xs text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground"
              >
                {preset}
              </button>
            ))}
          </div>
        </div>
      )}

      {activeDockTab === 'pager' && (
        <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border bg-card/60 px-3 py-2">
          <Input
            value={pagerLabel}
            onChange={e => setPagerLabel(e.target.value)}
            placeholder="Header"
            className="h-8 w-36"
            aria-label="Alert header"
          />
          <Input
            value={pagerCode}
            onChange={e => setPagerCode(e.target.value)}
            onKeyDown={e => e.key === 'Enter' && handleSendAudienceAlert()}
            placeholder="Pager number or plate"
            className="h-8 min-w-[160px] flex-1"
            aria-label="Pager number or plate"
          />
          <label className="flex shrink-0 items-center gap-1.5 text-2xs text-muted-foreground">
            <input
              type="checkbox"
              checked={pagerAutoClear}
              onChange={e => setPagerAutoClear(e.target.checked)}
              className="accent-foreground"
            />
            Hide after 30 seconds
          </label>
          <Button size="xs" variant="live" onClick={handleSendAudienceAlert}>
            Show alert
          </Button>
          {activeAlert && (
            <Button size="xs" variant="ghost" className="text-muted-foreground hover:text-destructive" onClick={handleClearAudienceAlert}>
              Clear
            </Button>
          )}
        </div>
      )}

      {activeDockTab === 'pads' && (
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-border bg-card/60 px-3 py-2">
          <div className="flex items-center gap-1">
            <span className="field-label mr-1">Key</span>
            {PAD_KEYS.map(k => (
              <button
                key={k.key}
                type="button"
                onClick={() => playWorshipPad(k)}
                className={cn(
                  'h-7 w-8 rounded-sm border text-2xs font-medium transition-colors',
                  activePadKey === k.key
                    ? 'border-foreground/50 bg-foreground text-background'
                    : 'border-border text-muted-foreground hover:bg-accent hover:text-foreground'
                )}
              >
                {k.key}
              </button>
            ))}
          </div>
          <div className="flex items-center gap-2">
            <span className="field-label">Volume</span>
            <input
              type="range"
              min={0.05}
              max={1}
              step={0.05}
              value={padVolume}
              onChange={e => setPadVolume(Number(e.target.value))}
              aria-label="Pad volume"
              className="h-1 w-24 cursor-pointer accent-foreground"
            />
            {activePadKey && (
              <Button size="xs" variant="ghost" className="text-muted-foreground hover:text-destructive" onClick={stopWorshipPad}>
                Fade out
              </Button>
            )}
          </div>
        </div>
      )}

      {/* Section jump bar */}
      {availableSections.length > 0 && (
        <div className="flex shrink-0 items-center gap-2 overflow-x-auto border-b border-border px-4 py-1.5">
          <span className="field-label shrink-0">Sections</span>
          <div className="flex items-center gap-0.5">
            {availableSections.map(sec => (
              <button
                key={sec}
                type="button"
                onClick={() => onJumpSection(sec)}
                className="h-6 shrink-0 rounded-sm px-2 text-2xs font-medium text-muted-foreground transition-colors hover:bg-accent/60 hover:text-foreground"
              >
                {sec}
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Slide area: grid, outline or reflow editor */}
      <div ref={slideGridContainerRef} className="min-h-0 flex-1 overflow-y-auto bg-background px-4 py-3">
        {activeItem ? (
          <div>
            <div className="mb-3 flex items-baseline justify-between gap-3">
              <div className="flex min-w-0 items-baseline gap-2">
                <h2 className="truncate text-xs font-medium text-foreground">{activeItem.title}</h2>
                <span className="text-2xs text-muted-foreground">
                  {activeItem.slides.length} {activeItem.slides.length === 1 ? 'slide' : 'slides'} ·{' '}
                  {activeItem.type === 'presentation' ? 'Presentation' : activeItem.type}
                </span>
                {activeItem.type === 'presentation' && activeItem.presentationId && onEditActivePresentation && (
                  <Button
                    size="xs"
                    variant="ghost"
                    className="h-6 gap-1 px-1.5 text-2xs"
                    title="Edit this presentation in the Presentation Editor"
                    onClick={() => onEditActivePresentation(activeItem.presentationId!)}
                  >
                    <Pencil className="h-3 w-3" /> Edit
                  </Button>
                )}
              </div>
              <span className="hidden shrink-0 text-2xs text-muted-foreground sm:inline">
                {viewMode === 'reflow' ? 'Edit text inline, split or merge slides' : 'Click to preview, double-click to take live'}
              </span>
            </div>

            {/* Grid */}
            {viewMode === 'grid' && (
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4">
                {activeItem.slides.map((slide, sIdx) => {
                  const isPreviewed = previewSlide?.id === slide.id;
                  const isLive = liveSlide?.id === slide.id;
                  const canTranslate =
                    (activeItem.type === 'bible' || slide.sectionLabel === 'Scripture') &&
                    Boolean(targetParallelVersionId) &&
                    Boolean(onTranslateActiveBible);
                  const cardBackground = resolveEffectiveBackground({
                    slide,
                    theme: previewTheme,
                    item: activeItem.videoBackgroundUrl
                      ? { url: activeItem.videoBackgroundUrl, type: activeItem.videoBackgroundType }
                      : null,
                    global: globalVideoBgUrl
                      ? { url: globalVideoBgUrl, type: globalVideoBgType }
                      : null
                  });
                  const cardBackgroundBlur = themeBackgroundBlur(previewTheme, cardBackground);
                  const cardBackgroundStyle = cardBackgroundBlur > 0
                    ? { filter: `blur(${cardBackgroundBlur}px)`, transform: 'scale(1.04)' }
                    : undefined;

                  return (
                    <div
                      key={slide.id}
                      data-slide-id={slide.id}
                      onClick={() => selectSlidePreview(slide)}
                      onDoubleClick={() => onSendSlideLive(slide)}
                      onDragOver={e => e.preventDefault()}
                      onDrop={e => handleMediaDrop(e, 'slide', slide)}
                      className={cn(
                        'group relative cursor-pointer overflow-hidden rounded border bg-black transition-colors',
                        isLive
                          ? 'border-live ring-1 ring-live/40'
                          : isPreviewed
                          ? 'border-preview ring-1 ring-preview/30'
                          : 'border-border hover:border-ring/60'
                      )}
                      style={{
                        aspectRatio: slide.presentation
                          ? `${slide.presentation.width} / ${slide.presentation.height}`
                          : '16/9',
                        containerType: 'size'
                      }}
                    >
                      <div className="absolute inset-0 bg-[#0b0b0c]" />

                      {slide.presentation ? (
                        <PresentationLiveView
                          payload={slide.presentation}
                          mediaList={mediaList}
                          videoMode="poster"
                          className="absolute inset-0"
                        />
                      ) : (
                        <>
                          {cardBackground &&
                            (cardBackground.isVideo ? (
                              <video
                                src={cardBackground.url}
                                autoPlay
                                loop
                                muted
                                playsInline
                                style={cardBackgroundStyle}
                                className={cn(
                                  'pointer-events-none absolute inset-0 h-full w-full',
                                  cardBackground.isPureMedia
                                    ? 'object-contain opacity-95'
                                    : 'object-cover opacity-60'
                                )}
                              />
                            ) : (
                              <img
                                src={cardBackground.url}
                                alt=""
                                style={cardBackgroundStyle}
                                className={cn(
                                  'pointer-events-none absolute inset-0 h-full w-full',
                                  cardBackground.isPureMedia
                                    ? 'object-contain opacity-95'
                                    : 'object-cover opacity-60'
                                )}
                              />
                            ))}

                          <div className="absolute inset-0 z-10 flex items-center justify-center p-3 text-center">
                            <div
                              className="whitespace-pre-line font-semibold leading-tight text-white drop-shadow"
                              style={{
                                ...getFlexibleFontSize(slide.content, 11),
                                ...(previewTheme.lineHeight != null
                                  ? { lineHeight: previewTheme.lineHeight }
                                  : {}),
                                color: previewTheme.textColor || '#ffffff',
                                fontFamily: previewTheme.fontFamily,
                                fontStyle: previewTheme.italic ? 'italic' : 'normal'
                              }}
                            >
                              {slide.content}
                            </div>
                          </div>
                        </>
                      )}

                      <div className="absolute inset-x-0 top-0 z-20 flex items-start justify-between gap-1 p-1.5">
                        <span className="tabular text-2xs text-white/60">{sIdx + 1}</span>
                        {slide.sectionLabel && (
                          <span className="rounded-sm bg-black/60 px-1 text-2xs text-white/70">{slide.sectionLabel}</span>
                        )}
                      </div>

                      {(isLive || isPreviewed) && (
                        <span
                          className={cn(
                            'absolute bottom-1.5 left-1.5 z-20 rounded-sm px-1.5 py-0.5 text-2xs font-medium',
                            isLive ? 'bg-live text-live-foreground' : 'bg-preview text-preview-foreground'
                          )}
                        >
                          {isLive ? 'Live' : 'Preview'}
                        </span>
                      )}

                      {!isLive && (
                        <div className="absolute inset-x-0 bottom-0 z-30 flex items-center justify-end gap-1 bg-gradient-to-t from-black/80 to-transparent p-1.5 opacity-0 transition-opacity group-hover:opacity-100">
                          {canTranslate && (
                            <button
                              type="button"
                              onClick={e => {
                                e.stopPropagation();
                                onTranslateActiveBible?.(undefined, slide);
                              }}
                              className="rounded-sm bg-white/10 px-1.5 py-0.5 text-2xs text-white transition-colors hover:bg-white/20"
                            >
                              Translate
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={e => {
                              e.stopPropagation();
                              onTriggerLowerThirdAnnouncement(slide);
                            }}
                            className="rounded-sm bg-white/10 px-1.5 py-0.5 text-2xs text-white transition-colors hover:bg-white/20"
                          >
                            Ticker
                          </button>
                          <button
                            type="button"
                            onClick={e => {
                              e.stopPropagation();
                              onSendSlideLive(slide);
                            }}
                            className="rounded-sm bg-white px-1.5 py-0.5 text-2xs font-medium text-black transition-colors hover:bg-white/90"
                          >
                            Take live
                          </button>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}

            {/* Outline */}
            {viewMode === 'list' && (
              <div className="overflow-hidden rounded-md border border-border">
                {activeItem.slides.map((slide, sIdx) => {
                  const isPreviewed = previewSlide?.id === slide.id;
                  const isLive = liveSlide?.id === slide.id;
                  const canTranslate =
                    (activeItem.type === 'bible' || slide.sectionLabel === 'Scripture') &&
                    Boolean(targetParallelVersionId) &&
                    Boolean(onTranslateActiveBible);

                  return (
                    <div
                      key={slide.id}
                      data-slide-id={slide.id}
                      onClick={() => selectSlidePreview(slide)}
                      onDoubleClick={() => onSendSlideLive(slide)}
                      className={cn(
                        'group flex cursor-pointer items-center gap-3 border-b border-border/70 px-3 py-2 transition-colors last:border-b-0',
                        isLive ? 'bg-live/10' : isPreviewed ? 'bg-accent' : 'hover:bg-accent/50'
                      )}
                    >
                      <span className="tabular w-6 shrink-0 text-2xs text-muted-foreground">{sIdx + 1}</span>
                      {slide.sectionLabel && (
                        <span className="w-20 shrink-0 truncate text-2xs text-muted-foreground">{slide.sectionLabel}</span>
                      )}
                      <span className="min-w-0 flex-1 truncate text-xs text-foreground">
                        {slide.presentation
                          ? slide.title || `Slide ${sIdx + 1}`
                          : (slide.content || '').replace(/\r?\n/g, ' / ')}
                      </span>
                      {isLive && <span className="state-label shrink-0 text-live">Live</span>}
                      <div className="flex shrink-0 items-center gap-1">
                        {canTranslate && (
                          <Button
                            size="xs"
                            variant="ghost"
                            className="opacity-0 transition-opacity group-hover:opacity-100"
                            onClick={e => {
                              e.stopPropagation();
                              onTranslateActiveBible?.(undefined, slide);
                            }}
                          >
                            Translate
                          </Button>
                        )}
                        <Button
                          size="xs"
                          variant="ghost"
                          className="opacity-0 transition-opacity group-hover:opacity-100"
                          onClick={e => {
                            e.stopPropagation();
                            onTriggerLowerThirdAnnouncement(slide);
                          }}
                        >
                          Ticker
                        </Button>
                        <Button
                          size="xs"
                          variant={isLive ? 'secondary' : 'ghost'}
                          onClick={e => {
                            e.stopPropagation();
                            onSendSlideLive(slide);
                          }}
                        >
                          {isLive ? 'On air' : 'Take live'}
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            {/* Reflow editor */}
            {viewMode === 'reflow' && (
              <div className="space-y-3">
                {activeItem.slides.map((slide, sIdx) => {
                  const isLive = liveSlide?.id === slide.id;

                  return (
                    <div
                      key={slide.id}
                      className={cn(
                        'rounded-md border bg-card p-3',
                        isLive ? 'border-live/60' : 'border-border'
                      )}
                    >
                      <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <span className="tabular text-2xs text-muted-foreground">{sIdx + 1}</span>
                          <select
                            value={slide.sectionLabel || 'Slide'}
                            onChange={e => handleReflowSectionChange(slide.id, e.target.value as SectionTag)}
                            aria-label={`Section for slide ${sIdx + 1}`}
                            className="h-6 rounded-sm border border-input bg-background/60 px-1.5 text-2xs text-foreground outline-none focus:border-ring"
                          >
                            {SECTION_TAGS.map(t => (
                              <option key={t} value={t}>
                                {t}
                              </option>
                            ))}
                          </select>
                        </div>

                        <div className="flex items-center gap-1">
                          {!slide.presentation && (
                            <>
                              <Button size="xs" variant="ghost" onClick={() => handleSplitSlide(sIdx)}>
                                Split
                              </Button>
                              {sIdx < activeItem.slides.length - 1 && (
                                <Button size="xs" variant="ghost" onClick={() => handleMergeWithNext(sIdx)}>
                                  Merge
                                </Button>
                              )}
                              <Button size="xs" variant="ghost" onClick={() => handleDuplicateSlide(sIdx)}>
                                Duplicate
                              </Button>
                              <Button size="xs" variant="ghost" onClick={() => handleAddSlideAfter(sIdx)}>
                                Add
                              </Button>
                              {activeItem.slides.length > 1 && (
                                <Button
                                  size="xs"
                                  variant="ghost"
                                  className="text-muted-foreground hover:text-destructive"
                                  onClick={() => handleDeleteSlide(sIdx)}
                                >
                                  Delete
                                </Button>
                              )}
                            </>
                          )}
                          <Button size="xs" variant={isLive ? 'secondary' : 'default'} onClick={() => onSendSlideLive(slide)}>
                            {isLive ? 'On air' : 'Take live'}
                          </Button>
                        </div>
                      </div>

                      {slide.presentation ? (
                        <div className="space-y-1.5">
                          <div
                            className="relative w-full overflow-hidden rounded-md border border-border bg-black"
                            style={{
                              aspectRatio: `${slide.presentation.width} / ${slide.presentation.height}`
                            }}
                          >
                            <PresentationLiveView
                              payload={slide.presentation}
                              mediaList={mediaList}
                              videoMode="poster"
                              className="absolute inset-0"
                            />
                          </div>
                          <p className="text-2xs text-muted-foreground">
                            Designed slide — open the Presentation Editor to change its content.
                          </p>
                        </div>
                      ) : (
                        <textarea
                          rows={3}
                          value={slide.content}
                          onChange={e => handleReflowTextChange(slide.id, e.target.value)}
                          className="w-full resize-y rounded-md border border-input bg-background/60 p-2.5 text-xs leading-relaxed text-foreground outline-none focus:border-ring"
                        />
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : (
          <EmptyState
            title="No item selected"
            description="Choose a song, passage or slide in the service to see its slides here."
            className="h-56"
          />
        )}
      </div>

    </main>
  );
};
