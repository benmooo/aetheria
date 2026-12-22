/**
 * Full WebAudio backend matching `tables/audio.toml` schema (ADR-0009 §4).
 *
 * Supports mixer buses (`master`, `bgm`, `sfx`, `ui`), gain + pitch jitter,
 * `min_interval_ms` debounce, per-cue `max_voices` + global polyphony cap,
 * 2D spatial distance attenuation + stereo panner, real `decodeAudioData` hook,
 * and procedural oscillator fallback for embedded cues.
 */

import type { PresentationCueRecord } from './types';

export type AudioBus = 'master' | 'bgm' | 'sfx' | 'ui';

export interface AudioBusesSpec {
  master_gain: number;
  bgm_gain: number;
  sfx_gain: number;
  ui_gain: number;
}

export interface AudioCueDef {
  asset: string;
  bus: AudioBus;
  gain: number;
  pitch_jitter: number;
  min_interval_ms: number;
  max_voices: number;
  spatial_falloff_radius: number;
}

export interface BgmTrackDef {
  asset: string;
  bus: AudioBus;
  gain: number;
  looping: boolean;
  crossfade_ms: number;
}

export interface AudioTableSpec {
  buses: AudioBusesSpec;
  cue: Record<string, AudioCueDef>;
  bgm: Record<string, BgmTrackDef>;
}

export type AudioDropReason =
  | 'muted'
  | 'unknown_cue'
  | 'debounced'
  | 'voice_cap'
  | 'global_voice_cap'
  | 'out_of_range'
  | 'zero_gain';

export interface AudioPlayPlan {
  cueId: string;
  assetId: string;
  bus: AudioBus;
  gain: number;
  pitch: number;
  pan: number;
  distance: number;
  attenuation: number;
  nowMs: number;
}

export type AudioPlanOutcome =
  | { kind: 'play'; plan: AudioPlayPlan }
  | { kind: 'drop'; cueId: string; reason: AudioDropReason };

export interface AudioBackendStats {
  played: number;
  droppedMuted: number;
  droppedUnknown: number;
  droppedDebounced: number;
  droppedVoiceCap: number;
  droppedGlobalCap: number;
  droppedOutOfRange: number;
  droppedZeroGain: number;
  activeVoices: number;
}

export interface SpatialAudioResult {
  distance: number;
  attenuation: number;
  pan: number;
}

export const DEFAULT_GLOBAL_MAX_VOICES = 32;
export const DEFAULT_VOICE_DURATION_MS = 220;

export const DEFAULT_AUDIO_TABLE: AudioTableSpec = {
  buses: {
    master_gain: 1.0,
    bgm_gain: 0.7,
    sfx_gain: 0.9,
    ui_gain: 0.8,
  },
  cue: {
    sfx_pulse_fire: {
      asset: 'sfx_pulse_fire',
      bus: 'sfx',
      gain: 0.55,
      pitch_jitter: 0.05,
      min_interval_ms: 35,
      max_voices: 4,
      spatial_falloff_radius: 360,
    },
    sfx_slime_hit: {
      asset: 'sfx_slime_hit',
      bus: 'sfx',
      gain: 0.65,
      pitch_jitter: 0.08,
      min_interval_ms: 40,
      max_voices: 4,
      spatial_falloff_radius: 320,
    },
    sfx_dash: {
      asset: 'sfx_dash',
      bus: 'sfx',
      gain: 0.5,
      pitch_jitter: 0.04,
      min_interval_ms: 80,
      max_voices: 2,
      spatial_falloff_radius: 0,
    },
    sfx_door_open: {
      asset: 'sfx_door_open',
      bus: 'sfx',
      gain: 0.6,
      pitch_jitter: 0.02,
      min_interval_ms: 120,
      max_voices: 2,
      spatial_falloff_radius: 420,
    },
    sfx_pickup: {
      asset: 'sfx_pickup',
      bus: 'sfx',
      gain: 0.55,
      pitch_jitter: 0.03,
      min_interval_ms: 45,
      max_voices: 3,
      spatial_falloff_radius: 0,
    },
    ui_click: {
      asset: 'ui_click',
      bus: 'ui',
      gain: 0.45,
      pitch_jitter: 0.0,
      min_interval_ms: 25,
      max_voices: 2,
      spatial_falloff_radius: 0,
    },
  },
  bgm: {
    bgm_hub: {
      asset: 'bgm_hub',
      bus: 'bgm',
      gain: 0.4,
      looping: true,
      crossfade_ms: 600,
    },
  },
};

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function sanitizeGain(gain: number): number {
  if (!Number.isFinite(gain)) return 0;
  return clamp(gain, 0, 2);
}

