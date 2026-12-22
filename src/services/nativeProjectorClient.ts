import { getElectronIpc } from './electronBridge';
import { getActiveScene, sceneLibrary } from '../scene/store';
import { buildNativeSceneProtocol, type NativeSceneProtocol } from './nativeRendererProtocol';

let nativeProjectorOpen = false;
const stateListeners = new Set<() => void>();

function setNativeProjectorOpen(open: boolean) {
  if (nativeProjectorOpen === open) return;
  nativeProjectorOpen = open;
  stateListeners.forEach(listener => listener());
}

export function isNativeProjectorOpen(): boolean {
  return nativeProjectorOpen;
}

export function subscribeNativeProjectorState(listener: () => void): () => void {
  stateListeners.add(listener);
  return () => {
    stateListeners.delete(listener);
  };
}

function protocolForActiveScene(): NativeSceneProtocol {
  const scene = getActiveScene(sceneLibrary.get());
  if (!scene) return { supported: false, lines: [], reason: 'No live scene is selected.' };
  return buildNativeSceneProtocol(scene);
}

/**
 * Pushes the live scene into the native renderer. Native-supported scenes are
 * rendered once into the shared program texture; unsupported scenes close the
 * native projector rather than showing a stale or partial program.
 */
export async function syncNativeProjectorScene(): Promise<{ success: boolean; reason?: string }> {
  const ipc = getElectronIpc();
  if (!ipc) return { success: false, reason: 'Native projector needs the desktop app.' };
  const protocol = protocolForActiveScene();
  if (!protocol.supported) {
    if (nativeProjectorOpen) await closeNativeProgramProjectors();
    return { success: false, reason: protocol.reason || 'This scene is not supported by the native renderer yet.' };
  }
  const result = await ipc.invoke('native-renderer-scene', protocol.lines);
  if (!result?.success) return { success: false, reason: result?.error || 'Native scene update failed.' };
  return { success: true };
}

/** Opens one native D3D11 projector for the live program on the chosen display. */
export async function openNativeProgramProjector(displayId?: string): Promise<{ projection: any }> {
  const ipc = getElectronIpc();
  if (!ipc) throw new Error('Native projector needs the desktop app.');
  const synced = await syncNativeProjectorScene();
  if (!synced.success) throw new Error(synced.reason || 'This scene is not supported by the native renderer yet.');
  const added = await ipc.invoke('native-renderer-projector-add', { displayId: displayId || 'auto' });
  if (!added?.success) throw new Error(added?.error || 'Could not create the native projector window.');
  await ipc.invoke('native-renderer-present');
  setNativeProjectorOpen(true);
  return { projection: added.projector };
}

export async function closeNativeProgramProjectors(): Promise<void> {
  const ipc = getElectronIpc();
  if (ipc) {
    await ipc.invoke('native-renderer-projector-clear').catch(() => {});
    await ipc.invoke('native-renderer-stop').catch(() => {});
  }
  setNativeProjectorOpen(false);
}

/** Called once by App while native projection is open; tracks live scene changes. */
export function startNativeSceneSync(): () => void {
  return sceneLibrary.subscribe(() => {
    if (!nativeProjectorOpen) return;
    void syncNativeProjectorScene().catch(error => {
      console.warn('Native projector scene sync failed', error);
      void closeNativeProgramProjectors();
    });
  });
}
