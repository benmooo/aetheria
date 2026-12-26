import type { PresentationCueRecord } from '../types';
import {
  clamp,
  computeOcclusionGain,
  computeSpatialAudio,
  samplePitchJitter,
  sanitizeOcclusion,
} from './dspMath';
import { VoicePriorityPool, resolveCuePriority } from './priority';
import type {
  AudioBackendStats,
  AudioBus,
  AudioPlanOutcome,
  AudioPlayOptions,
  AudioTableSpec,
  VoiceStealStats,
} from './types';

export interface CuePlanContext {
  table: AudioTableSpec;
  muted: boolean;
  globalMaxVoices: number;
  defaultVoiceDurationMs: number;
  listener: readonly [number, number];
  busGains: Readonly<Record<AudioBus, number>>;
  assetDurationsMs: ReadonlyMap<string, number>;
  randomFn: () => number;
}

export class AudioCuePlanner {
  private readonly lastPlayedMs = new Map<string, number>();
  readonly voicePool = new VoicePriorityPool();
  private stats: Omit<AudioBackendStats, 'activeVoices'> = {
    played: 0,
    droppedMuted: 0,
    droppedUnknown: 0,
    droppedDebounced: 0,
    droppedVoiceCap: 0,
    droppedGlobalCap: 0,
    droppedOutOfRange: 0,
    droppedZeroGain: 0,
    stolenVoices: 0,
    rejectedVoices: 0,
  };

  pruneExpired(nowMs: number): void {
    this.voicePool.pruneExpired(nowMs);
  }

  getStats(nowMs: number): AudioBackendStats {
    this.pruneExpired(nowMs);
    const steal = this.voicePool.getStealStats();
    return {
      ...this.stats,
      activeVoices: this.voicePool.countActive(nowMs),
      stolenVoices: steal.stolenVoices,
      rejectedVoices: steal.rejectedVoices,
    };
  }

  getStealStats(): VoiceStealStats {
    return this.voicePool.getStealStats();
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
      stolenVoices: 0,
      rejectedVoices: 0,
    };
    this.lastPlayedMs.clear();
    this.voicePool.clear();
    this.voicePool.resetStats();
  }

  clearVoices(): void {
    this.voicePool.clear();
  }

  /**
   * Pure deterministic gating + spatial mixing + priority stealing planner.
   * Runs identically in headless Bun/Node tests without requiring an `AudioContext`.
   */
  planCue(
    cue: PresentationCueRecord,
    ctx: CuePlanContext,
    nowMs: number,
    options: AudioPlayOptions = {},
  ): AudioPlanOutcome {
    this.pruneExpired(nowMs);
    const cueId = cue.cue_id;

    if (ctx.muted) {
      this.stats.droppedMuted += 1;
      return { kind: 'drop', cueId, reason: 'muted' };
    }

    const def = ctx.table.cue[cueId];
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

    // 2. Per-cue polyphony cap (`max_voices`).
    const cueActive = this.voicePool.countForCue(cueId, nowMs);
    if (cueActive >= def.max_voices) {
      this.stats.droppedVoiceCap += 1;
      return { kind: 'drop', cueId, reason: 'voice_cap' };
    }

    // 3. Spatial attenuation & stereo pan.
    const spatial = computeSpatialAudio(
      cue.x,
      cue.y,
      ctx.listener[0],
      ctx.listener[1],
      def.spatial_falloff_radius,
    );
    if (!spatial) {
      this.stats.droppedOutOfRange += 1;
      return { kind: 'drop', cueId, reason: 'out_of_range' };
    }

    // 4. Effective linear gain (`master * bus * cue.gain * intensity * attenuation * occlusionGain`).
    const occlusion = sanitizeOcclusion(options.occlusion ?? 0);
    const occGain = computeOcclusionGain(occlusion);
    const masterGain = ctx.busGains.master;
    const busGain = def.bus === 'master' ? 1 : ctx.busGains[def.bus];
    const intensity = Number.isFinite(cue.intensity) ? clamp(cue.intensity, 0, 2) : 1;
    const baseGain = clamp(
      masterGain * busGain * def.gain * intensity * spatial.attenuation,
      0,
      2,
    );
    const effectiveGain = clamp(baseGain * occGain, 0, 2);
    if (effectiveGain <= 0) {
      this.stats.droppedZeroGain += 1;
      return { kind: 'drop', cueId, reason: 'zero_gain' };
    }

    // 5. Global voice cap with deterministic priority voice stealing.
    const priority = resolveCuePriority(options.priority, def.priority);
    const durationMs = ctx.assetDurationsMs.get(def.asset) ?? ctx.defaultVoiceDurationMs;
    const acquired = this.voicePool.tryAcquireSlot(
      cueId,
      priority,
      nowMs + durationMs,
      occlusion,
      baseGain,
      ctx.globalMaxVoices,
      nowMs,
      options.allowEqualSteal ?? false,
    );
    if (!acquired.acquired) {
      this.stats.droppedGlobalCap += 1;
      return { kind: 'drop', cueId, reason: 'global_voice_cap' };
    }

    const pitch = samplePitchJitter(def.pitch_jitter, ctx.randomFn());
    this.lastPlayedMs.set(cueId, nowMs);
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
        priority,
        occlusion,
        voiceId: acquired.voiceId,
      },
    };
  }
}
