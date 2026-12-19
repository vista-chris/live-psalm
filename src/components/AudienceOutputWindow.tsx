import React, { useState, useEffect, useRef } from 'react';
import { Slide, Theme, EmergencyState, TransitionSettings, AudienceAlert, AudienceViewMode, TickerTarget } from '../types/presentation';
import { BroadcastService, BroadcastPayload } from '../services/broadcast';
import { runViewTransition, supportsViewTransitions } from '../services/transitions';
import { StorageService } from '../services/storage';
import { normaliseTickerTargets, tickerTargetsFromSettings } from '../services/tickerTargets';
import { resolveThemeForSlide } from '../services/themeScope';
import { resolveEffectiveBackground, themeBackgroundBlur } from '../services/slideBackground';
import { Flame, Megaphone, Bell } from 'lucide-react';
import { SlideTextBands } from './SlideTextBands';
import { useAutoFitFontSize } from '../utils/useAutoFitFontSize';
import { FullscreenVideoPlayer } from './FullscreenVideoPlayer';
import { ProgramFeedView } from './ProgramFeedView';
import { AudienceCameraLayer } from './AudienceCameraLayer';
import { PresentationLiveView } from '../presentation/PresentationSlideView';
function isVideoUrl(url?: string | null, bgType?: Slide['backgroundType']): boolean {
  if (!url) return false;
  if (bgType === 'video') return true;
  // Uploaded images are blob: URLs with no extension; the slide already says
  // it is an image, so do not fall through to the video heuristic.
  if (bgType === 'image') return false;
  const lower = url.toLowerCase();
  return (
    lower.endsWith('.mp4') ||
    lower.endsWith('.webm') ||
    lower.endsWith('.mov') ||
    lower.endsWith('.mkv') ||
    lower.endsWith('.m4v') ||
    lower.startsWith('data:video') ||
    lower.startsWith('blob:')
  );
}

/** Play a video element reliably across popup/secondary windows even without prior user gesture in that window */
function safePlayVideo(vid: HTMLVideoElement | null) {
  if (!vid) return;
  const p = vid.play();
  if (p !== undefined) {
    p.catch(() => {
      // Browser blocked unmuted autoplay in secondary window — mute and play immediately so video always renders
      vid.muted = true;
      vid.play().catch(() => {});
    });
  }
}

