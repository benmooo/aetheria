import type { PresentationCueRecord } from '../types';
import {
  buildOutputNode,
  createAudioBusGraph,
  playProceduralFallback,
} from './audioGraph';
import { clamp, computeAdaptiveLayerGains, sanitizeGain } from './dspMath';
import { AudioCuePlanner } from './planner';
import { dispatchDecodedVoiceWithOcclusion } from './priority';
import {
  ADAPTIVE_MUSIC_LAYERS,
  DEFAULT_AUDIO_TABLE,
  DEFAULT_GLOBAL_MAX_VOICES,
  DEFAULT_LOWPASS_OPEN_HZ,
  DEFAULT_LOWPASS_PAUSE_HZ,
  DEFAULT_LOWPASS_UNDERWATER_HZ,
  DEFAULT_LOWPASS_UNDERWATER_Q,
  DEFAULT_VOICE_DURATION_MS,
  type AdaptiveMusicLayer,
  type AudioBackendStats,
  type AudioBus,
  type AudioDspState,
  type AudioPlanOutcome,
  type AudioPlayOptions,
  type AudioPlayPlan,
  type AudioTableSpec,
  type VoiceStealStats,
  type WebAudioBackendOptions,
} from './types';

export class WebAudioBackend {
  private readonly table: AudioTableSpec;
  private readonly globalMaxVoices: number;
  private readonly defaultVoiceDurationMs: number;
  private readonly randomFn: () => number;
  private readonly reverbDurationSec: number;
  private readonly planner = new AudioCuePlanner();

  private ctx: AudioContext | null;
  private busNodes: Partial<Record<AudioBus, GainNode>> = {};
  private masterFilterNode: BiquadFilterNode | null = null;
  private bgmDuckNode: GainNode | null = null;
  private reverbConvolver: ConvolverNode | null = null;
  private reverbReturnNode: GainNode | null = null;
  private reverbSendSfxNode: GainNode | null = null;
  private reverbSendBgmNode: GainNode | null = null;

  private decodedAssets = new Map<string, AudioBuffer>();
  private assetDurationsMs = new Map<string, number>();
  private busGains: Record<AudioBus, number>;
  private muted = false;
  private listener: [number, number] = [0, 0];
  private currentBgmTrack: string | null = null;
  private bgmSource: AudioBufferSourceNode | null = null;
  private bgmGainNode: GainNode | null = null;

  // DSP state (tracked even in headless mode without AudioContext).
  private lowPassCutoffHz = DEFAULT_LOWPASS_OPEN_HZ;
  private lowPassQ = 0.707;
  private pausedMuffle = false;
  private underwaterMuffle = false;
  private reverbSendSfx: number;
  private reverbSendBgm: number;
  private autoDuckEnabled: boolean;
  private duckTargetGain = 1.0;

  // Adaptive multi-layer BGM state.
  private musicIntensity: AdaptiveMusicLayer = 'ambient';
  private adaptiveLayerGains: Record<AdaptiveMusicLayer, number> =
    computeAdaptiveLayerGains('ambient');
  private adaptiveLayerAssets: Partial<Record<AdaptiveMusicLayer, string>> = {};
  private adaptiveSources: Partial<Record<AdaptiveMusicLayer, AudioBufferSourceNode>> = {};
  private adaptiveGainNodes: Partial<Record<AdaptiveMusicLayer, GainNode>> = {};
  private adaptiveActive = false;

