/**
 * Isolated `*.save.json` v1 meta persistence adapter (ADR-0009 §6.2).
 *
 * Explicit invariant: meta saves NEVER enter `aetheria-ecs` tick snapshots or `BLAKE3`
 * simulation hashes. They store only user settings, audio bus gains, key rebinds,
 * unlocked items, and best clear times.
 */

import type { PresenterPreference } from './presenter';

export const SAVE_FORMAT_VERSION = 1;
export const DEFAULT_SAVE_KEY = 'aetheria.meta.save.json';

export interface SaveSettingsV1 {
  muted: boolean;
  presenter_preference: PresenterPreference;
  master_gain: number;
  bgm_gain: number;
  sfx_gain: number;
  ui_gain: number;
  locale: string;
  key_rebinds: Record<string, string>;
}

export interface SaveProgressionV1 {
  unlocked_items: string[];
  completed_levels: Record<string, boolean>;
  best_clear_ticks: Record<string, number>;
}

export interface MetaSaveV1 {
  format_version: 1;
  profile_id: string;
  updated_at_ms: number;
  settings: SaveSettingsV1;
  progression: SaveProgressionV1;
}

export interface KeyValueStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

/** Deterministic in-memory storage fallback for Node/Bun tests and restricted browsers. */
export class MemoryStorage implements KeyValueStorage {
  private readonly map = new Map<string, string>();

  getItem(key: string): string | null {
    return this.map.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    this.map.set(key, value);
  }

  removeItem(key: string): void {
    this.map.delete(key);
  }
}

export function createDefaultMetaSave(profileId = 'default', nowMs = 0): MetaSaveV1 {
  return {
    format_version: SAVE_FORMAT_VERSION,
    profile_id: profileId,
    updated_at_ms: nowMs,
    settings: {
      muted: false,
      presenter_preference: 'auto',
      master_gain: 1.0,
      bgm_gain: 0.7,
      sfx_gain: 0.9,
      ui_gain: 0.8,
      locale: 'en',
      key_rebinds: {},
    },
    progression: {
      unlocked_items: [],
      completed_levels: {},
      best_clear_ticks: {},
    },
  };
}

const VALID_PRESENTER_PREFS = new Set<PresenterPreference>(['auto', 'webgpu', 'webgl2', 'cpu']);

/** Forbidden simulation-state keys rejected to enforce strict hash isolation. */
const FORBIDDEN_SIM_KEYS = new Set([
  'state_hash',
  'blake3',
  'world_snapshot',
  'ecs_snapshot',
  'tick_snapshot',
]);

function clampGain(v: unknown, fallback: number): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return fallback;
  return Math.min(2, Math.max(0, v));
}

export function isValidMetaSaveV1(value: unknown): value is MetaSaveV1 {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const root = value as Record<string, unknown>;
  for (const forbidden of FORBIDDEN_SIM_KEYS) {
    if (forbidden in root) return false;
  }
  if (root.format_version !== SAVE_FORMAT_VERSION) return false;
  if (typeof root.profile_id !== 'string' || !root.profile_id.trim()) return false;
  if (typeof root.updated_at_ms !== 'number' || !Number.isFinite(root.updated_at_ms)) return false;
  if (!root.settings || typeof root.settings !== 'object') return false;
  if (!root.progression || typeof root.progression !== 'object') return false;
  return true;
}

function normalizeMetaSaveV1(raw: MetaSaveV1): MetaSaveV1 {
  const defaults = createDefaultMetaSave(raw.profile_id, raw.updated_at_ms);
  const s = raw.settings as Partial<SaveSettingsV1>;
  const p = raw.progression as Partial<SaveProgressionV1>;

  const pref: PresenterPreference =
    s.presenter_preference && VALID_PRESENTER_PREFS.has(s.presenter_preference)
      ? s.presenter_preference
      : defaults.settings.presenter_preference;

  const keyRebinds: Record<string, string> = {};
  if (s.key_rebinds && typeof s.key_rebinds === 'object') {
    for (const [k, v] of Object.entries(s.key_rebinds)) {
      if (typeof v === 'string') keyRebinds[k] = v;
    }
  }

  const unlockedSet = new Set<string>();
  if (Array.isArray(p.unlocked_items)) {
    for (const item of p.unlocked_items) {
      if (typeof item === 'string' && item.trim()) unlockedSet.add(item);
    }
  }

  const completedLevels: Record<string, boolean> = {};
  if (p.completed_levels && typeof p.completed_levels === 'object') {
    for (const [lvl, done] of Object.entries(p.completed_levels)) {
      if (typeof done === 'boolean') completedLevels[lvl] = done;
    }
  }

  const bestClearTicks: Record<string, number> = {};
  if (p.best_clear_ticks && typeof p.best_clear_ticks === 'object') {
    for (const [lvl, ticks] of Object.entries(p.best_clear_ticks)) {
      if (typeof ticks === 'number' && Number.isFinite(ticks) && ticks >= 0) {
        bestClearTicks[lvl] = Math.floor(ticks);
      }
    }
  }

  return {
    format_version: SAVE_FORMAT_VERSION,
    profile_id: raw.profile_id.trim(),
    updated_at_ms: Math.floor(raw.updated_at_ms),
    settings: {
      muted: typeof s.muted === 'boolean' ? s.muted : defaults.settings.muted,
      presenter_preference: pref,
      master_gain: clampGain(s.master_gain, defaults.settings.master_gain),
      bgm_gain: clampGain(s.bgm_gain, defaults.settings.bgm_gain),
      sfx_gain: clampGain(s.sfx_gain, defaults.settings.sfx_gain),
      ui_gain: clampGain(s.ui_gain, defaults.settings.ui_gain),
      locale: typeof s.locale === 'string' && s.locale.trim() ? s.locale.trim() : 'en',
      key_rebinds: keyRebinds,
    },
    progression: {
      unlocked_items: Array.from(unlockedSet).sort(),
      completed_levels: completedLevels,
      best_clear_ticks: bestClearTicks,
    },
  };
}

