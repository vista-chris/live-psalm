import { useEffect, useState } from 'react';

/**
 * The active broadcast output resolution. It follows the stream quality chosen
 * in Broadcast & Streaming Setup, so the scene canvas never renders more pixels
 * than the encoder sends.
 */
export interface BroadcastResolution {
  width: number;
  height: number;
  fps: number;
}

export const BROADCAST_RESOLUTION_EVENT = 'live-psalms-broadcast-resolution-change';

const QUALITY_RESOLUTIONS: Record<string, BroadcastResolution> = {
  '1080p60': { width: 1920, height: 1080, fps: 60 },
  '1080p': { width: 1920, height: 1080, fps: 30 },
  '720p60': { width: 1280, height: 720, fps: 60 },
  '720p': { width: 1280, height: 720, fps: 30 },
  '480p': { width: 854, height: 480, fps: 30 }
};

const DEFAULT_RESOLUTION: BroadcastResolution = { width: 1920, height: 1080, fps: 30 };

/**
 * The shared program canvas normally follows the stream encoder's output
 * resolution. When the livestream feed is mirrored to Audience displays it
 * must stay sharp even if the stream is 720p or 480p, so the canvas is raised
 * to at least 1080p while mirroring is active. The encoder still receives its
 * own target resolution and scales the captured canvas as needed.
 */
export function getBroadcastCanvasResolution(
  resolution: BroadcastResolution,
  mirrorProgram: boolean
): BroadcastResolution {
  if (!mirrorProgram) return { ...resolution };
  const scale = Math.max(1, 1920 / resolution.width, 1080 / resolution.height);
  const even = (value: number) => Math.max(2, Math.round(value / 2) * 2);
  return {
    ...resolution,
    width: even(resolution.width * scale),
    height: even(resolution.height * scale)
  };
}

export function getBroadcastResolution(): BroadcastResolution {
  try {
    const keys = JSON.parse(localStorage.getItem('live_psalms_stream_keys_v1') || '{}');
    const platform = localStorage.getItem('live_psalms_active_stream_platform') || 'youtube';
    const quality = keys?.[platform]?.quality || keys?.youtube?.quality || '1080p';
    return QUALITY_RESOLUTIONS[quality] || DEFAULT_RESOLUTION;
  } catch {
    return DEFAULT_RESOLUTION;
  }
}

export function notifyBroadcastResolutionChange() {
  if (typeof window === 'undefined') return;
  window.dispatchEvent(new Event(BROADCAST_RESOLUTION_EVENT));
}

export function useBroadcastResolution(): BroadcastResolution {
  const [resolution, setResolution] = useState<BroadcastResolution>(() => getBroadcastResolution());

  useEffect(() => {
    const sync = () => setResolution(getBroadcastResolution());
    window.addEventListener(BROADCAST_RESOLUTION_EVENT, sync);
    window.addEventListener('storage', sync);
    sync();
    return () => {
      window.removeEventListener(BROADCAST_RESOLUTION_EVENT, sync);
      window.removeEventListener('storage', sync);
    };
  }, []);

  return resolution;
}
