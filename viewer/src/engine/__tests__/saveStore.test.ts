import { describe, expect, test } from 'bun:test';
import {
  MemoryStorage,
  SAVE_FORMAT_VERSION,
  SaveStore,
  isValidMetaSaveV1,
} from '../saveStore';

describe('SaveStore (*.save.json v1 isolation & round-trip)', () => {
  test('returns default v1 save when storage is empty and persists mutations', () => {
    let clock = 1000;
    const storage = new MemoryStorage();
    const store = new SaveStore({ storage, profileId: 'alice', clockMs: () => ++clock });

    const initial = store.load();
    expect(initial.format_version).toBe(SAVE_FORMAT_VERSION);
    expect(initial.profile_id).toBe('alice');
    expect(initial.settings.muted).toBe(false);
    expect(initial.settings.presenter_preference).toBe('auto');

    store.updateSettings({ muted: true, presenter_preference: 'webgl2', sfx_gain: 0.55 });
    store.unlockItem('pulse_carbine_mk2');
    store.unlockItem('alpha_charm');
    store.recordLevelClear('floor_01_hub', 520);
    store.recordLevelClear('floor_01_hub', 610); // slower run must NOT overwrite best
    store.recordLevelClear('floor_01_hub', 480); // faster run updates best

    const loaded = store.load();
    expect(loaded.settings.muted).toBe(true);
    expect(loaded.settings.presenter_preference).toBe('webgl2');
    expect(loaded.settings.sfx_gain).toBeCloseTo(0.55, 5);
    expect(loaded.progression.unlocked_items).toEqual(['alpha_charm', 'pulse_carbine_mk2']);
    expect(loaded.progression.completed_levels.floor_01_hub).toBe(true);
    expect(loaded.progression.best_clear_ticks.floor_01_hub).toBe(480);
  });

  test('round-trips JSON export/import and rejects forbidden simulation hash keys', () => {
    const storeA = new SaveStore({ storage: new MemoryStorage(), clockMs: () => 5000 });
    storeA.updateSettings({ bgm_gain: 0.3, locale: 'zh-CN', key_rebinds: { dash: 'ShiftLeft' } });
    const exported = storeA.exportJson();

    const storeB = new SaveStore({ storage: new MemoryStorage(), clockMs: () => 6000 });
    const imported = storeB.importJson(exported);
    expect(imported.settings.bgm_gain).toBeCloseTo(0.3, 5);
    expect(imported.settings.locale).toBe('zh-CN');
    expect(imported.settings.key_rebinds.dash).toBe('ShiftLeft');

    // Enforce strict separation from simulation BLAKE3 hashes.
    const contaminated = JSON.stringify({
      ...JSON.parse(exported),
      state_hash: 'df2e0985b86b6a3b4e1a829d04e71067440359dba5365732daa2f49d376021fd',
    });
    expect(isValidMetaSaveV1(JSON.parse(contaminated))).toBe(false);
    expect(() => storeB.importJson(contaminated)).toThrow();
  });

  test('recovers safely from corrupted storage JSON and reset clears entry', () => {
    const storage = new MemoryStorage();
    const store = new SaveStore({ storage, clockMs: () => 42 });
    storage.setItem(store.getStorageKey(), '{not-valid-json');

    const recovered = store.load();
    expect(recovered.format_version).toBe(1);
    expect(recovered.settings.presenter_preference).toBe('auto');

    store.updateSettings({ muted: true });
    store.reset();
    expect(store.load().settings.muted).toBe(false);
  });
});
