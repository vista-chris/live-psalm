import { afterEach, describe, expect, it, vi } from 'vitest';

const originalLocalStorage = (globalThis as { localStorage?: unknown }).localStorage;
const originalWindow = (globalThis as { window?: unknown }).window;

function storageMock(initial: Record<string, string> = {}) {
  const store = new Map<string, string>(Object.entries(initial));
  return {
    store,
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, String(value)),
    removeItem: (key: string) => void store.delete(key),
    clear: () => store.clear(),
    key: (index: number) => [...store.keys()][index] ?? null,
    get length() {
      return store.size;
    }
  };
}

afterEach(() => {
  vi.resetModules();
  vi.unstubAllGlobals();
  if (originalLocalStorage === undefined) {
    delete (globalThis as { localStorage?: unknown }).localStorage;
  } else {
    Object.defineProperty(globalThis, 'localStorage', {
      value: originalLocalStorage,
      configurable: true
    });
  }
  if (originalWindow === undefined) {
    delete (globalThis as { window?: unknown }).window;
  } else {
    Object.defineProperty(globalThis, 'window', { value: originalWindow, configurable: true });
  }
});

describe('Bible custom storage recovery', () => {
  it('heals polluted custom-bible records and keeps NKJV passages available', async () => {
    const storage = storageMock({
      live_psalms_custom_bibles_v1: JSON.stringify([
        { id: 'bible-eng-nkjv', name: 'New King James Version', abbreviation: 'NKJV', books: {} },
        {
          id: 'bible-test-import',
          name: 'Test Import',
          abbreviation: 'TST',
          books: { Luke: { 20: { 1: 'Test verse' } } }
        }
      ])
    });
    Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true });
    const { StorageService } = await import('../src/services/storage');

    const imported = StorageService.getImportedBibles();
    expect(imported.map(bible => bible.id)).toEqual(['bible-test-import']);
    expect(JSON.parse(storage.getItem('live_psalms_custom_bibles_v1') || '[]')).toHaveLength(1);

    const nkjv = await StorageService.loadBibleById('bible-eng-nkjv');
    expect(Object.keys(nkjv?.books || {}).length).toBeGreaterThan(0);
    const luke = await StorageService.queryBibleAsync('Luke', 20, 1, 999, 'bible-eng-nkjv');
    expect(luke?.verses.length).toBe(47);
  });

  it('deletes only an imported Bible and clears its loaded cache', async () => {
    const storage = storageMock();
    Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true });
    const { StorageService } = await import('../src/services/storage');
    const custom = {
      id: 'bible-test-import',
      name: 'Test Import',
      abbreviation: 'TST',
      books: { Luke: { 20: { 1: 'Test verse one', 2: 'Test verse two' } } }
    };
    expect(StorageService.saveCustomBible(custom)).toBe(true);
    expect(StorageService.getImportedBibles()).toHaveLength(1);
    expect((await StorageService.loadBibleById(custom.id))?.id).toBe(custom.id);
    expect((await StorageService.queryBibleAsync('Luke', 20, 1, 999, custom.id))?.verses).toHaveLength(2);

    expect(StorageService.deleteImportedBible(custom.id)).toBe(true);
    expect(StorageService.getImportedBibles()).toHaveLength(0);
    expect(StorageService.getCustomBibles().some(bible => bible.id === custom.id)).toBe(false);
    expect(await StorageService.loadBibleById(custom.id)).toBeNull();
  });

  it('does not emit a church-profile update when unrelated settings are saved', async () => {
    const storage = storageMock();
    Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true });
    const events: string[] = [];
    Object.defineProperty(globalThis, 'window', {
      value: { dispatchEvent: (event: Event) => events.push(event.type) },
      configurable: true
    });
    const { StorageService } = await import('../src/services/storage');
    const profile = StorageService.getChurchProfile();
    const settings = { churchProfile: profile };

    StorageService.saveSettings(settings);
    expect(events).not.toContain('church-profile-updated');

    StorageService.saveSettings({ ...settings, slideTranslationBehavior: 'entire_chapter' });
    expect(events).not.toContain('church-profile-updated');

    StorageService.saveSettings({
      ...settings,
      churchProfile: { ...profile, name: 'Changed Church' }
    });
    expect(events).toContain('church-profile-updated');
  });

  it('keeps preloaded translations visible in the library and can remove one', async () => {
    const storage = storageMock();
    Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true });
    const { StorageService } = await import('../src/services/storage');
    const before = StorageService.getCustomBibles();
    const manifest = StorageService.getPreloadedManifestList();
    expect(before.length).toBeGreaterThan(1);
    const target = manifest[manifest.length - 1];

    expect(StorageService.deleteImportedBible(target.id)).toBe(true);
    expect(StorageService.getCustomBibles().some(bible => bible.id === target.id)).toBe(false);
    expect(StorageService.getPreloadedManifestList().some(bible => bible.id === target.id)).toBe(false);
    expect(StorageService.getCustomBibles().length).toBe(before.length - 1);
  });
});
