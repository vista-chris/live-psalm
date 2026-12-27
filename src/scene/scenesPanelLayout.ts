/** Persisted height for the operator Scenes drawer. */
export const SCENES_PANEL_HEIGHT_KEY = 'live_psalms_scenes_dock_height_v1';
export const SCENES_PANEL_DEFAULT_HEIGHT = 300;
export const SCENES_PANEL_MIN_HEIGHT = 160;
export const SCENES_PANEL_MAX_HEIGHT = 720;
/** Keep room for the section jump bar and at least part of the slide grid. */
export const SCENES_PANEL_BOTTOM_RESERVE = 150;

export function clampScenesPanelHeight(
  value: number,
  maxHeight: number = SCENES_PANEL_MAX_HEIGHT
): number {
  const finite = Number.isFinite(value) ? value : SCENES_PANEL_DEFAULT_HEIGHT;
  const upper = Math.max(
    SCENES_PANEL_MIN_HEIGHT,
    Math.min(SCENES_PANEL_MAX_HEIGHT, Number.isFinite(maxHeight) ? maxHeight : SCENES_PANEL_MAX_HEIGHT)
  );
  return Math.round(Math.min(upper, Math.max(SCENES_PANEL_MIN_HEIGHT, finite)));
}

function resolveStorage(storage?: Pick<Storage, 'getItem' | 'setItem'> | null) {
  if (storage) return storage;
  try {
    return typeof localStorage !== 'undefined' ? localStorage : null;
  } catch {
    return null;
  }
}

export function readScenesPanelHeight(
  storage?: Pick<Storage, 'getItem'> | null
): number {
  try {
    const raw = resolveStorage(storage as Pick<Storage, 'getItem' | 'setItem'> | null)?.getItem(
      SCENES_PANEL_HEIGHT_KEY
    );
    if (raw !== null && raw !== undefined) {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) return clampScenesPanelHeight(parsed);
    }
  } catch {
    /* unavailable storage keeps the default */
  }
  return SCENES_PANEL_DEFAULT_HEIGHT;
}

export function saveScenesPanelHeight(
  height: number,
  storage?: Pick<Storage, 'setItem'> | null
): void {
  try {
    resolveStorage(storage as Pick<Storage, 'getItem' | 'setItem'> | null)?.setItem(
      SCENES_PANEL_HEIGHT_KEY,
      String(clampScenesPanelHeight(height))
    );
  } catch {
    /* unavailable storage is fine; the panel still resizes in-session */
  }
}
