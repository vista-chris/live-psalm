/**
 * Capture sources for the scene canvas.
 *
 * Desktop capture is main-process only in Electron, so screens and windows are
 * enumerated over IPC; the renderer then asks getUserMedia for the chosen
 * source id. Cameras and microphones use the ordinary device APIs.
 */

import { getElectronIpc } from '../services/electronBridge';

export interface DesktopSource {
  id: string;
  name: string;
  type: 'screen' | 'window';
  thumbnail: string;
}

export async function listDesktopSources(kind: 'screen' | 'window' | 'all' = 'all'): Promise<DesktopSource[]> {
  // The renderer is sandboxed with contextIsolation, so the preload's
  // window.livePsalms bridge is the only IPC path; the old window.require()
  // lookup always returned null and left the source list empty.
  const ipc = getElectronIpc();
  if (!ipc) return [];
  try {
    const result = (await ipc.invoke('get-desktop-sources', kind)) as DesktopSource[] | { error: string };
    return Array.isArray(result) ? result : [];
  } catch {
    return [];
  }
}

export async function captureDesktop(sourceId: string): Promise<MediaStream> {
  if (sourceId === 'wayland-picker') {
    return navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
  }
  try {
    return await navigator.mediaDevices.getUserMedia({
      audio: false,
      video: {
        mandatory: {
          chromeMediaSource: 'desktop',
          chromeMediaSourceId: sourceId
        }
      } as unknown as MediaTrackConstraints
    });
  } catch {
    return navigator.mediaDevices.getDisplayMedia({ video: true, audio: false });
  }
}

export async function listVideoDevices(): Promise<MediaDeviceInfo[]> {
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    return devices.filter(device => device.kind === 'videoinput');
  } catch {
    return [];
  }
}

export async function listAudioDevices(): Promise<MediaDeviceInfo[]> {
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    return devices.filter(device => device.kind === 'audioinput');
  } catch {
    return [];
  }
}
