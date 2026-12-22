import React, { useState, useEffect, useRef } from 'react';
import { Megaphone } from 'lucide-react';
import { Slide, Theme, EmergencyState, TickerTarget } from '../types/presentation';
import { BroadcastService, BroadcastPayload } from '../services/broadcast';
import { StorageService } from '../services/storage';
import { normaliseTickerTargets, tickerTargetsFromSettings } from '../services/tickerTargets';
import { PresentationLiveView } from '../presentation/PresentationSlideView';
import { ProgramFeedView } from './ProgramFeedView';
import { resolveThemeForSlide } from '../services/themeScope';
import { resolveEffectiveBackground, themeBackgroundBlur } from '../services/slideBackground';
import { SlideTextBands } from './SlideTextBands';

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

function safePlayVideo(vid: HTMLVideoElement | null) {
  if (!vid) return;
  const p = vid.play();
  if (p !== undefined) {
    p.catch(() => {
      vid.muted = true;
      vid.play().catch(() => {});
    });
  }
}

function formatCountdownDisplay(secs: number): string {
  const total = Math.abs(secs);
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (days > 0) {
    return `${days}d ${hours.toString().padStart(2, '0')}:${minutes
      .toString()
      .padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
  }
  if (hours > 0) {
    return `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
  }
  return `${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
}

export const LedWallOutputWindow: React.FC = () => {
  const [liveSlide, setLiveSlide] = useState<Slide | null>(() => {
    try {
      const saved = localStorage.getItem('live_psalms_live_slide_v1');
      return saved ? JSON.parse(saved) : null;
    } catch (e) {
      return null;
    }
  });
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
      fontWeight: '900',
      textColor: '#ffffff',
      align: 'center',
      scrimOpacity: 0.3,
      blurAmount: 0,
      shadowColor: 'rgba(0,0,0,0.9)',
      lowerThirdStyle: false,
      accentColor: '#6366f1',
      backgroundUrl: 'https://images.unsplash.com/photo-1519681393784-d120267933ba?auto=format&fit=crop&w=1920&q=80'
    };
  });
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
  const [lowerThirdAnnouncement, setLowerThirdAnnouncement] = useState<{
    title?: string;
    subtitle?: string;
    content?: string;
    speed?: 'slow' | 'normal' | 'fast';
  } | null>(() => {
    try {
      const raw = localStorage.getItem('live_psalms_active_ticker_v1');
      return raw ? JSON.parse(raw) : null;
    } catch {
      return null;
    }
  });
  const [tickerTargets, setTickerTargets] = useState<TickerTarget[]>(() =>
    tickerTargetsFromSettings(StorageService.getSettings())
  );
  const [audienceShowBroadcast, setAudienceShowBroadcast] = useState<boolean>(() =>
    Boolean(StorageService.getSettings().audienceShowBroadcast)
  );
  const [emergency, setEmergency] = useState<EmergencyState>({
    isBlack: false,
    isClear: false,
    isLogo: false,
    isFreeze: false,
    isStopMedia: false
  });

  const videoRef = useRef<HTMLVideoElement>(null);
  const bgVideoRef = useRef<HTMLVideoElement>(null);
  const isFrozenRef = useRef(false);
  const pendingSlideRef = useRef<Slide | null | undefined>(undefined);

  const applySlide = (slide: Slide | null) => {
    setLiveSlide(slide);
    if (slide && isVideoUrl(slide.backgroundUrl, slide.backgroundType) && !slide.content) {
      setFullscreenVideoUrl(slide.backgroundUrl || null);
    } else {
      setFullscreenVideoUrl(null);
    }
  };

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
        }
        if (wasFrozen && !nowFrozen && pendingSlideRef.current !== undefined) {
          applySlide(pendingSlideRef.current);
          pendingSlideRef.current = undefined;
        }
      }
      if (payload.type === 'LIVE_SLIDE_CHANGE' && payload.liveSlide !== undefined) {
        if (isFrozenRef.current) {
          pendingSlideRef.current = payload.liveSlide;
        } else {
          applySlide(payload.liveSlide);
        }
      }
      if (payload.type === 'MEDIA_CMD_PLAY' && payload.mediaCmd?.url) {
        setFullscreenVideoUrl(payload.mediaCmd.url);
        setTimeout(() => {
          if (videoRef.current) {
            if (payload.mediaCmd?.playbackRate !== undefined) videoRef.current.playbackRate = payload.mediaCmd.playbackRate;
            if (payload.mediaCmd?.loop !== undefined) videoRef.current.loop = payload.mediaCmd.loop;
            safePlayVideo(videoRef.current);
          }
        }, 50);
      }
      if (payload.type === 'MEDIA_CMD_PAUSE') {
        videoRef.current?.pause();
      }
      if (payload.type === 'MEDIA_CMD_RESUME') {
        safePlayVideo(videoRef.current);
      }
      if (payload.type === 'MEDIA_CMD_SEEK' && payload.mediaCmd?.seekTo !== undefined) {
        if (videoRef.current) videoRef.current.currentTime = payload.mediaCmd.seekTo;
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
      }
      if (payload.type === 'GLOBAL_VIDEO_BG_CHANGE') {
        setGlobalVideoBgUrl(payload.globalVideoBgUrl ?? null);
        setGlobalVideoBgType(payload.globalVideoBgType ?? null);
      }
      if (payload.type === 'ITEM_VIDEO_BG_CHANGE') {
        setItemVideoBgUrl(payload.itemVideoBgUrl ?? null);
        setItemVideoBgType(payload.itemVideoBgType ?? null);
      }
      if (payload.type === 'THEME_CHANGE' && payload.theme) {
        setTheme(payload.theme);
      }
      if (payload.type === 'COUNTDOWN_UPDATE') {
        setCountdownState(prev => ({
          remaining: payload.countdownRemaining !== undefined ? payload.countdownRemaining : prev.remaining,
          running: payload.countdownRunning !== undefined ? payload.countdownRunning : prev.running,
          isFullSlide:
            payload.isFullSlideCountdown !== undefined ? payload.isFullSlideCountdown : prev.isFullSlide,
          targetScreen: payload.countdownTargetScreen || prev.targetScreen,
          title: payload.countdownTitle !== undefined ? payload.countdownTitle : prev.title,
          overtimeTitle:
            payload.countdownOvertimeTitle !== undefined ? payload.countdownOvertimeTitle : prev.overtimeTitle
        }));
      }
      if (payload.type === 'LOWER_THIRD_TRIGGER') {
        setLowerThirdAnnouncement(payload.lowerThirdText || null);
      }
      if (payload.type === 'APP_SETTINGS_UPDATE' && payload.appSettings) {
        setTickerTargets(normaliseTickerTargets(payload.appSettings.tickerTargets));
        setAudienceShowBroadcast(Boolean(payload.appSettings.audienceShowBroadcast));
      }
    });

    BroadcastService.requestInitialState();

    const handleStorage = (e: StorageEvent) => {
      if (e.key === 'live_psalms_active_ticker_v1') {
        try {
          setLowerThirdAnnouncement(e.newValue ? JSON.parse(e.newValue) : null);
        } catch {
          setLowerThirdAnnouncement(null);
        }
      } else if (e.key === 'live_psalms_app_settings_v1') {
        const settings = StorageService.getSettings();
        setTickerTargets(tickerTargetsFromSettings(settings));
        setAudienceShowBroadcast(Boolean(settings.audienceShowBroadcast));
      } else if (e.key === 'live_psalms_global_video_bg_type_v1') {
        setGlobalVideoBgType(e.newValue === 'image' || e.newValue === 'video' ? e.newValue : null);
      } else if (e.key === 'live_psalms_item_video_bg_type_v1') {
        setItemVideoBgType(e.newValue === 'image' || e.newValue === 'video' ? e.newValue : null);
      }
    };
    window.addEventListener('storage', handleStorage);
    const handleSettingsUpdated = (e: Event) => {
      const detail = (e as CustomEvent)?.detail;
      if (!detail) return;
      setTickerTargets(normaliseTickerTargets(detail.tickerTargets));
      setAudienceShowBroadcast(Boolean(detail.audienceShowBroadcast));
    };
    window.addEventListener('app-settings-updated', handleSettingsUpdated);

    return () => {
      unsubscribe();
      window.removeEventListener('storage', handleStorage);
      window.removeEventListener('app-settings-updated', handleSettingsUpdated);
    };
  }, []);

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
  const showFullSlideCountdown =
    !emergency.isClear &&
    countdownState.isFullSlide &&
    (countdownState.running || countdownState.remaining !== 0) &&
    (countdownState.targetScreen === 'both' || countdownState.targetScreen === 'audience');
  const showTicker = Boolean(lowerThirdAnnouncement) && tickerTargets.includes('led');

  // Mirror mode replaces the display renderer entirely; it is not a layer.
  if (audienceShowBroadcast) {
    return <ProgramFeedView />;
  }

  return (
    <div
      onClick={() => {
        if (!document.fullscreenElement) {
          document.documentElement.requestFullscreen?.().catch(() => {});
        }
      }}
      onDoubleClick={() => {
        if (document.fullscreenElement) {
          document.exitFullscreen?.().catch(() => {});
        } else {
          document.documentElement.requestFullscreen?.().catch(() => {});
        }
      }}
      className="w-screen h-screen bg-black text-white relative overflow-hidden select-none flex flex-col justify-between cursor-none"
    >
      {emergency.isBlack ? (
        <div className="absolute inset-0 bg-black z-50" />
      ) : (
        <>
          {/* FOREGROUND VIDEO PRESENTATION */}
          {fullscreenVideoUrl && !emergency.isStopMedia && (
            <div className="absolute inset-0 z-40">
              <video
                ref={videoRef}
                key={fullscreenVideoUrl}
                src={fullscreenVideoUrl}
                autoPlay
                muted
                playsInline
                onLoadedMetadata={e => safePlayVideo(e.currentTarget)}
                className="w-full h-full object-contain bg-black"
              />
            </div>
          )}

          {/* MOTION GRAPHICS / VIDEO BACKGROUND LAYER */}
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
                alt="LED Wall Background"
                style={backgroundBlurStyle}
                className={`absolute inset-0 w-full h-full ${
                  isPureImageSlide
                    ? 'object-contain bg-black opacity-100 z-20'
                    : 'object-cover'
                }`}
              />
            )
          )}

          {/* SCRIM */}
          {!fullscreenVideoUrl && !isPureMediaSlide && (
            <div
              className="absolute inset-0 z-10"
              style={{ backgroundColor: `rgba(0,0,0,${theme.scrimOpacity * 0.3})` }}
            />
          )}

          {/* PRESENTATION EDITOR SLIDE */}
          {!emergency.isClear && !showFullSlideCountdown && liveSlide?.presentation && (
            <div className="absolute inset-0 z-20">
              <PresentationLiveView payload={liveSlide.presentation} className="absolute inset-0" />
            </div>
          )}

          {/* LED WALL TEXT — the same top/main/bottom bands as Program/Audience,
              including placement, visibility, text colour and Bible formatting. */}
          {!emergency.isClear && !showFullSlideCountdown && liveSlide && !liveSlide.presentation && (
            <div className="pointer-events-none absolute inset-0 z-20">
              <SlideTextBands slide={liveSlide} theme={theme} emptyLabel="" />
            </div>
          )}

          {/* FULL-SLIDE COUNTDOWN */}
          {showFullSlideCountdown && (
            <div className="absolute inset-0 z-40 flex flex-col items-center justify-center text-center px-[6vw] animate-slide-fade">
              <div
                className="font-black uppercase tracking-[0.28em] text-white/70 bg-white/10 px-[3vw] py-[1vh] rounded-full border border-white/15 mb-[3vh] max-w-[88vw] truncate"
                style={{ fontSize: 'clamp(0.8rem, 1.9vw, 2.1rem)' }}
              >
                {countdownState.remaining < 0
                  ? countdownState.overtimeTitle || 'IN PROGRESS'
                  : countdownState.title || 'SERVICE STARTING IN'}
              </div>
              <div
                className={`font-mono font-black tracking-wider drop-shadow-[0_8px_30px_rgba(0,0,0,0.95)] tabular-nums ${
                  countdownState.remaining < 0
                    ? 'text-rose-400'
                    : countdownState.remaining <= 60
                    ? 'text-amber-300'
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
            </div>
          )}

          {/* LIVE TICKER CRAWL — only when the LED wall is a selected target */}
          {showTicker && lowerThirdAnnouncement && (
            <div className="absolute bottom-0 left-0 right-0 z-30 flex h-16 items-center overflow-hidden border-t border-white/15 bg-[#070b15]/95 animate-slide-fade">
              <div className="flex h-full shrink-0 items-center gap-2 border-r border-white/10 bg-black/70 px-6 text-xs font-black uppercase tracking-wider text-white">
                <Megaphone className="h-4 w-4 text-amber-300" aria-hidden />
                <span>Announcement</span>
              </div>
              <div className="relative flex h-full flex-1 items-center overflow-hidden">
                <div
                  className="animate-crawl-line flex items-center gap-10 whitespace-nowrap text-xl font-extrabold tracking-wide text-white"
                  style={{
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
                    <span className="font-bold text-white/70">— {lowerThirdAnnouncement.subtitle}</span>
                  )}
                </div>
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
};