function defaultBrowserStorage(): KeyValueStorage {
  try {
    if (typeof window !== 'undefined' && window.localStorage) {
      return window.localStorage;
    }
  } catch {
    // Privacy mode / blocked localStorage.
  }
  return new MemoryStorage();
}

export class SaveStore {
  private readonly storage: KeyValueStorage;
  private readonly key: string;
  private readonly profileId: string;
  private readonly clockMs: () => number;

  constructor(options?: {
    storage?: KeyValueStorage;
    key?: string;
    profileId?: string;
    clockMs?: () => number;
  }) {
    this.storage = options?.storage ?? defaultBrowserStorage();
    this.key = options?.key ?? DEFAULT_SAVE_KEY;
    this.profileId = options?.profileId ?? 'default';
    this.clockMs = options?.clockMs ?? (() => Date.now());
  }

  getStorageKey(): string {
    return this.key;
  }

  load(): MetaSaveV1 {
    try {
      const raw = this.storage.getItem(this.key);
      if (!raw) return createDefaultMetaSave(this.profileId, 0);
      const parsed: unknown = JSON.parse(raw);
      if (!isValidMetaSaveV1(parsed)) {
        return createDefaultMetaSave(this.profileId, 0);
      }
      return normalizeMetaSaveV1(parsed);
    } catch {
      return createDefaultMetaSave(this.profileId, 0);
    }
  }

  save(next: MetaSaveV1): MetaSaveV1 {
    const normalized = normalizeMetaSaveV1({
      ...next,
      format_version: SAVE_FORMAT_VERSION,
      updated_at_ms: this.clockMs(),
    });
    this.storage.setItem(this.key, JSON.stringify(normalized, null, 2));
    return normalized;
  }

  updateSettings(patch: Partial<SaveSettingsV1>): MetaSaveV1 {
    const current = this.load();
    return this.save({
      ...current,
      settings: {
        ...current.settings,
        ...patch,
      },
    });
  }

  unlockItem(itemId: string): MetaSaveV1 {
    const current = this.load();
    const items = new Set(current.progression.unlocked_items);
    items.add(itemId);
    return this.save({
      ...current,
      progression: {
        ...current.progression,
        unlocked_items: Array.from(items).sort(),
      },
    });
  }

  recordLevelClear(levelId: string, clearTicks: number): MetaSaveV1 {
    const current = this.load();
    const cleanTicks = Math.max(0, Math.floor(clearTicks));
    const prevBest = current.progression.best_clear_ticks[levelId];
    const nextBest = prevBest === undefined ? cleanTicks : Math.min(prevBest, cleanTicks);
    return this.save({
      ...current,
      progression: {
        ...current.progression,
        completed_levels: {
          ...current.progression.completed_levels,
          [levelId]: true,
        },
        best_clear_ticks: {
          ...current.progression.best_clear_ticks,
          [levelId]: nextBest,
        },
      },
    });
  }

  exportJson(): string {
    return JSON.stringify(this.load(), null, 2);
  }

  importJson(raw: string): MetaSaveV1 {
    const parsed: unknown = JSON.parse(raw);
    if (!isValidMetaSaveV1(parsed)) {
      throw new Error('Invalid *.save.json v1 payload (or contains forbidden simulation hash keys)');
    }
    return this.save(parsed);
  }

  reset(): void {
    this.storage.removeItem(this.key);
  }
}
