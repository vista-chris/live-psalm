/**
 * Electron IPC access for the renderer.
 *
 * The renderer runs sandboxed with contextIsolation, so Node's `require` is
 * not available.  `electron/preload.cjs` exposes a small, allow-listed IPC
 * surface on `window.livePsalms`.  The legacy `window.require` path is kept
 * only so the same bundle still runs in a plain browser tab or the older
 * dev setup; it returns null when Electron is not present.
 */

/* eslint-disable @typescript-eslint/no-explicit-any */
export interface ElectronIpc {
  send(channel: string, ...args: any[]): void;
  invoke<T = any>(channel: string, ...args: any[]): Promise<T>;
  on(channel: string, listener: (...args: any[]) => void): void;
  removeListener(channel: string, listener: (...args: any[]) => void): void;
}

interface LivePsalmsBridge {
  platform?: string;
  ipc?: ElectronIpc;
}

export function getElectronIpc(): ElectronIpc | null {
  if (typeof window === 'undefined') return null;
  const bridge = (window as unknown as { livePsalms?: LivePsalmsBridge }).livePsalms;
  if (bridge?.ipc) return bridge.ipc;
  // Legacy fallback: only reachable when contextIsolation is disabled.
  try {
    const legacy = (window as unknown as { require?: (module: string) => unknown }).require;
    const electron = legacy?.('electron') as { ipcRenderer?: ElectronIpc } | undefined;
    if (electron?.ipcRenderer) return electron.ipcRenderer;
  } catch {
    /* not running inside Electron */
  }
  return null;
}

export function isElectron(): boolean {
  return getElectronIpc() !== null;
}
