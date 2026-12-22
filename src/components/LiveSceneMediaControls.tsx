import React from 'react';
import { Pause, Play, Repeat, RotateCcw, SkipBack, SkipForward } from 'lucide-react';
import type { SceneDocument } from '../scene/types';
import { getSceneMediaVideo, subscribeSceneMediaVideos } from '../scene/sceneMediaRegistry';

const RATES = [0.5, 0.75, 1, 1.25, 1.5, 2];

const iconButton =
  'inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-sm text-white/80 hover:bg-white/15 hover:text-white disabled:opacity-40';

function formatTime(seconds: number) {
  if (!Number.isFinite(seconds) || seconds < 0) return '0:00';
  const whole = Math.floor(seconds);
  const minutes = Math.floor(whole / 60);
  return `${minutes}:${String(whole % 60).padStart(2, '0')}`;
}

/** Visible media elements that the live transport can control. */
export function getLiveSceneMediaElements(scene: SceneDocument | null) {
  if (!scene) return [];
  return scene.elements.filter(
    element =>
      element.type === 'media' &&
      element.visible &&
      Boolean(element.src || element.assetId)
  );
}

function useSceneMediaVideo(sceneId: string, elementId: string) {
  return React.useSyncExternalStore(
    subscribeSceneMediaVideos,
    () => getSceneMediaVideo(sceneId, elementId),
    () => getSceneMediaVideo(sceneId, elementId)
  );
}

function useVideoSnapshot(video: HTMLVideoElement | null) {
  const [snapshot, setSnapshot] = React.useState({
    playing: false,
    currentTime: 0,
    duration: 0,
    playbackRate: 1,
    loop: false
  });

  React.useEffect(() => {
    if (!video) return;
    const sync = () => {
      setSnapshot(previous => {
        const next = {
          playing: !video.paused && !video.ended,
          currentTime: Number.isFinite(video.currentTime) ? video.currentTime : 0,
          duration: Number.isFinite(video.duration) ? video.duration : 0,
          playbackRate: video.playbackRate || 1,
          loop: video.loop
        };
        return previous.playing === next.playing &&
          previous.currentTime === next.currentTime &&
          previous.duration === next.duration &&
          previous.playbackRate === next.playbackRate &&
          previous.loop === next.loop
          ? previous
          : next;
      });
    };
    const events = [
      'play',
      'pause',
      'playing',
      'timeupdate',
      'loadedmetadata',
      'durationchange',
      'ratechange',
      'seeked',
      'ended',
      'emptied'
    ];
    events.forEach(event => video.addEventListener(event, sync));
    sync();
    const timer = window.setInterval(sync, 250);
    return () => {
      window.clearInterval(timer);
      events.forEach(event => video.removeEventListener(event, sync));
    };
  }, [video]);

  return [snapshot, setSnapshot] as const;
}

const SceneMediaInfo: React.FC<{
  sceneId: string;
  elementId: string;
  name: string;
  showName: boolean;
}> = ({ sceneId, elementId, name, showName }) => {
  const video = useSceneMediaVideo(sceneId, elementId);
  const [state] = useVideoSnapshot(video);
  return (
    <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap text-[11px] leading-none text-white">
      {showName && <span className="max-w-[140px] truncate text-white/65">{name}</span>}
      <span className="tabular-nums font-medium">
        {formatTime(state.currentTime)} / {formatTime(state.duration)}
      </span>
    </span>
  );
};