export const AudienceOutputWindow: React.FC = () => {
  const [liveSlide, setLiveSlide] = useState<Slide | null>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_live_slide_v1');
      return saved ? JSON.parse(saved) : null;
    } catch (e) {
      return null;
    }
  });
  const [audienceAlert, setAudienceAlert] = useState<AudienceAlert | null>(null);
  const [lowerThirdAnnouncement, setLowerThirdAnnouncement] = useState<{ title?: string; subtitle?: string; content?: string; speed?: 'slow' | 'normal' | 'fast' } | null>(() => {
    try {
      const raw = localStorage.getItem('live_psalms_active_ticker_v1');
      return raw ? JSON.parse(raw) : null;
    } catch (e) {
      return null;
    }
  });
  const [tickerTargets, setTickerTargets] = useState<TickerTarget[]>(() =>
    tickerTargetsFromSettings(StorageService.getSettings())
  );
  const [theme, setTheme] = useState<Theme>(() => {
    try {
      const saved = StorageService.getSavedData();
      let savedSlide: Slide | null = null;
      try {
        const raw = localStorage.getItem('live_psalms_live_slide_v1');
        savedSlide = raw ? JSON.parse(raw) : null;
      } catch {}
      return resolveThemeForSlide(
        saved.themes,
        {
          activeThemeId: saved.activeThemeId,
          themeSlideOverrides: saved.themeSlideOverrides
        },
        savedSlide
      );
    } catch {}
    return {
      id: 'default',
      name: 'Modern Worship',
      fontFamily: 'Inter',
      fontSize: 120,
      fontWeight: '800',
      textColor: '#ffffff',
      align: 'center',
      scrimOpacity: 0.5,
      blurAmount: 0,
      shadowColor: 'rgba(0,0,0,0.9)',
      lowerThirdStyle: false,
      accentColor: '#6366f1',
      backgroundUrl: 'https://images.unsplash.com/photo-1519681393784-d120267933ba?auto=format&fit=crop&w=1920&q=80'
    };
  });
  const [emergency, setEmergency] = useState<EmergencyState>({
    isBlack: false,
    isClear: false,
    isLogo: false,
    isFreeze: false,
    isStopMedia: false
  });
  const [transition, setTransition] = useState<TransitionSettings>({
    type: 'fade',
    durationMs: 400
  });
  const [audienceViewMode, setAudienceViewMode] = useState<AudienceViewMode>(() => {
    return StorageService.getSettings().audienceViewMode || 'near';
  });
  const [audienceMinFontSize, setAudienceMinFontSize] = useState<number>(() => {
    return Math.max(100, StorageService.getSettings().audienceMinFontSize ?? 100);
  });
  const [audienceShowBroadcast, setAudienceShowBroadcast] = useState<boolean>(
    () => Boolean(StorageService.getSettings().audienceShowBroadcast)
  );

  // "Livestream on Audience" no longer renders a second composite here: the
  // program feed (feed=1) replaces this whole window when it is on, so the
  // audience sees exactly what the stream encodes.

  // ── Fullscreen video state ──
  // fullscreenVideoUrl is set when a pure-video slide goes live (no text)
  const [fullscreenVideoUrl, setFullscreenVideoUrl] = useState<string | null>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_live_slide_v1');
      if (saved) {
        const s: Slide = JSON.parse(saved);
        if (s && isVideoUrl(s.backgroundUrl, s.backgroundType) && !s.content) {
          return s.backgroundUrl || null;
        }
      }
    } catch (e) {}
    return null;
  });
  // Playing state controlled by MEDIA_CMD_* broadcasts from management
  const [isVideoPlaying, setIsVideoPlaying] = useState<boolean>(() => !!fullscreenVideoUrl);
  const videoRef = useRef<HTMLVideoElement>(null);
  const bgVideoRef = useRef<HTMLVideoElement>(null);
  const bannerContainerRef = useRef<HTMLDivElement>(null);
  const bannerTextRef = useRef<HTMLDivElement>(null);

  // Global and item-level looping video backgrounds
  const [globalVideoBgUrl, setGlobalVideoBgUrl] = useState<string | null>(() => {
    try {
      return localStorage.getItem('live_psalms_global_video_bg_v1') || null;
    } catch (e) {
      return null;
    }
  });
  const [globalVideoBgType, setGlobalVideoBgType] = useState<'image' | 'video' | null>(() => {
    try {
      const stored = localStorage.getItem('live_psalms_global_video_bg_type_v1');
      if (stored === 'image' || stored === 'video') return stored;
      return localStorage.getItem('live_psalms_global_video_bg_v1') ? 'video' : null;
    } catch (e) {
      return null;
    }
  });
  const [itemVideoBgUrl, setItemVideoBgUrl] = useState<string | null>(() => {
    try {
      return localStorage.getItem('live_psalms_item_video_bg_v1') || null;
    } catch (e) {
      return null;
    }
  });
  const [itemVideoBgType, setItemVideoBgType] = useState<'image' | 'video' | null>(() => {
    try {
      const stored = localStorage.getItem('live_psalms_item_video_bg_type_v1');
      if (stored === 'image' || stored === 'video') return stored;
      return localStorage.getItem('live_psalms_item_video_bg_v1') ? 'video' : null;
    } catch (e) {
      return null;
    }
  });

  // Countdown state for full-slide countdown overlay
  const [countdownState, setCountdownState] = useState<{
    remaining: number;
    running: boolean;
    isFullSlide: boolean;
    targetScreen: 'audience' | 'stage' | 'both';
    title: string;
    overtimeTitle: string;
  }>({
    remaining: 0,
    running: false,
    isFullSlide: false,
    targetScreen: 'both',
    title: 'SERVICE STARTING IN',
    overtimeTitle: 'SERVICE IN PROGRESS'
  });

  // Freeze state buffer refs so we can hold display while frozen and apply pending changes on unfreeze
  const isFrozenRef = useRef(false);
  const pendingStateRef = useRef<{
    liveSlide?: Slide | null;
    theme?: Theme;
    lowerThird?: { title?: string; subtitle?: string; content?: string } | null;
    globalVideoBgUrl?: string | null;
    globalVideoBgType?: 'image' | 'video' | null;
    itemVideoBgUrl?: string | null;
    itemVideoBgType?: 'image' | 'video' | null;
  }>({});

  const churchProfile = StorageService.getChurchProfile();

  // The broadcast subscription is created once; keep the current transition
  // settings in a ref so a slide change uses the latest type and duration.
  const transitionRef = useRef(transition);
  useEffect(() => {
    transitionRef.current = transition;
  }, [transition]);

  const applyLiveSlide = (slide: Slide | null) => {
    void runViewTransition(() => {
      setLiveSlide(slide);
      if (slide && isVideoUrl(slide.backgroundUrl, slide.backgroundType) && !slide.content) {
        setFullscreenVideoUrl(slide.backgroundUrl || null);
        setIsVideoPlaying(true);
      } else {
        setFullscreenVideoUrl(null);
        setIsVideoPlaying(false);
      }
    }, transitionRef.current, 'audience');
  };

  // ── Broadcast message handlers ──
  useEffect(() => {
    const unsubscribe = BroadcastService.subscribe((payload: BroadcastPayload) => {
      if (payload.type === 'EMERGENCY_STATE_CHANGE' && payload.emergency) {
        const wasFrozen = isFrozenRef.current;
        const nowFrozen = !!payload.emergency.isFreeze;
        isFrozenRef.current = nowFrozen;
        setEmergency(payload.emergency);

        if (payload.emergency.isStopMedia) {
          videoRef.current?.pause();
          setFullscreenVideoUrl(null);
          setIsVideoPlaying(false);
        }

        // Flush any buffered updates when unfreezing
        if (wasFrozen && !nowFrozen) {
          const pending = pendingStateRef.current;
          if (pending.liveSlide !== undefined) applyLiveSlide(pending.liveSlide);
          if (pending.theme !== undefined) setTheme(pending.theme);
          if (pending.lowerThird !== undefined) setLowerThirdAnnouncement(pending.lowerThird);
          if (pending.globalVideoBgUrl !== undefined) {
            setGlobalVideoBgUrl(pending.globalVideoBgUrl);
            setGlobalVideoBgType(pending.globalVideoBgType ?? null);
          }
          if (pending.itemVideoBgUrl !== undefined) {
            setItemVideoBgUrl(pending.itemVideoBgUrl);
            setItemVideoBgType(pending.itemVideoBgType ?? null);
          }
          pendingStateRef.current = {};
        }
      }

      if (payload.type === 'LIVE_SLIDE_CHANGE' && payload.liveSlide !== undefined) {
        if (isFrozenRef.current) {
          pendingStateRef.current.liveSlide = payload.liveSlide;
        } else {
          applyLiveSlide(payload.liveSlide);
        }
      }

      // ── Media commands from management screen ──
      if (payload.type === 'MEDIA_CMD_PLAY' && payload.mediaCmd?.url) {
        setFullscreenVideoUrl(payload.mediaCmd.url);
        setIsVideoPlaying(true);
        setTimeout(() => {
          if (videoRef.current) {
            if (payload.mediaCmd?.volume !== undefined) videoRef.current.volume = payload.mediaCmd.volume;
            if (payload.mediaCmd?.playbackRate !== undefined) videoRef.current.playbackRate = payload.mediaCmd.playbackRate;
            if (payload.mediaCmd?.loop !== undefined) videoRef.current.loop = payload.mediaCmd.loop;
            safePlayVideo(videoRef.current);
          }
        }, 50);
      }
      if (payload.type === 'MEDIA_CMD_PAUSE') {
        videoRef.current?.pause();
        setIsVideoPlaying(false);
      }
      if (payload.type === 'MEDIA_CMD_RESUME') {
        safePlayVideo(videoRef.current);
        setIsVideoPlaying(true);
      }
      if (payload.type === 'MEDIA_CMD_SEEK' && payload.mediaCmd?.seekTo !== undefined) {
        if (videoRef.current) videoRef.current.currentTime = payload.mediaCmd.seekTo;
      }
      if (payload.type === 'MEDIA_CMD_VOLUME' && payload.mediaCmd?.volume !== undefined) {
        if (videoRef.current) {
          videoRef.current.volume = payload.mediaCmd.volume;
          if (payload.mediaCmd.volume > 0) {
            // Attempt to unmute if browser allows
            videoRef.current.muted = false;
            videoRef.current.play().catch(() => {
              if (videoRef.current) videoRef.current.muted = true;
            });
          }
        }
      }
      if (payload.type === 'MEDIA_CMD_SPEED' && payload.mediaCmd?.playbackRate !== undefined) {
        if (videoRef.current) videoRef.current.playbackRate = payload.mediaCmd.playbackRate;
      }
      if (payload.type === 'MEDIA_CMD_LOOP' && payload.mediaCmd?.loop !== undefined) {
        if (videoRef.current) videoRef.current.loop = payload.mediaCmd.loop;
      }
      if (payload.type === 'MEDIA_CMD_STOP') {
        videoRef.current?.pause();
        setFullscreenVideoUrl(null);
        setIsVideoPlaying(false);
      }

      if (payload.type === 'LOWER_THIRD_TRIGGER') {
        if (isFrozenRef.current) {
          pendingStateRef.current.lowerThird = payload.lowerThirdText || null;
        } else {
          setLowerThirdAnnouncement(payload.lowerThirdText || null);
        }
      }
      if (payload.type === 'AUDIENCE_ALERT_CHANGE') {
        setAudienceAlert(payload.audienceAlert || null);
      }
      if (payload.type === 'GLOBAL_VIDEO_BG_CHANGE') {
        const nextUrl = payload.globalVideoBgUrl !== undefined ? payload.globalVideoBgUrl : null;
        const nextType = nextUrl ? payload.globalVideoBgType ?? null : null;
        if (isFrozenRef.current) {
          pendingStateRef.current.globalVideoBgUrl = nextUrl;
          pendingStateRef.current.globalVideoBgType = nextType;
        } else {
          setGlobalVideoBgUrl(nextUrl);
          setGlobalVideoBgType(nextType);
        }
      }
      if (payload.type === 'ITEM_VIDEO_BG_CHANGE') {
        const nextUrl = payload.itemVideoBgUrl !== undefined ? payload.itemVideoBgUrl : null;
        const nextType = nextUrl ? payload.itemVideoBgType ?? null : null;
        if (isFrozenRef.current) {
          pendingStateRef.current.itemVideoBgUrl = nextUrl;
          pendingStateRef.current.itemVideoBgType = nextType;
        } else {
          setItemVideoBgUrl(nextUrl);
          setItemVideoBgType(nextType);
        }
      }
      if (payload.type === 'THEME_CHANGE' && payload.theme) {
        if (isFrozenRef.current) {
          pendingStateRef.current.theme = payload.theme;
        } else {
          setTheme(payload.theme);
        }
      }
      if (payload.type === 'TRANSITION_CHANGE' && payload.transition) {
        setTransition(payload.transition);
      }
      if (payload.type === 'APP_SETTINGS_UPDATE' && payload.appSettings) {
        setAudienceViewMode(payload.appSettings.audienceViewMode || 'near');
        setAudienceMinFontSize(Math.max(100, payload.appSettings.audienceMinFontSize ?? 100));
        setTickerTargets(normaliseTickerTargets(payload.appSettings.tickerTargets));
        setAudienceShowBroadcast(Boolean(payload.appSettings.audienceShowBroadcast));
      }
      if (payload.type === 'COUNTDOWN_UPDATE') {
        setCountdownState(prev => ({
          remaining: payload.countdownRemaining !== undefined ? payload.countdownRemaining : prev.remaining,
          running: payload.countdownRunning !== undefined ? payload.countdownRunning : prev.running,
          isFullSlide: payload.isFullSlideCountdown !== undefined ? payload.isFullSlideCountdown : prev.isFullSlide,
          targetScreen: payload.countdownTargetScreen || prev.targetScreen,
          title: payload.countdownTitle !== undefined ? payload.countdownTitle : prev.title,
          overtimeTitle: payload.countdownOvertimeTitle !== undefined ? payload.countdownOvertimeTitle : prev.overtimeTitle
        }));
      }
    });

    // Request current live state from the operator console on mount
    BroadcastService.requestInitialState();

    const handleStorage = (e: StorageEvent) => {
      if (e.key === 'live_psalms_active_ticker_v1') {
        try {
          setLowerThirdAnnouncement(e.newValue ? JSON.parse(e.newValue) : null);
        } catch (err) {
          setLowerThirdAnnouncement(null);
        }
      } else if (e.key === 'live_psalms_live_slide_v1') {
        try {
          applyLiveSlide(e.newValue ? JSON.parse(e.newValue) : null);
        } catch (err) {}
      } else if (e.key === 'live_psalms_global_video_bg_v1') {
        setGlobalVideoBgUrl(e.newValue || null);
        if (!e.newValue) setGlobalVideoBgType(null);
      } else if (e.key === 'live_psalms_global_video_bg_type_v1') {
        setGlobalVideoBgType(e.newValue === 'image' || e.newValue === 'video' ? e.newValue : null);
      } else if (e.key === 'live_psalms_item_video_bg_v1') {
        setItemVideoBgUrl(e.newValue || null);
        if (!e.newValue) setItemVideoBgType(null);
      } else if (e.key === 'live_psalms_item_video_bg_type_v1') {
        setItemVideoBgType(e.newValue === 'image' || e.newValue === 'video' ? e.newValue : null);
      } else if (e.key === 'live_psalms_app_settings_v1') {
        try {
          const parsed = e.newValue ? JSON.parse(e.newValue) : null;
          setAudienceViewMode(parsed?.audienceViewMode || 'near');
          setAudienceMinFontSize(Math.max(100, parsed?.audienceMinFontSize ?? 100));
          setTickerTargets(normaliseTickerTargets(parsed?.tickerTargets));
          setAudienceShowBroadcast(Boolean(parsed?.audienceShowBroadcast));
        } catch (err) {}
      }
    };
    const handleSettingsUpdated = (e: Event) => {
      const detail = (e as CustomEvent)?.detail;
      if (detail) {
        setAudienceViewMode(detail.audienceViewMode || 'near');
        setAudienceMinFontSize(Math.max(100, detail.audienceMinFontSize ?? 100));
        setTickerTargets(normaliseTickerTargets(detail.tickerTargets));
        setAudienceShowBroadcast(Boolean(detail.audienceShowBroadcast));
      }
    };
    window.addEventListener('storage', handleStorage);
    window.addEventListener('app-settings-updated', handleSettingsUpdated);
    return () => {
      unsubscribe();
      window.removeEventListener('storage', handleStorage);
      window.removeEventListener('app-settings-updated', handleSettingsUpdated);
    };
  }, []);

  // Report playback status back to management so it can update its seek bar
  useEffect(() => {
    const vid = videoRef.current;
    if (!vid || !fullscreenVideoUrl) return;
    const onTimeUpdate = () => {
      BroadcastService.postMessage({
        type: 'MEDIA_STATUS',
        mediaStatus: {
          playing: !vid.paused,
          currentTime: vid.currentTime,
          duration: vid.duration || 0,
          url: fullscreenVideoUrl,
          volume: vid.volume
        }
      });
    };
    vid.addEventListener('timeupdate', onTimeUpdate);
    return () => vid.removeEventListener('timeupdate', onTimeUpdate);
  }, [fullscreenVideoUrl]);

  // Auto-play when fullscreenVideoUrl is set
  useEffect(() => {
    const vid = videoRef.current;
    if (!vid || !fullscreenVideoUrl) return;
    if (isVideoPlaying) {
      safePlayVideo(vid);
    }
  }, [fullscreenVideoUrl, isVideoPlaying]);

  // Ensure background video plays whenever its src changes
  useEffect(() => {
    if (bgVideoRef.current) {
      bgVideoRef.current.muted = true;
      bgVideoRef.current.play().catch(() => {});
    }
  }, [liveSlide?.backgroundUrl, itemVideoBgUrl, globalVideoBgUrl]);

  // Selected slide > item layer > service-wide layer > theme/slide-settings.
  const resolvedBackground = resolveEffectiveBackground({
    slide: liveSlide,
    theme,
    item: itemVideoBgUrl ? { url: itemVideoBgUrl, type: itemVideoBgType } : null,
    global: globalVideoBgUrl ? { url: globalVideoBgUrl, type: globalVideoBgType } : null
  });
  const bgUrl = resolvedBackground?.url ?? null;
  const isVideoBg = resolvedBackground?.isVideo ?? false;
  const isPureMediaSlide = resolvedBackground?.isPureMedia ?? false;
  const isPureVideoSlide = isPureMediaSlide && isVideoBg;
  const isPureImageSlide = isPureMediaSlide && !isVideoBg;
  const backgroundBlur = themeBackgroundBlur(theme, resolvedBackground);
  const backgroundBlurStyle = backgroundBlur > 0
    ? { filter: `blur(${backgroundBlur}px)`, transform: 'scale(1.04)' }
    : undefined;

  // Compute font style for current slide content
  const isFarMode = audienceViewMode === 'far';
  // The ticker only shows here when the operator picked the audience screen.
  const showTicker = Boolean(lowerThirdAnnouncement) && tickerTargets.includes('audience');

  const bannerFittedPx = useAutoFitFontSize(
    bannerContainerRef,
    bannerTextRef,
    [
      liveSlide?.id,
      liveSlide?.content,
      theme.fontSize,
      theme.fontWeight,
      theme.italic,
      theme.projectorLayout,
      theme.lowerThirdStyle,
      theme.fontFamily,
      audienceViewMode,
      showTicker
    ],
    { minPx: 18, maxPx: isFarMode ? 96 : 74, startVw: isFarMode ? 4.4 : 3.4 }
  );

  // The bands themselves are rendered by SlideTextBands in the same 1920x1080
  // design space the monitors use, so both screens agree.
  const contentPadding = isFarMode ? 'py-[0.5vh] px-[3vw]' : 'py-[0.5vh] px-[5vw]';
  const effectiveScrimOpacity = theme.scrimOpacity;

  // Compute transition animation style
  const getTransitionClass = () => {
    // When the View Transitions API is available the A/B snapshots carry the
    // motion; an extra entrance animation would fade the new snapshot twice.
    if (supportsViewTransitions()) return '';
    switch (transition.type) {
      case 'cut':
        return '';
      case 'fade':
        return 'animate-transition-fade';
      case 'dissolve':
        return 'animate-transition-dissolve';
      case 'slide':
        return 'animate-transition-slide';
      case 'zoom':
        return 'animate-transition-zoom';
      default:
        return 'animate-transition-fade';
    }
  };

  const formatCountdownDisplay = (secs: number) => {
    const isOvertime = secs < 0;
    const totalSecs = Math.abs(secs);
    const d = Math.floor(totalSecs / 86400);
    const h = Math.floor((totalSecs % 86400) / 3600);
    const m = Math.floor((totalSecs % 3600) / 60);
    const s = totalSecs % 60;
    const base = d > 0
      ? `${d}d ${h.toString().padStart(2, '0')}:${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`
      : h > 0
      ? `${h}:${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`
      : `${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`;
    return isOvertime ? `+${base}` : base;
  };

  const showFullSlideCountdown =
    !emergency.isClear &&
    countdownState.isFullSlide &&
    (countdownState.running || countdownState.remaining !== 0) &&
    (countdownState.targetScreen === 'both' || countdownState.targetScreen === 'audience');

  const handleRequestFullscreen = () => {
    if (videoRef.current) {
      videoRef.current.muted = false;
      videoRef.current.play().catch(() => {});
    }
    if (!document.fullscreenElement) {
      document.documentElement.requestFullscreen?.().catch(() => {});
    }
  };

  return (
    <div
      onClick={handleRequestFullscreen}
      onDoubleClick={() => {
        if (document.fullscreenElement) {
          document.exitFullscreen?.().catch(() => {});
        } else {
          document.documentElement.requestFullscreen?.().catch(() => {});
        }
      }}
      className="w-screen h-screen bg-black text-white relative overflow-hidden select-none cursor-none"
    >

      {/* ── FULLSCREEN VIDEO PRESENTATION (management-controlled, no controls rendered here) ── */}
      {fullscreenVideoUrl && !emergency.isBlack && !emergency.isStopMedia && (
        <div className="absolute inset-0 z-40">
          {/* Plain dumb video — all controls are on the management screen */}
          <video
            ref={videoRef}
            key={fullscreenVideoUrl}
            src={fullscreenVideoUrl}
            autoPlay
            playsInline
            onLoadedMetadata={e => {
              if (isVideoPlaying) safePlayVideo(e.currentTarget);
            }}
            className="w-full h-full object-contain bg-black"
            onEnded={() => {
              setIsVideoPlaying(false);
              BroadcastService.postMessage({
                type: 'MEDIA_STATUS',
                mediaStatus: { playing: false, currentTime: 0, duration: 0, url: fullscreenVideoUrl, volume: videoRef.current?.volume ?? 1 }
              });
            }}
          />
        </div>
      )}

      {/* ── BLACK EMERGENCY OVERRIDE ── */}
      {emergency.isBlack && (
        <div className="absolute inset-0 bg-black z-50" />
      )}

      {/* ── LOGO SCREEN ── */}
      {!emergency.isBlack && emergency.isLogo && (
        <div className="absolute inset-0 bg-black flex flex-col items-center justify-center z-40 text-center px-[8vw]">
          {churchProfile.logoUrl ? (
            <img
              src={churchProfile.logoUrl}
              alt={churchProfile.name}
              style={{ maxHeight: `${(churchProfile as any).logoSize ?? 35}vh`, maxWidth: '80vw' }}
              className="object-contain mb-[4vh] drop-shadow-2xl  w-auto"
            />
          ) : (
            <div className="p-[3vw] bg-neutral-800 rounded-[3vw] shadow-2xl mb-[3vh]">
              <Flame style={{ width: '8vw', height: '8vw' }} className="text-white " />
            </div>
          )}
          <h1
            className="font-extrabold tracking-wider text-white uppercase"
            style={{ fontSize: 'clamp(1.5rem, 4vw, 5rem)' }}
          >
            {churchProfile.name || 'GRACE COMMUNITY CHURCH'}
          </h1>
          <p
            className="text-white/60 font-semibold mt-[1.5vh] uppercase tracking-widest"
            style={{ fontSize: 'clamp(0.75rem, 1.5vw, 1.5rem)' }}
          >
            {churchProfile.tagline || 'Welcome To Worship'}
          </p>
        </div>
      )}

      {/* ── NORMAL PRESENTATION MODE ── */}
      {!emergency.isBlack && !emergency.isLogo && (
        <>
          {/* BACKGROUND — seamless looping video or image (suppressed when a foreground video is active) */}
          {bgUrl && !fullscreenVideoUrl && !isPureVideoSlide && !emergency.isStopMedia && (
            isVideoBg ? (
              <video
                ref={bgVideoRef}
                key={bgUrl}
                src={bgUrl}
                autoPlay
                loop
                muted
                playsInline
                onLoadedMetadata={e => {
                  e.currentTarget.muted = true;
                  e.currentTarget.play().catch(() => {});
                }}
                style={backgroundBlurStyle}
                className="absolute inset-0 w-full h-full object-cover"
              />
            ) : (
              <img
                src={bgUrl}
                alt="Background"
                style={backgroundBlurStyle}
                className={`absolute inset-0 w-full h-full ${
                  isPureImageSlide ? 'object-contain bg-black opacity-100 z-20' : 'object-cover opacity-60'
                }`}
              />
            )
          )}

          {/* LIVE CAMERA LAYER ON AUDIENCE SCREEN (Blackmagic PGM: CAM or CAM + DSK) */}
          {theme.audienceCameraEnabled && (theme.audienceCameraMode === 'camera_only' || (!fullscreenVideoUrl && !isPureVideoSlide)) && (
            <AudienceCameraLayer
              enabled={Boolean(theme.audienceCameraEnabled)}
              deviceId={theme.audienceCameraDeviceId}
              mirror={theme.audienceCameraMirror !== false}
              layout={theme.projectorLayout || (theme.lowerThirdStyle ? 'lower_third' : 'centered')}
              hasSlideContent={Boolean(!emergency.isClear && !showFullSlideCountdown && liveSlide && !isPureMediaSlide)}
              cameraOnly={theme.audienceCameraMode === 'camera_only'}
            />
          )}

          {/* SCRIM (skip for pure foreground video/image slides or Camera Only mode) */}
          {!isPureMediaSlide && !fullscreenVideoUrl && !(theme.audienceCameraEnabled && theme.audienceCameraMode === 'camera_only') && (() => {
            const activeLayout = theme.projectorLayout || (theme.lowerThirdStyle ? 'lower_third' : 'centered');
            const isFullFrameCamera =
              Boolean(theme.audienceCameraEnabled) &&
              !(
                (activeLayout === 'split_left' || activeLayout === 'split_right') &&
                !emergency.isClear &&
                !showFullSlideCountdown &&
                liveSlide
              );
            if (
              isFullFrameCamera &&
              (activeLayout === 'lower_third' ||
                activeLayout === 'top_banner' ||
                activeLayout === 'boxed_card' ||
                emergency.isClear ||
                !liveSlide)
            ) {
              return null;
            }
            const scrimAlpha = isFullFrameCamera ? Math.min(effectiveScrimOpacity, 0.2) : effectiveScrimOpacity;
            return (
              <div
                className="absolute inset-0 z-10"
                style={{
                  backgroundColor: `rgba(0,0,0,${scrimAlpha})`,
                  backgroundImage: isFarMode && !isFullFrameCamera
                    ? 'radial-gradient(circle at center, rgba(0,0,0,0.22) 0%, rgba(0,0,0,0.68) 100%)'
                    : undefined,
                  backdropFilter: undefined
                }}
              />
            );
          })()}

          {/* ── PRESENTATION EDITOR SLIDE ── */}
          {liveSlide?.presentation &&
            !emergency.isClear &&
            !showFullSlideCountdown &&
            !fullscreenVideoUrl &&
            !(theme.audienceCameraEnabled && theme.audienceCameraMode === 'camera_only') && (
              <div className="absolute inset-0 z-20">
                <PresentationLiveView payload={liveSlide.presentation} className="absolute inset-0" />
              </div>
            )}

          {/* ── FULL-SLIDE COUNTDOWN MODE ── */}
          {showFullSlideCountdown && (
            <div className="absolute inset-0 z-30 flex flex-col items-center justify-center text-center px-[6vw] animate-slide-fade">
              <div
                className="font-black uppercase tracking-[0.28em] text-white/70 bg-white/10 px-[3vw] py-[1vh] rounded-full border border-white/15 mb-[3vh] max-w-[88vw] truncate"
                style={{ fontSize: 'clamp(0.8rem, 1.9vw, 2.1rem)' }}
              >
                {countdownState.remaining < 0
                  ? (countdownState.overtimeTitle || 'IN PROGRESS')
                  : (countdownState.title || 'SERVICE STARTING IN')}
              </div>
              <div
                className={`font-mono font-black tracking-wider drop-shadow-[0_8px_30px_rgba(0,0,0,0.95)] tabular-nums ${
                  countdownState.remaining < 0
                    ? 'text-rose-400 '
                    : countdownState.remaining <= 60
                    ? 'text-amber-300 '
                    : 'text-white'
                }`}
                style={{
                  fontSize:
                    Math.abs(countdownState.remaining) >= 86400
                      ? 'clamp(2.5rem, 10vw, 11rem)'
                      : Math.abs(countdownState.remaining) >= 3600
                      ? 'clamp(3rem, 12.5vw, 14rem)'
                      : 'clamp(4rem, 16vw, 18rem)',
                  lineHeight: 1
                }}
              >
                {formatCountdownDisplay(countdownState.remaining)}
              </div>
              {churchProfile.name && (
                <div
                  className="font-bold text-slate-300 mt-[4vh] tracking-widest uppercase opacity-80"
                  style={{ fontSize: 'clamp(0.8rem, 1.6vw, 1.8rem)' }}
                >
                  {churchProfile.name}
                </div>
              )}
            </div>
          )}

          {/* MAIN CONTENT — only shown for text slides (hidden in Camera Only mode) */}
          {!emergency.isClear && !showFullSlideCountdown && !(theme.audienceCameraEnabled && theme.audienceCameraMode === 'camera_only') && liveSlide && !isPureMediaSlide && !liveSlide.presentation && (() => {
            const layout = theme.projectorLayout || (theme.lowerThirdStyle ? 'lower_third' : 'centered');
            const isBanner = layout === 'lower_third' || layout === 'top_banner';
            const isSplit = layout === 'split_left' || layout === 'split_right';
            const isBoxed = layout === 'boxed_card';
            const isMinimal = layout === 'minimal';

            return (
            <div
              key={liveSlide.id}
              style={{
                animationDuration: `${transition.durationMs}ms`,
                viewTransitionName: 'lp-audience-slide'
              }}
              className={`absolute inset-0 z-20 flex flex-col ${contentPadding} ${
                showTicker ? 'pb-[11vh]' : ''
              } ${getTransitionClass()}`}
            >

              {/* ── LOWER-THIRD / TOP BANNER MODE ── */}
              {isBanner ? (
                <div
                  className={`${layout === 'top_banner' ? 'mb-auto' : 'mt-auto'} flex w-full max-h-[38vh] flex-col pr-[4vw] rounded-r-[1vw] shadow-2xl text-left ${
                    isFarMode
                      ? 'bg-black/80 border-l-[1vw] border-amber-400 pl-[3.5vw] py-[2.8vh]'
                      : 'bg-slate-950/50 border-l-[0.6vw] border-emerald-500 pl-[3vw] py-[2.2vh] backdrop-blur-md'
                  }`}
                >
                  {liveSlide.sectionLabel && (
                    <span
                      className={`font-black uppercase tracking-widest block shrink-0 mb-[0.8vh] ${isFarMode ? 'text-amber-300' : 'text-emerald-400'}`}
                      style={{ fontSize: isFarMode ? 'clamp(1rem, 1.9vw, 2rem)' : 'clamp(0.6rem, 1.2vw, 1.2rem)' }}
                    >
                      {liveSlide.sectionLabel}
                    </span>
                  )}
                  <div
                    ref={bannerContainerRef}
                    className="min-h-0 flex-1 overflow-hidden"
                  >
                    <div
                      ref={bannerTextRef}
                      className="text-white leading-snug whitespace-pre-line"
                      style={{
                        fontFamily: theme.fontFamily,
                        fontWeight: theme.fontWeight || (isFarMode ? '900' : '800'),
                        fontStyle: theme.italic ? 'italic' : 'normal',
                        fontSize: bannerFittedPx
                          ? `${bannerFittedPx}px`
                          : isFarMode
                          ? 'clamp(1.5rem, 4.2vw, 4.8rem)'
                          : 'clamp(1rem, 3vw, 3.5rem)',
                        color: theme.textColor,
                        textShadow: isFarMode
                          ? '0 6px 22px rgba(0,0,0,1), 0 2px 4px rgba(0,0,0,1)'
                          : undefined,
                        WebkitTextStroke: isFarMode ? '0.016em rgba(0,0,0,0.75)' : undefined
                      }}
                    >
                      {liveSlide.content}
                    </div>
                  </div>
                  {liveSlide.subtitle && (
                    <div
                      className={`${isFarMode ? 'text-amber-300 font-black' : 'text-slate-400 font-semibold'} mt-[1vh] shrink-0`}
                      style={{ fontSize: isFarMode ? 'clamp(1rem, 1.8vw, 1.9rem)' : 'clamp(0.6rem, 1.2vw, 1.1rem)' }}
                    >
                      {liveSlide.subtitle}
                    </div>
                  )}
                </div>
              ) : (
                /* Same band renderer as the monitors, so the screens match exactly */
                <SlideTextBands
                  slide={liveSlide}
                  theme={theme}
                  farMode={isFarMode}
                  emptyLabel="Output clear"
                />
              )}
            </div>
            );
          })()}

          {/* ── PROPRESENTER NURSERY PAGER / AUDIENCE ALERT PROP ── */}
          {audienceAlert && (
            <div
              className="absolute top-[3.5vh] right-[3.5vw] z-40 bg-[#090d18]/95 border-2 border-amber-400 rounded-2xl px-[2vw] py-[1.4vh] shadow-[0_0_30px_rgba(245,158,11,0.5)] flex items-center gap-[1.2vw] animate-slide-fade"
            >
              <div className="p-[0.8vw] rounded-xl bg-amber-500 text-black font-black flex items-center justify-center">
                <Bell style={{ width: '2.2vw', height: '2.2vw', minWidth: 20 }} className="animate-bounce" />
              </div>
              <div className="flex flex-col text-left">
                <span
                  className="font-black uppercase tracking-widest text-amber-400"
                  style={{ fontSize: 'clamp(0.65rem, 1vw, 1rem)' }}
                >
                  {audienceAlert.message || 'PARENT PAGER / ALERT'}
                </span>
                <span
                  className="font-black text-white tracking-wider leading-none mt-0.5"
                  style={{ fontSize: 'clamp(1.4rem, 3vw, 3.2rem)' }}
                >
                  {audienceAlert.code}
                </span>
              </div>
            </div>
          )}

          {/* ── LOWER THIRD ANNOUNCEMENT CRAWL ── */}
          {showTicker && lowerThirdAnnouncement && (
            <div
              className="absolute bottom-0 left-0 right-0 z-30 bg-[#070b15]/95 border-t border-white/15 flex items-center overflow-hidden animate-slide-fade"
              style={{ height: '10vh', minHeight: '60px' }}
            >
              {/* Badge */}
              <div
                className="h-full px-[2.5vw] bg-black/70 flex items-center gap-[1vw] text-white font-black uppercase tracking-wider shrink-0 border-r border-white/10"
                style={{ fontSize: 'clamp(0.6rem, 1.2vw, 1.2rem)' }}
              >
                <Megaphone style={{ width: '2vw', height: '2vw', minWidth: 16 }} className="text-amber-300 " />
                <span>ANNOUNCEMENT</span>
                {lowerThirdAnnouncement.title && (
                  <span
                    className="font-semibold text-white/80 bg-white/10 px-[1vw] py-[0.3vh] rounded-full border border-white/10"
                    style={{ fontSize: 'clamp(0.55rem, 1vw, 1rem)' }}
                  >
                    {lowerThirdAnnouncement.title}
                  </span>
                )}
              </div>

              {/* Scrolling text */}
              <div className="flex-1 overflow-hidden relative flex items-center h-full">
                <div
                  className="animate-crawl-line font-extrabold text-white tracking-wide flex items-center gap-[4vw] whitespace-nowrap"
                  style={{
                    fontSize: 'clamp(0.9rem, 2.2vw, 2.2rem)',
                    animationDuration:
                      lowerThirdAnnouncement.speed === 'slow'
                        ? '32s'
                        : lowerThirdAnnouncement.speed === 'fast'
                        ? '13s'
                        : '22s'
                  }}
                >
                  <span>{lowerThirdAnnouncement.content}</span>
                  {lowerThirdAnnouncement.subtitle && (
                    <span className="text-white/70 font-bold">
                      — {lowerThirdAnnouncement.subtitle}
                    </span>
                  )}
                </div>
              </div>
            </div>
          )}
        </>
      )}

      {/* The shared stream frame is overlaid in-place on the still-current
          audience render. It stays transparent until its first decoded frame,
          so toggling Livestream-on-Audience never blanks or reloads the window. */}
      {audienceShowBroadcast && (
        <div className="absolute inset-0 z-[100]">
          <ProgramFeedView hideWaiting />
        </div>
      )}
    </div>
  );
};
