/**
 * Program feed view — an output that displays the shared composite instead of
 * re-rendering the scene itself.
 *
 * In Electron the frames arrive over IPC (no extra network hop).  In a plain
 * browser or a network display it falls back to the host's MJPEG endpoint, so
 * one tablet stream replaces a camera pull per client.
 */

import React from 'react';
import { getElectronIpc } from '../services/electronBridge';

type FeedStatus = 'waiting' | 'live' | 'error';

export const ProgramFeedView: React.FC<{ hideWaiting?: boolean }> = ({ hideWaiting = false }) => {
  const canvasRef = React.useRef<HTMLCanvasElement | null>(null);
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
    let disposed = false;
    let drawing = false;
    let rawSeen = false;

    const draw = async (bytes: Uint8Array) => {
      if (drawing || disposed || rawSeen) return;
      drawing = true;
      try {
        const copy = new Uint8Array(bytes.byteLength);
        copy.set(bytes);
        const bitmap = await createImageBitmap(new Blob([copy], { type: 'image/jpeg' }));
        const canvas = canvasRef.current;
        if (canvas && !disposed) {
          if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) {
            canvas.width = bitmap.width;
            canvas.height = bitmap.height;
          }
          const context = canvas.getContext('2d', { alpha: false });
          if (context) {
            context.drawImage(bitmap, 0, 0);
            setStatus(previous => (previous === 'live' ? previous : 'live'));
          }
        }
        bitmap.close();
      } catch {
        /* a torn or undecodable frame is not fatal; the next one replaces it */
      } finally {
        drawing = false;
      }
    };

    const onFrame = (bytes: Uint8Array) => {
      void draw(bytes);
    };

    const onRawFrame = (bytes: Uint8Array | ArrayBuffer, _seq: number, width: number, height: number) => {
      if (disposed) return;
      const canvas = canvasRef.current;
      const w = Number(width);
      const h = Number(height);
      const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes as ArrayBuffer);
      if (!canvas || !w || !h || view.byteLength < w * h * 4) return;
      try {
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
        }
        const context = canvas.getContext('2d', { alpha: false });
        if (!context) return;
        const pixels = new Uint8ClampedArray(view.buffer as ArrayBuffer, view.byteOffset, w * h * 4);
        context.putImageData(new ImageData(pixels, w, h), 0, 0);
        rawSeen = true;
        setStatus(previous => (previous === 'live' ? previous : 'live'));
      } catch {
        /* a torn frame is not fatal; the next raw frame replaces it */
      }
    };

    ipc.on('program-frame-raw', onRawFrame);
    ipc.on('program-frame', onFrame);
    void ipc.invoke('program-feed-subscribe').catch(() => {
      if (!disposed) setStatus('error');
    });

    const unsubscribe = () => {
      try {
        ipc.send('program-feed-unsubscribe');
      } catch {
        /* window already going away */
      }
    };
    window.addEventListener('beforeunload', unsubscribe);

    return () => {
      disposed = true;
      ipc.removeListener('program-frame-raw', onRawFrame);
      ipc.removeListener('program-frame', onFrame);
      window.removeEventListener('beforeunload', unsubscribe);
      unsubscribe();
    };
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
      <canvas
        ref={canvasRef}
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