/**
 * Matches `aetheria-audio::planner` 2D quadratic attenuation and linear pan math exactly.
 * Returns `null` when the cue lies at or beyond `falloffRadius`.
 */
export function computeSpatialAudio(
  cueX: number,
  cueY: number,
  listenerX: number,
  listenerY: number,
  falloffRadius: number,
): SpatialAudioResult | null {
  if (!Number.isFinite(falloffRadius) || falloffRadius <= 0) {
    return { distance: 0, attenuation: 1, pan: 0 };
  }
  const dx = cueX - listenerX;
  const dy = cueY - listenerY;
  const distance = Math.hypot(dx, dy);
  if (!Number.isFinite(distance) || distance >= falloffRadius) {
    return null;
  }
  const linear = clamp(1 - distance / falloffRadius, 0, 1);
  const attenuation = linear * linear;
  const pan = clamp(dx / falloffRadius, -1, 1);
  return { distance, attenuation, pan };
}

/** Applies presentation-only bipolar pitch jitter in `[0.01, +inf)` matching `aetheria-audio`. */
export function samplePitchJitter(pitchJitter: number, unitRandom: number): number {
  if (!Number.isFinite(pitchJitter) || pitchJitter <= 0) return 1.0;
  const u = clamp(unitRandom, 0, 1);
  const bipolar = u * 2 - 1;
  return Math.max(0.01, 1.0 + bipolar * pitchJitter);
}

export interface WebAudioBackendOptions {
  table?: AudioTableSpec;
  globalMaxVoices?: number;
  defaultVoiceDurationMs?: number;
  /** Injectable PRNG in `[0, 1)` for deterministic unit tests (presentation-only). */
  randomFn?: () => number;
  /** Optional custom `AudioContext` instance (for tests or shared graph). */
  audioContext?: AudioContext | null;
}

export class WebAudioBackend {
  private readonly table: AudioTableSpec;
  private readonly globalMaxVoices: number;
  private readonly defaultVoiceDurationMs: number;
  private readonly randomFn: () => number;

  private ctx: AudioContext | null;
  private busNodes: Partial<Record<AudioBus, GainNode>> = {};
  private decodedAssets = new Map<string, AudioBuffer>();
  private assetDurationsMs = new Map<string, number>();
  private busGains: Record<AudioBus, number>;
  private muted = false;
  private listener: [number, number] = [0, 0];
  private currentBgmTrack: string | null = null;
  private bgmSource: AudioBufferSourceNode | null = null;
  private bgmGainNode: GainNode | null = null;

  private lastPlayedMs = new Map<string, number>();
  private activeVoices = new Map<string, number[]>();
  private stats: Omit<AudioBackendStats, 'activeVoices'> = {
    played: 0,
    droppedMuted: 0,
    droppedUnknown: 0,
    droppedDebounced: 0,
    droppedVoiceCap: 0,
    droppedGlobalCap: 0,
    droppedOutOfRange: 0,
    droppedZeroGain: 0,
  };

  constructor(options: WebAudioBackendOptions = {}) {
    this.table = options.table ?? DEFAULT_AUDIO_TABLE;
    this.globalMaxVoices = options.globalMaxVoices ?? DEFAULT_GLOBAL_MAX_VOICES;
    this.defaultVoiceDurationMs = options.defaultVoiceDurationMs ?? DEFAULT_VOICE_DURATION_MS;
    this.randomFn = options.randomFn ?? Math.random;
    this.ctx = options.audioContext ?? null;
    this.busGains = {
      master: sanitizeGain(this.table.buses.master_gain),
      bgm: sanitizeGain(this.table.buses.bgm_gain),
      sfx: sanitizeGain(this.table.buses.sfx_gain),
      ui: sanitizeGain(this.table.buses.ui_gain),
    };
    if (this.ctx) {
      this.ensureBusGraph(this.ctx);
    }
  }

  getTable(): AudioTableSpec {
    return this.table;
  }

  setMuted(muted: boolean): void {
    this.muted = muted;
    this.syncBusGainNode('master');
  }

  isMuted(): boolean {
    return this.muted;
  }

  setBusGain(bus: AudioBus, gain: number): void {
    this.busGains[bus] = sanitizeGain(gain);
    this.syncBusGainNode(bus);
  }

  getBusGain(bus: AudioBus): number {
    return this.busGains[bus];
  }

