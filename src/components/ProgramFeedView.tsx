/**
 * Program feed view — an output that displays the shared composite instead of
 * re-rendering the scene itself.
 *
 * In Electron the WebRTC receiver decodes the control window's existing
 * broadcast canvas as a live video track, so displays stay on the live edge
 * with no JPEG encode/decode queue. Browser/network displays read the host's
 * MJPEG endpoint directly.
 */

import React from 'react';
import { getElectronIpc } from '../services/electronBridge';
import { connectProgramMirrorReceiver } from '../services/programMirrorWebRtc';

type FeedStatus = 'waiting' | 'live' | 'error';

export const ProgramFeedView: React.FC<{ hideWaiting?: boolean }> = ({ hideWaiting = false }) => {
  const videoRef = React.useRef<HTMLVideoElement | null>(null);
  const [status, setStatus] = React.useState<FeedStatus>('waiting');
  const ipc = getElectronIpc();

  /** Browser/network displays read the host stream directly. */
  const feedUrl = React.useMemo(() => {
    if (ipc) return null;
    try {
      const token = new URLSearchParams(window.location.search).get('token') || '';
      return `/api/program-feed${token ? `?token=${encodeURIComponent(token)}` : ''}`;
    } catch {
      return '/api/program-feed';
    }
  }, [ipc]);

  React.useEffect(() => {
    if (!ipc) return;
    const video = videoRef.current;
    if (!video) return;
    return connectProgramMirrorReceiver(video, next => {
      setStatus(previous => (previous === next ? previous : next));
    });
  }, [ipc]);

  if (feedUrl) {
    return (
      <img
        src={feedUrl}
        alt=""
        className="h-screen w-screen bg-black object-contain"
        onLoad={() => setStatus('live')}
        onError={() => setStatus('error')}
      />
    );
  }

  return (
    <div
      className={`relative h-screen w-screen overflow-hidden ${
        hideWaiting && status !== 'live' ? 'bg-transparent' : 'bg-black'
      }`}
    >
      <video
        ref={videoRef}
        autoPlay
        muted
        playsInline
        preload="auto"
        onLoadedMetadata={() => {
          void videoRef.current?.play().catch(() => {});
        }}
        className={`h-full w-full object-contain ${
          hideWaiting && status !== 'live' ? 'opacity-0' : 'opacity-100'
        }`}
      />
      {!hideWaiting && status !== 'live' && (
        <div className="absolute inset-0 flex items-center justify-center text-sm text-white/50">
          {status === 'error' ? 'Program feed unavailable' : 'Waiting for program…'}
        </div>
      )}
    </div>
  );
};