const SceneMediaRow: React.FC<{
  sceneId: string;
  elementId: string;
  name: string;
}> = ({ sceneId, elementId, name }) => {
  const video = useSceneMediaVideo(sceneId, elementId);
  const [state, setState] = useVideoSnapshot(video);
  const duration = state.duration;
  const disabled = !video;

  const play = () => {
    if (!video) return;
    if (video.ended || (duration > 0 && video.currentTime >= duration)) video.currentTime = 0;
    void video.play().catch(() => {});
  };
  const togglePlay = () => {
    if (!video) return;
    if (video.paused || video.ended) play();
    else video.pause();
  };
  const restart = () => {
    if (!video) return;
    video.currentTime = 0;
    void video.play().catch(() => {});
  };
  const seekBy = (seconds: number) => {
    if (!video) return;
    const max = duration || video.duration || 0;
    video.currentTime = Math.max(0, Math.min(max, video.currentTime + seconds));
  };

  return (
    <div
      className="flex shrink-0 items-center gap-1 whitespace-nowrap"
      aria-label={`Media controls for ${name}`}
      data-live-media-source
    >
      <button
        type="button"
        className={iconButton}
        onClick={() => seekBy(-5)}
        disabled={disabled}
        title="Back 5 seconds"
        aria-label={`Back 5 seconds: ${name}`}
      >
        <SkipBack size={12} />
      </button>
      <button
        type="button"
        className={iconButton}
        onClick={togglePlay}
        disabled={disabled}
        title={state.playing ? 'Pause live media' : 'Play live media'}
        aria-label={`${state.playing ? 'Pause' : 'Play'} ${name}`}
      >
        {state.playing ? <Pause size={12} /> : <Play size={12} />}
      </button>
      <button
        type="button"
        className={iconButton}
        onClick={restart}
        disabled={disabled}
        title="Restart live media"
        aria-label={`Restart ${name}`}
      >
        <RotateCcw size={12} />
      </button>
      <button
        type="button"
        className={iconButton}
        onClick={() => seekBy(5)}
        disabled={disabled}
        title="Forward 5 seconds"
        aria-label={`Forward 5 seconds: ${name}`}
      >
        <SkipForward size={12} />
      </button>
      <div className="relative flex h-5 w-32 shrink-0 items-center">
        <div className="h-1 w-full overflow-hidden rounded-full bg-white/20">
          <div
            className="h-full rounded-full bg-white/85"
            style={{ width: `${duration > 0 ? Math.min(100, (state.currentTime / duration) * 100) : 0}%` }}
          />
        </div>
        <input
          type="range"
          min={0}
          max={duration || 1}
          step={0.05}
          value={Math.min(state.currentTime, duration || state.currentTime)}
          disabled={disabled || duration <= 0}
          onChange={event => {
            if (!video) return;
            const time = Number(event.target.value);
            video.currentTime = time;
            setState(previous => ({ ...previous, currentTime: time }));
          }}
          aria-label={`Position for ${name}`}
          className="absolute inset-0 h-5 w-full cursor-pointer opacity-0 disabled:cursor-default"
        />
      </div>
      <select
        value={String(state.playbackRate)}
        onChange={event => {
          if (!video) return;
          const rate = Number(event.target.value);
          if (Number.isFinite(rate) && rate > 0) video.playbackRate = rate;
        }}
        disabled={disabled}
        aria-label={`Playback speed for ${name}`}
        className="h-5 shrink-0 rounded-sm border border-white/15 bg-black/50 px-0.5 text-[10px] text-white outline-none disabled:opacity-40"
      >
        {RATES.map(rate => (
          <option key={rate} value={String(rate)}>
            {rate}x
          </option>
        ))}
      </select>
      <button
        type="button"
        className={`${iconButton} ${state.loop ? 'bg-white/20 text-white' : ''}`}
        onClick={() => {
          if (video) video.loop = !video.loop;
        }}
        disabled={disabled}
        title="Loop live media"
        aria-label={`Loop ${name}`}
        aria-pressed={state.loop}
      >
        <Repeat size={12} />
      </button>
    </div>
  );
};

/**
 * Canvas overlay for the scene currently on air. It renders only when the live
 * scene contains visible media: duration info sits at the top, and one compact
 * transport strip sits at the bottom.
 */
export const LiveSceneMediaControls: React.FC<{ scene: SceneDocument | null }> = ({ scene }) => {
  const media = getLiveSceneMediaElements(scene);
  if (!scene || media.length === 0) return null;
  const showNames = media.length > 1;
  return (
    <div
      className="pointer-events-none absolute inset-0 z-40 text-white"
      data-live-scene-media-controls
    >
      <div className="absolute left-1/2 top-2 flex max-w-[calc(100%-1rem)] -translate-x-1/2 items-center gap-2 overflow-hidden whitespace-nowrap rounded-full border border-white/15 bg-black/70 px-2.5 py-1 shadow-sm">
        {media.map(element => (
          <SceneMediaInfo
            key={`${scene.id}:${element.id}`}
            sceneId={scene.id}
            elementId={element.id}
            name={element.name || 'Media'}
            showName={showNames}
          />
        ))}
      </div>
      <div className="pointer-events-auto absolute bottom-2 left-1/2 flex max-w-[calc(100%-1rem)] -translate-x-1/2 flex-nowrap items-center gap-1.5 overflow-x-auto rounded-md border border-white/15 bg-black/70 px-1.5 py-1 shadow-sm">
        {media.map((element, index) => (
          <React.Fragment key={`${scene.id}:${element.id}`}>
            {index > 0 && <span aria-hidden className="h-4 w-px shrink-0 bg-white/15" />}
            <SceneMediaRow
              sceneId={scene.id}
              elementId={element.id}
              name={element.name || 'Media'}
            />
          </React.Fragment>
        ))}
      </div>
    </div>
  );
};