  constructor(options: WebAudioBackendOptions = {}) {
    this.table = options.table ?? DEFAULT_AUDIO_TABLE;
    this.globalMaxVoices = options.globalMaxVoices ?? DEFAULT_GLOBAL_MAX_VOICES;
    this.defaultVoiceDurationMs = options.defaultVoiceDurationMs ?? DEFAULT_VOICE_DURATION_MS;
    this.randomFn = options.randomFn ?? Math.random;
    this.reverbDurationSec = options.reverbDurationSec ?? 1.4;
    this.reverbSendSfx = clamp(options.reverbSendSfx ?? 0.18, 0, 1);
    this.reverbSendBgm = clamp(options.reverbSendBgm ?? 0.08, 0, 1);
    this.autoDuckEnabled = options.autoDuckEnabled ?? true;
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

  getDspState(): AudioDspState {
    return {
      lowPassCutoffHz: this.lowPassCutoffHz,
      lowPassQ: this.lowPassQ,
      pausedMuffle: this.pausedMuffle,
      underwaterMuffle: this.underwaterMuffle,
      reverbSendSfx: this.reverbSendSfx,
      reverbSendBgm: this.reverbSendBgm,
      autoDuckEnabled: this.autoDuckEnabled,
      duckTargetGain: this.duckTargetGain,
      musicIntensity: this.musicIntensity,
      adaptiveLayerGains: { ...this.adaptiveLayerGains },
      adaptiveActive: this.adaptiveActive,
    };
  }

  /** Directly configures the master low-pass filter cutoff (Hz), Q resonance, and ramp time. */
  setLowPassFilter(cutoffHz: number, q = 0.707, rampMs = 90): void {
    const safeCutoff = clamp(Number.isFinite(cutoffHz) ? cutoffHz : DEFAULT_LOWPASS_OPEN_HZ, 60, 22000);
    const safeQ = clamp(Number.isFinite(q) ? q : 0.707, 0.1, 18);
    this.lowPassCutoffHz = safeCutoff;
    this.lowPassQ = safeQ;

    const filter = this.masterFilterNode;
    const ctx = this.ctx;
    if (!filter || !ctx) return;

    const now = ctx.currentTime;
    const rampSec = Math.max(0, rampMs / 1000);
    if (typeof filter.frequency.cancelScheduledValues === 'function') {
      filter.frequency.cancelScheduledValues(now);
    }
    if (rampSec > 0 && typeof filter.frequency.linearRampToValueAtTime === 'function') {
      if (typeof filter.frequency.setValueAtTime === 'function') {
        filter.frequency.setValueAtTime(filter.frequency.value, now);
      }
      filter.frequency.linearRampToValueAtTime(safeCutoff, now + rampSec);
    } else {
      filter.frequency.value = safeCutoff;
    }
    filter.Q.value = safeQ;
  }

  private applyMuffleState(rampMs: number): void {
    if (this.pausedMuffle) {
      this.setLowPassFilter(DEFAULT_LOWPASS_PAUSE_HZ, 0.9, rampMs);
    } else if (this.underwaterMuffle) {
      this.setLowPassFilter(DEFAULT_LOWPASS_UNDERWATER_HZ, DEFAULT_LOWPASS_UNDERWATER_Q, rampMs);
    } else {
      this.setLowPassFilter(DEFAULT_LOWPASS_OPEN_HZ, 0.707, rampMs);
    }
  }

  /** Engages/releases pause-menu low-pass muffle on the master bus. */
  setPausedMuffle(enabled: boolean, rampMs = 80): void {
    this.pausedMuffle = enabled;
    this.applyMuffleState(rampMs);
  }

  /** Engages/releases resonant underwater low-pass muffle on the master bus. */
  setUnderwaterMuffle(enabled: boolean, rampMs = 120): void {
    this.underwaterMuffle = enabled;
    this.applyMuffleState(rampMs);
  }

  /** Adjusts the wet send amount `[0, 1]` routed into the procedural IR `ConvolverNode`. */
  setReverbSend(wetLevel: number, bus: 'sfx' | 'bgm' = 'sfx'): void {
    const safe = clamp(Number.isFinite(wetLevel) ? wetLevel : 0, 0, 1);
    if (bus === 'sfx') {
      this.reverbSendSfx = safe;
      if (this.reverbSendSfxNode) {
        this.reverbSendSfxNode.gain.value = safe;
      }
    } else {
      this.reverbSendBgm = safe;
      if (this.reverbSendBgmNode) {
        this.reverbSendBgmNode.gain.value = safe;
      }
    }
  }

  getReverbSend(bus: 'sfx' | 'bgm' = 'sfx'): number {
    return bus === 'sfx' ? this.reverbSendSfx : this.reverbSendBgm;
  }

  setAutoDuckEnabled(enabled: boolean): void {
    this.autoDuckEnabled = enabled;
  }

  /**
   * Triggers a sidechain duck envelope on the BGM bus (`attack -> hold -> release`).
   * `amount` specifies how much to reduce gain (`0.45` ducks BGM to `55%`).
   */
  triggerDuck(amount = 0.45, attackMs = 20, holdMs = 80, releaseMs = 260): void {
    const clampedAmount = clamp(Number.isFinite(amount) ? amount : 0.45, 0, 0.95);
    const target = clamp(1.0 - clampedAmount, 0.05, 1.0);
    this.duckTargetGain = target;

    const duckNode = this.bgmDuckNode;
    const ctx = this.ctx;
    if (!duckNode || !ctx) return;

    const now = ctx.currentTime;
    const attackSec = Math.max(0.001, attackMs / 1000);
    const holdSec = Math.max(0, holdMs / 1000);
    const releaseSec = Math.max(0.01, releaseMs / 1000);
    const param = duckNode.gain;

    if (typeof param.cancelScheduledValues === 'function') {
      param.cancelScheduledValues(now);
    }
    if (typeof param.setValueAtTime === 'function' && typeof param.linearRampToValueAtTime === 'function') {
      param.setValueAtTime(param.value, now);
      param.linearRampToValueAtTime(target, now + attackSec);
      param.setValueAtTime(target, now + attackSec + holdSec);
      param.linearRampToValueAtTime(1.0, now + attackSec + holdSec + releaseSec);
    } else {
      param.value = target;
    }
  }

  /** Binds decoded asset IDs to the 4 adaptive BGM intensity stem layers. */
  setAdaptiveMusicLayers(layerAssets: Partial<Record<AdaptiveMusicLayer, string>>): void {
    this.adaptiveLayerAssets = { ...this.adaptiveLayerAssets, ...layerAssets };
  }

  getMusicIntensity(): AdaptiveMusicLayer {
    return this.musicIntensity;
  }

  getAdaptiveLayerGains(): Record<AdaptiveMusicLayer, number> {
    return { ...this.adaptiveLayerGains };
  }

  /** Starts all registered adaptive BGM stem layers synchronized on `bgm` bus. */
  startAdaptiveMusic(crossfadeMs = 400): boolean {
    const ctx = this.ensureContext(false);
    this.adaptiveActive = true;
    const targets = computeAdaptiveLayerGains(this.musicIntensity);
    this.adaptiveLayerGains = { ...targets };

    if (!ctx) return true;
    this.ensureBusGraph(ctx);
    const bgmNode = this.busNodes.bgm ?? ctx.destination;
    const now = ctx.currentTime;
    const fadeSec = Math.max(0, crossfadeMs / 1000);

    this.stopAdaptiveSourcesOnly();

    let startedAny = false;
    for (const layer of ADAPTIVE_MUSIC_LAYERS) {
      const assetId = this.adaptiveLayerAssets[layer];
      if (!assetId) continue;
      const buffer = this.decodedAssets.get(assetId);
      if (!buffer) continue;

      const src = ctx.createBufferSource();
      src.buffer = buffer;
      src.loop = true;
      const gainNode = ctx.createGain();
      const targetGain = targets[layer];
      if (typeof gainNode.gain.setValueAtTime === 'function' && typeof gainNode.gain.linearRampToValueAtTime === 'function') {
        gainNode.gain.setValueAtTime(0, now);
        gainNode.gain.linearRampToValueAtTime(targetGain, now + fadeSec);
      } else {
        gainNode.gain.value = targetGain;
      }
      src.connect(gainNode).connect(bgmNode);
      src.start(now);
      this.adaptiveSources[layer] = src;
      this.adaptiveGainNodes[layer] = gainNode;
      startedAny = true;
    }

    return startedAny || Object.keys(this.adaptiveLayerAssets).length > 0;
  }

  /** Crossfades all 4 adaptive music stem layers toward `layer` intensity. */
  setMusicIntensity(layer: AdaptiveMusicLayer, crossfadeMs = 500): void {
    this.musicIntensity = layer;
    const targets = computeAdaptiveLayerGains(layer);
    this.adaptiveLayerGains = { ...targets };

    const ctx = this.ctx;
    if (!ctx) return;
    const now = ctx.currentTime;
    const fadeSec = Math.max(0, crossfadeMs / 1000);

    for (const l of ADAPTIVE_MUSIC_LAYERS) {
      const node = this.adaptiveGainNodes[l];
      if (!node) continue;
      const target = targets[l];
      const param = node.gain;
      if (typeof param.cancelScheduledValues === 'function') {
        param.cancelScheduledValues(now);
      }
      if (fadeSec > 0 && typeof param.linearRampToValueAtTime === 'function') {
        if (typeof param.setValueAtTime === 'function') {
          param.setValueAtTime(param.value, now);
        }
        param.linearRampToValueAtTime(target, now + fadeSec);
      } else {
        param.value = target;
      }
    }
  }

  stopAdaptiveMusic(): void {
    this.stopAdaptiveSourcesOnly();
    this.adaptiveActive = false;
  }

  private stopAdaptiveSourcesOnly(): void {
    for (const layer of ADAPTIVE_MUSIC_LAYERS) {
      const src = this.adaptiveSources[layer];
      if (src) {
        try {
          src.stop();
        } catch {
          // Already stopped.
        }
        delete this.adaptiveSources[layer];
      }
      delete this.adaptiveGainNodes[layer];
    }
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
    this.planner.pruneExpired(nowMs);
  }

  getStats(nowMs = Date.now()): AudioBackendStats {
    return this.planner.getStats(nowMs);
  }

  resetStats(): void {
    this.planner.resetStats();
  }

  /**
   * Pure deterministic gating + spatial mixing + priority stealing planner.
   * Runs identically in headless Bun/Node tests without requiring an `AudioContext`.
   */
  planCue(cue: PresentationCueRecord, nowMs = Date.now(), options: AudioPlayOptions = {}): AudioPlanOutcome {
    return this.planner.planCue(cue, {
      table: this.table,
      muted: this.muted,
      globalMaxVoices: this.globalMaxVoices,
      defaultVoiceDurationMs: this.defaultVoiceDurationMs,
      listener: this.listener,
      busGains: this.busGains,
      assetDurationsMs: this.assetDurationsMs,
      randomFn: this.randomFn,
    }, nowMs, options);
  }

  setVoiceOcclusion(voiceId: number, occlusion: number): boolean {
    return this.planner.voicePool.setVoiceOcclusion(voiceId, occlusion);
  }

  getVoiceOcclusion(voiceId: number): number | null {
    return this.planner.voicePool.getVoiceOcclusion(voiceId);
  }

  getStealStats(): VoiceStealStats {
    return this.planner.getStealStats();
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

  playCue(cueId: string, intensity = 0.5, x = 0, y = 0, nowMs = Date.now(), options: AudioPlayOptions = {}): AudioPlanOutcome {
    return this.playRecord({ tick: 0, cue_id: cueId, x, y, intensity }, nowMs, options);
  }

  playRecord(cue: PresentationCueRecord, nowMs = Date.now(), options: AudioPlayOptions = {}): AudioPlanOutcome {
    const outcome = this.planCue(cue, nowMs, options);
    if (outcome.kind === 'play') {
      if (this.autoDuckEnabled && outcome.plan.bus === 'sfx' && cue.intensity >= 0.75) {
        this.triggerDuck(0.35, 15, 60, 220);
      }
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
    this.planner.clearVoices();
    if (this.bgmSource) {
      try {
        this.bgmSource.stop();
      } catch {
        // Already stopped.
      }
      this.bgmSource = null;
      this.bgmGainNode = null;
    }
    this.stopAdaptiveMusic();
    this.currentBgmTrack = null;
  }

  /** Disconnects reverb/DSP nodes and clears active voices for teardown. */
  dispose(): void {
    this.stopAll();
    try {
      this.reverbConvolver?.disconnect();
    } catch {
      // Ignore already-disconnected nodes.
    }
    try {
      this.reverbReturnNode?.disconnect();
    } catch {
      // Ignore already-disconnected nodes.
    }
    this.reverbConvolver = null;
    this.reverbReturnNode = null;
    this.reverbSendSfxNode = null;
    this.reverbSendBgmNode = null;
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
    const nodes = createAudioBusGraph(ctx, {
      muted: this.muted,
      busGains: this.busGains,
      lowPassCutoffHz: this.lowPassCutoffHz,
      lowPassQ: this.lowPassQ,
      reverbDurationSec: this.reverbDurationSec,
      reverbSendSfx: this.reverbSendSfx,
      reverbSendBgm: this.reverbSendBgm,
    });
    this.busNodes = nodes.busNodes;
    this.masterFilterNode = nodes.masterFilterNode;
    this.bgmDuckNode = nodes.bgmDuckNode;
    this.reverbConvolver = nodes.reverbConvolver;
    this.reverbReturnNode = nodes.reverbReturnNode;
    this.reverbSendSfxNode = nodes.reverbSendSfxNode;
    this.reverbSendBgmNode = nodes.reverbSendBgmNode;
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

    const targetNode = buildOutputNode(ctx, this.busNodes, plan);
    const decoded = this.decodedAssets.get(plan.assetId);
    if (decoded) {
      dispatchDecodedVoiceWithOcclusion(ctx, targetNode, decoded, plan, this.planner.voicePool);
      return;
    }

    playProceduralFallback(ctx, targetNode, plan);
  }
}