  updateListener(x: number, y: number): void {
    this.listener = [Number.isFinite(x) ? x : 0, Number.isFinite(y) ? y : 0];
  }

  getListener(): [number, number] {
    return [this.listener[0], this.listener[1]];
  }

  getCurrentBgm(): string | null {
    return this.currentBgmTrack;
  }

  registerAssetDurationMs(assetId: string, durationMs: number): void {
    if (Number.isFinite(durationMs) && durationMs > 0) {
      this.assetDurationsMs.set(assetId, durationMs);
    }
  }

  /** Decodes and caches real audio bytes via WebAudio `decodeAudioData`. */
  async loadAsset(assetId: string, bytes: ArrayBuffer): Promise<boolean> {
    const ctx = this.ensureContext(true);
    if (!ctx || typeof ctx.decodeAudioData !== 'function') return false;
    const copy = bytes.slice(0);
    const decoded = await ctx.decodeAudioData(copy);
    this.decodedAssets.set(assetId, decoded);
    this.assetDurationsMs.set(assetId, Math.max(1, Math.round(decoded.duration * 1000)));
    return true;
  }

  hasDecodedAsset(assetId: string): boolean {
    return this.decodedAssets.has(assetId);
  }

  pruneExpired(nowMs: number): void {
    for (const [cueId, expiries] of this.activeVoices.entries()) {
      const remaining = expiries.filter((t) => t > nowMs);
      if (remaining.length === 0) {
        this.activeVoices.delete(cueId);
      } else if (remaining.length !== expiries.length) {
        this.activeVoices.set(cueId, remaining);
      }
    }
  }

  private countActiveVoices(nowMs: number): number {
    let total = 0;
    for (const expiries of this.activeVoices.values()) {
      for (const expiry of expiries) {
        if (expiry > nowMs) total += 1;
      }
    }
    return total;
  }

  getStats(nowMs = Date.now()): AudioBackendStats {
    this.pruneExpired(nowMs);
    return {
      ...this.stats,
      activeVoices: this.countActiveVoices(nowMs),
    };
  }

  resetStats(): void {
    this.stats = {
      played: 0,
      droppedMuted: 0,
      droppedUnknown: 0,
      droppedDebounced: 0,
      droppedVoiceCap: 0,
      droppedGlobalCap: 0,
      droppedOutOfRange: 0,
      droppedZeroGain: 0,
    };
    this.lastPlayedMs.clear();
    this.activeVoices.clear();
  }

  /**
   * Pure deterministic gating + spatial mixing planner.
   * Runs identically in headless Bun/Node tests without requiring an `AudioContext`.
   */
  planCue(cue: PresentationCueRecord, nowMs = Date.now()): AudioPlanOutcome {
    this.pruneExpired(nowMs);
    const cueId = cue.cue_id;

    if (this.muted) {
      this.stats.droppedMuted += 1;
      return { kind: 'drop', cueId, reason: 'muted' };
    }

    const def = this.table.cue[cueId];
    if (!def) {
      this.stats.droppedUnknown += 1;
      return { kind: 'drop', cueId, reason: 'unknown_cue' };
    }

    // 1. Debounce gate (`min_interval_ms`).
    const prevMs = this.lastPlayedMs.get(cueId);
    if (def.min_interval_ms > 0 && prevMs !== undefined && nowMs - prevMs < def.min_interval_ms) {
      this.stats.droppedDebounced += 1;
      return { kind: 'drop', cueId, reason: 'debounced' };
    }

    // 2. Global voice cap.
    if (this.countActiveVoices(nowMs) >= this.globalMaxVoices) {
      this.stats.droppedGlobalCap += 1;
      return { kind: 'drop', cueId, reason: 'global_voice_cap' };
    }

    // 3. Per-cue polyphony cap (`max_voices`).
    const cueActive = (this.activeVoices.get(cueId) ?? []).length;
    if (cueActive >= def.max_voices) {
      this.stats.droppedVoiceCap += 1;
      return { kind: 'drop', cueId, reason: 'voice_cap' };
    }

    // 4. Spatial attenuation & stereo pan.
    const spatial = computeSpatialAudio(
      cue.x,
      cue.y,
      this.listener[0],
      this.listener[1],
      def.spatial_falloff_radius,
    );
    if (!spatial) {
      this.stats.droppedOutOfRange += 1;
      return { kind: 'drop', cueId, reason: 'out_of_range' };
    }

    // 5. Effective linear gain (`master * bus * cue.gain * intensity * attenuation`).
    const masterGain = this.busGains.master;
    const busGain = def.bus === 'master' ? 1 : this.busGains[def.bus];
    const intensity = Number.isFinite(cue.intensity) ? clamp(cue.intensity, 0, 2) : 1;
    const effectiveGain = clamp(
      masterGain * busGain * def.gain * intensity * spatial.attenuation,
      0,
      2,
    );
    if (effectiveGain <= 0) {
      this.stats.droppedZeroGain += 1;
      return { kind: 'drop', cueId, reason: 'zero_gain' };
    }

    const pitch = samplePitchJitter(def.pitch_jitter, this.randomFn());
    const durationMs = this.assetDurationsMs.get(def.asset) ?? this.defaultVoiceDurationMs;
    this.lastPlayedMs.set(cueId, nowMs);
    const list = this.activeVoices.get(cueId) ?? [];
    list.push(nowMs + durationMs);
    this.activeVoices.set(cueId, list);
    this.stats.played += 1;

    return {
      kind: 'play',
      plan: {
        cueId,
        assetId: def.asset,
        bus: def.bus,
        gain: effectiveGain,
        pitch,
        pan: spatial.pan,
        distance: spatial.distance,
        attenuation: spatial.attenuation,
        nowMs,
      },
    };
  }

