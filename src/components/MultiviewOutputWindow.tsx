import React from 'react';
import { SceneCanvas } from '../scene/SceneCanvas';
import { sceneHasAudio } from '../scene/audioSources';
import { sceneLibrary, useSceneLibrary } from '../scene/store';
import { BroadcastService, type BroadcastPayload } from '../services/broadcast';
import { audioMonitor, type AudioLevels } from '../services/audioMonitor';
import { AudioMeterOverlay } from './AudioMeter';
import { StorageService } from '../services/storage';
import { resolveThemeForSlide } from '../services/themeScope';
import { FontVaultService } from '../services/fontVault';
import type { MediaAsset, Slide, Theme } from '../types/presentation';

function savedLiveSlide(): Slide | null {
  try {
    const raw = localStorage.getItem('live_psalms_live_slide_v1');
    return raw ? JSON.parse(raw) as Slide : null;
  } catch {
    return null;
  }
}

function savedTheme(slide: Slide | null): Theme {
  try {
    const saved = StorageService.getSavedData();
    return resolveThemeForSlide(
      saved.themes,
      { activeThemeId: saved.activeThemeId, themeSlideOverrides: saved.themeSlideOverrides },
      slide
    );
  } catch {
    return {
      id: 'default', name: 'Default', fontFamily: 'Inter', fontSize: 112, fontWeight: '700',
      textColor: '#ffffff', align: 'center', scrimOpacity: 0.45, blurAmount: 0,
      shadowColor: 'rgba(0,0,0,0.55)', lowerThirdStyle: false, accentColor: '#6366f1', backgroundUrl: ''
    };
  }
}

function formatCountdown(seconds: number): string {
  const value = Math.max(0, Math.round(seconds));
  return `${String(Math.floor(value / 60)).padStart(2, '0')}:${String(value % 60).padStart(2, '0')}`;
}

/**
 * Standalone multiview surface. It runs in its own Electron renderer/display,
 * keeps every scene source active (not only PGM/PVW), and paints at a bounded
 * 15 fps / 480x270 per tile so it cannot stall the operator window.
 */
export const MultiviewOutputWindow: React.FC = () => {
  const { scenes, activeSceneId, previewSceneId } = useSceneLibrary();
  const initialLive = React.useMemo(savedLiveSlide, []);
  const [liveSlide, setLiveSlide] = React.useState<Slide | null>(initialLive);
  const [previewSlide, setPreviewSlide] = React.useState<Slide | null>(null);
  const [theme, setTheme] = React.useState<Theme>(() => savedTheme(initialLive));
  const [mediaList] = React.useState<MediaAsset[]>(() => {
    try { return StorageService.getSavedData().media || []; } catch { return []; }
  });
  const [countdownText, setCountdownText] = React.useState('');
  const [audioLevels, setAudioLevels] = React.useState<AudioLevels>(() => audioMonitor.getLevels());
  const scenesById = React.useMemo(() => {
    const map: Record<string, (typeof scenes)[number]> = {};
    scenes.forEach(scene => { map[scene.id] = scene; });
    return map;
  }, [scenes]);

  React.useEffect(() => {
    void FontVaultService.loadAll().then(fonts => FontVaultService.register(fonts));
  }, []);

  React.useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') BroadcastService.closeMultiviewWindow();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  React.useEffect(() => {
    const onMessage = (payload: BroadcastPayload) => {
      if (payload.type === 'LIVE_SLIDE_CHANGE') setLiveSlide(payload.liveSlide ?? null);
      else if (payload.type === 'PREVIEW_SLIDE_CHANGE') setPreviewSlide(payload.previewSlide ?? null);
      else if (payload.type === 'THEME_CHANGE' && payload.theme) setTheme(payload.theme);
      else if (payload.type === 'COUNTDOWN_UPDATE') {
        setCountdownText(typeof payload.countdownRemaining === 'number'
          ? formatCountdown(payload.countdownRemaining) : '');
      } else if (payload.type === 'AUDIO_LEVELS_UPDATE' && payload.audioLevels) {
        setAudioLevels(payload.audioLevels);
      }
    };
    const unsubscribe = BroadcastService.subscribe(onMessage);
    BroadcastService.requestInitialState();
    return unsubscribe;
  }, []);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#070a11] text-foreground">
      <div className="grid min-h-0 flex-1 grid-cols-2 content-start gap-2 overflow-y-auto p-2 2xl:grid-cols-3">
        {scenes.map(scene => {
          const isProgram = scene.id === activeSceneId;
          const isPreview = scene.id === previewSceneId && !isProgram;
          return (
            <div
              key={scene.id}
              className={`relative aspect-video w-full overflow-hidden rounded-md border-2 bg-black ${
                isProgram ? 'border-live' : isPreview ? 'border-preview' : 'border-border/70'
              }`}
              title={scene.name}
              onClick={() => sceneLibrary.setPreviewScene(scene.id)}
              onDoubleClick={() => sceneLibrary.setActiveScene(scene.id)}
            >
              <SceneCanvas
                scene={scene}
                slide={isPreview ? previewSlide : liveSlide}
                theme={theme}
                mediaList={mediaList}
                countdownText={countdownText}
                className="absolute inset-0"
                enableAudio={false}
                enableCamera
                sceneRole="multiview"
                outputWidth={480}
                outputHeight={270}
                maxFps={15}
              />
              {sceneHasAudio(scene, scenesById) && <AudioMeterOverlay levels={audioLevels} />}
              <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center gap-1.5 bg-gradient-to-t from-black/85 to-transparent px-2 pb-1.5 pt-5">
                <span className={`size-1.5 rounded-full ${isProgram ? 'bg-live' : isPreview ? 'bg-preview' : 'bg-muted-foreground/60'}`} />
                <span className="truncate text-2xs font-medium">{scene.name}</span>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
