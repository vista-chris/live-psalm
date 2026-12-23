import React from 'react';
import { MonitorPlay, X } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { SceneCanvas } from './SceneCanvas';
import { sceneHasAudio } from './audioSources';
import { sceneLibrary, useSceneLibrary } from './store';
import { useAudioLevels } from '../hooks/useAudio';
import { audioMonitor } from '../services/audioMonitor';
import { AudioMeterOverlay } from '../components/AudioMeter';
import type { MediaAsset, Slide, Theme } from '../types/presentation';

interface SceneMultiviewProps {
  isOpen: boolean;
  onClose: () => void;
  liveSlide: Slide | null;
  previewSlide: Slide | null;
  theme: Theme;
  mediaList?: MediaAsset[];
  countdownText?: string;
}

/**
 * Full-scene multiview. Every scene renders live (camera, NDI, media, nested
 * scenes) so the operator can compare the whole service at a glance. Click a
 * tile to prepare it in Preview; double-click to send it to broadcast.
 */
export const SceneMultiview: React.FC<SceneMultiviewProps> = ({
  isOpen,
  onClose,
  liveSlide,
  previewSlide,
  theme,
  mediaList = [],
  countdownText
}) => {
  const { scenes, activeSceneId, previewSceneId } = useSceneLibrary();
  const audioLevels = useAudioLevels();
  const scenesById = React.useMemo(() => {
    const map: Record<string, (typeof scenes)[number]> = {};
    scenes.forEach(scene => { map[scene.id] = scene; });
    return map;
  }, [scenes]);

  React.useEffect(() => {
    if (!isOpen) return;
    audioMonitor.retain();
    return () => audioMonitor.release();
  }, [isOpen]);

  React.useEffect(() => {
    if (!isOpen) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  const program = scenes.find((scene) => scene.id === activeSceneId);
  const preview = scenes.find((scene) => scene.id === previewSceneId);

  return (
    <div
      className="fixed inset-0 z-[90] flex flex-col bg-[#070a11]"
      role="dialog"
      aria-modal="true"
      aria-label="Scene multiview"
    >
      <header className="flex h-11 shrink-0 items-center gap-3 border-b border-border px-3">
        <MonitorPlay className="size-4 text-live" aria-hidden />
        <span className="text-xs font-medium tracking-tight text-foreground">Multiview</span>
        <span className="text-2xs text-muted-foreground">
          {scenes.length} scenes · click to preview · double-click to broadcast · cameras live on PGM/PVW
        </span>
        <div className="ml-auto flex items-center gap-2">
          <span className="text-2xs text-muted-foreground">
            PGM <span className="font-medium text-live">{program?.name || '—'}</span>
            {'  ·  '}
            PVW <span className="font-medium text-preview">{preview?.name || '—'}</span>
          </span>
          <Button size="xs" variant="ghost" onClick={onClose} aria-label="Close multiview">
            <X className="size-3" />
          </Button>
        </div>
      </header>

      <div className="grid min-h-0 flex-1 grid-cols-2 gap-2 overflow-y-auto p-2 lg:grid-cols-3">
        {scenes.map((scene) => {
          const isProgram = scene.id === activeSceneId;
          const isPreview = scene.id === previewSceneId && !isProgram;
          return (
            <div
              key={scene.id}
              className={`group relative overflow-hidden rounded-md border-2 bg-black ${
                isProgram ? 'border-live' : isPreview ? 'border-preview' : 'border-border/70 hover:border-ring/70'
              }`}
            >
              <div
                className="relative aspect-video w-full cursor-pointer bg-black"
                onClick={() => sceneLibrary.setPreviewScene(scene.id)}
                onDoubleClick={() => sceneLibrary.setActiveScene(scene.id)}
                title="Click to preview · double-click to send to broadcast"
              >
                <SceneCanvas
                  scene={scene}
                  slide={isProgram ? liveSlide : isPreview ? previewSlide : liveSlide}
                  theme={theme}
                  mediaList={mediaList}
                  countdownText={countdownText}
                  className="absolute inset-0"
                  enableAudio={false}
                  enableCamera={isProgram || isPreview}
                  outputWidth={640}
                  outputHeight={360}
                />
                {sceneHasAudio(scene, scenesById) && <AudioMeterOverlay levels={audioLevels} />}
              </div>
              <div className="absolute left-1.5 top-1.5 flex items-center gap-1">
                {isProgram && <Badge variant="live">PGM</Badge>}
                {isPreview && <Badge variant="preview">PVW</Badge>}
              </div>
              <div className="absolute inset-x-0 bottom-0 flex items-center justify-between gap-2 bg-gradient-to-t from-black/85 to-transparent px-2 py-1">
                <span className="min-w-0 truncate text-2xs font-medium text-white">{scene.name}</span>
                <Button
                  size="xs"
                  variant="ghost"
                  className="h-5 px-1.5 text-[10px] text-white/80 hover:bg-white/15 hover:text-white"
                  onClick={() => sceneLibrary.setActiveScene(scene.id)}
                >
                  Take
                </Button>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