  /** Consumes a batch of `PresentationCue` records and returns the maximum `camera_shake` amplitude. */
  ingest(cues: readonly PresentationCueRecord[], nowMs = Date.now()): number {
    let shake = 0;
    for (const cue of cues) {
      if (cue.cue_id === 'camera_shake') {
        shake = Math.max(shake, Math.min(12, Math.max(0, cue.intensity || 3)));
        continue;
      }
      this.playRecord(cue, nowMs);
    }
    return shake;
  }

  playCue(cueId: string, intensity = 0.5, x = 0, y = 0, nowMs = Date.now()): AudioPlanOutcome {
    return this.playRecord(
      { tick: 0, cue_id: cueId, x, y, intensity },
      nowMs,
    );
  }

  playRecord(cue: PresentationCueRecord, nowMs = Date.now()): AudioPlanOutcome {
    const outcome = this.planCue(cue, nowMs);
    if (outcome.kind === 'play') {
      this.dispatchToWebAudio(outcome.plan);
    }
    return outcome;
  }

  setBgm(trackId: string, crossfadeMs?: number): boolean {
    const def = this.table.bgm[trackId];
    if (!def) return false;
    this.currentBgmTrack = trackId;

    const ctx = this.ensureContext(false);
    if (!ctx) return true;
    const buffer = this.decodedAssets.get(def.asset);
    if (!buffer) return true;

    const fadeSec = Math.max(0, (crossfadeMs ?? def.crossfade_ms) / 1000);
    const now = ctx.currentTime;

    if (this.bgmGainNode && this.bgmSource) {
      const oldGain = this.bgmGainNode;
      const oldSource = this.bgmSource;
      oldGain.gain.cancelScheduledValues(now);
      oldGain.gain.setValueAtTime(oldGain.gain.value, now);
      oldGain.gain.linearRampToValueAtTime(0, now + fadeSec);
      try {
        oldSource.stop(now + fadeSec + 0.05);
      } catch {
        // Already stopped.
      }
    }

    const source = ctx.createBufferSource();
    source.buffer = buffer;
    source.loop = def.looping;
    const trackGain = ctx.createGain();
    trackGain.gain.setValueAtTime(0, now);
    trackGain.gain.linearRampToValueAtTime(clamp(def.gain, 0, 2), now + fadeSec);
    const busNode = this.busNodes[def.bus] ?? ctx.destination;
    source.connect(trackGain).connect(busNode);
    source.start(now);
    this.bgmSource = source;
    this.bgmGainNode = trackGain;
    return true;
  }

  stopAll(): void {
    this.activeVoices.clear();
    if (this.bgmSource) {
      try {
        this.bgmSource.stop();
      } catch {
        // Already stopped.
      }
      this.bgmSource = null;
      this.bgmGainNode = null;
    }
    this.currentBgmTrack = null;
  }

  private ensureContext(allowWhenMuted: boolean): AudioContext | null {
    if ((!allowWhenMuted && this.muted) || typeof window === 'undefined') {
      return this.ctx;
    }
    if (!this.ctx) {
      const AudioCtor =
        window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!AudioCtor) return null;
      this.ctx = new AudioCtor();
      this.ensureBusGraph(this.ctx);
    }
    if (this.ctx.state === 'suspended' && !this.muted) {
      void this.ctx.resume();
    }
    return this.ctx;
  }

  private ensureBusGraph(ctx: AudioContext): void {
    if (this.busNodes.master) return;
    const master = ctx.createGain();
    master.gain.value = this.muted ? 0 : this.busGains.master;
    master.connect(ctx.destination);

    const bgm = ctx.createGain();
    bgm.gain.value = this.busGains.bgm;
    bgm.connect(master);

    const sfx = ctx.createGain();
    sfx.gain.value = this.busGains.sfx;
    sfx.connect(master);

    const ui = ctx.createGain();
    ui.gain.value = this.busGains.ui;
    ui.connect(master);

    this.busNodes = { master, bgm, sfx, ui };
  }

  private syncBusGainNode(bus: AudioBus): void {
    const node = this.busNodes[bus];
    if (!node) return;
    node.gain.value = bus === 'master' && this.muted ? 0 : this.busGains[bus];
  }

  private dispatchToWebAudio(plan: AudioPlayPlan): void {
    const ctx = this.ensureContext(false);
    if (!ctx) return;
    this.ensureBusGraph(ctx);

    const targetNode = this.buildOutputNode(ctx, plan);
    const decoded = this.decodedAssets.get(plan.assetId);
    if (decoded) {
      const src = ctx.createBufferSource();
      src.buffer = decoded;
      src.playbackRate.value = plan.pitch;
      const gain = ctx.createGain();
      // Bus nodes already apply master & bus gains, so keep voice gain bounded cleanly.
      gain.gain.value = Math.min(1.0, plan.gain);
      src.connect(gain).connect(targetNode);
      src.start(ctx.currentTime);
      return;
    }

    this.playProceduralFallback(ctx, targetNode, plan);
  }

  private buildOutputNode(ctx: AudioContext, plan: AudioPlayPlan): AudioNode {
    const busNode = this.busNodes[plan.bus] ?? ctx.destination;
    if (plan.pan !== 0 && typeof ctx.createStereoPanner === 'function') {
      const panner = ctx.createStereoPanner();
      panner.pan.value = clamp(plan.pan, -1, 1);
      panner.connect(busNode);
      return panner;
    }
    return busNode;
  }

  private playProceduralFallback(
    ctx: AudioContext,
    destination: AudioNode,
    plan: AudioPlayPlan,
  ): void {
    const now = ctx.currentTime;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    const vol = Math.min(0.18, Math.max(0.02, plan.gain * 0.16));
    const pitch = plan.pitch;

    switch (plan.cueId) {
      case 'sfx_pulse_fire':
        osc.type = 'square';
        osc.frequency.setValueAtTime(520 * pitch, now);
        osc.frequency.exponentialRampToValueAtTime(160 * pitch, now + 0.08);
        gain.gain.setValueAtTime(vol, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.09);
        osc.connect(gain).connect(destination);
        osc.start(now);
        osc.stop(now + 0.09);
        break;
      case 'sfx_slime_hit':
        osc.type = 'sawtooth';
        osc.frequency.setValueAtTime(190 * pitch, now);
        osc.frequency.exponentialRampToValueAtTime(68 * pitch, now + 0.11);
        gain.gain.setValueAtTime(vol * 1.1, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.12);
        osc.connect(gain).connect(destination);
        osc.start(now);
        osc.stop(now + 0.12);
        break;
      case 'sfx_dash':
        osc.type = 'triangle';
        osc.frequency.setValueAtTime(240 * pitch, now);
        osc.frequency.exponentialRampToValueAtTime(680 * pitch, now + 0.1);
        gain.gain.setValueAtTime(vol * 0.85, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.11);
        osc.connect(gain).connect(destination);
        osc.start(now);
        osc.stop(now + 0.11);
        break;
      case 'sfx_door_open':
        osc.type = 'sine';
        osc.frequency.setValueAtTime(330 * pitch, now);
        osc.frequency.setValueAtTime(495 * pitch, now + 0.08);
        gain.gain.setValueAtTime(vol, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.25);
        osc.connect(gain).connect(destination);
        osc.start(now);
        osc.stop(now + 0.26);
        break;
      default:
        osc.type = 'sine';
        osc.frequency.setValueAtTime(380 * pitch, now);
        gain.gain.setValueAtTime(vol * 0.4, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.06);
        osc.connect(gain).connect(destination);
        osc.start(now);
        osc.stop(now + 0.06);
        break;
    }
  }
}
