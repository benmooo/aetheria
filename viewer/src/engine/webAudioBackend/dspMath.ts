import {
  OCCLUSION_CLOSED_CUTOFF_HZ,
  OCCLUSION_MIN_GAIN,
  OCCLUSION_OPEN_CUTOFF_HZ,
  type AdaptiveMusicLayer,
  type SpatialAudioResult,
} from './types';

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function sanitizeGain(gain: number): number {
  if (!Number.isFinite(gain)) return 0;
  return clamp(gain, 0, 2);
}

/**
 * Computes balanced target stem gains for each adaptive music intensity state.
 * Smooth layered crossfade keeps foundational ambient pads alive beneath higher layers.
 */
export function computeAdaptiveLayerGains(
  layer: AdaptiveMusicLayer,
): Record<AdaptiveMusicLayer, number> {
  switch (layer) {
    case 'ambient':
      return { ambient: 1.0, explore: 0.0, combat: 0.0, boss: 0.0 };
    case 'explore':
      return { ambient: 0.65, explore: 1.0, combat: 0.0, boss: 0.0 };
    case 'combat':
      return { ambient: 0.3, explore: 0.55, combat: 1.0, boss: 0.0 };
    case 'boss':
      return { ambient: 0.15, explore: 0.25, combat: 0.65, boss: 1.0 };
    default:
      return { ambient: 1.0, explore: 0.0, combat: 0.0, boss: 0.0 };
  }
}

/**
 * Deterministically synthesizes an exponentially decaying noise impulse response
 * for WebAudio `ConvolverNode` reverb sends without runtime randomness.
 */
export function generateImpulseResponseSamples(
  sampleRate: number,
  durationSec = 1.4,
  decay = 2.8,
  channelSeed = 1,
): Float32Array {
  const safeRate = Math.max(8000, Math.round(Number.isFinite(sampleRate) ? sampleRate : 48000));
  const safeDur = clamp(Number.isFinite(durationSec) ? durationSec : 1.4, 0.05, 5.0);
  const safeDecay = clamp(Number.isFinite(decay) ? decay : 2.8, 0.5, 8.0);
  const length = Math.max(1, Math.floor(safeRate * safeDur));
  const out = new Float32Array(length);

  // Deterministic LCG PRNG so IR generation is reproducible across platforms/tests.
  let state = (0x9e3779b9 ^ Math.imul(channelSeed | 0, 0x85ebca6b)) >>> 0;
  for (let i = 0; i < length; i += 1) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    const white = (state / 0x80000000) - 1.0;
    const t = i / length;
    const env = Math.pow(1.0 - t, safeDecay);
    // Subtle early-reflection shimmer in first 12ms.
    const preDelayScale = t < 0.012 ? 0.55 + 0.45 * (t / 0.012) : 1.0;
    out[i] = white * env * preDelayScale;
  }
  return out;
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

/** Clamps acoustic occlusion into `[0, 1]`, mapping non-finite inputs to `0`. */
export function sanitizeOcclusion(occlusion: number): number {
  if (!Number.isFinite(occlusion)) return 0;
  return clamp(occlusion, 0, 1);
}

/** Matches `aetheria-audio::priority::occlusion_gain_multiplier` (`1.0` -> `0.25`). */
export function computeOcclusionGain(occlusion: number): number {
  const occ = sanitizeOcclusion(occlusion);
  return 1.0 - (1.0 - OCCLUSION_MIN_GAIN) * occ;
}

/** Matches `aetheria-audio::priority::occlusion_cutoff_hz` (`20 kHz` -> `450 Hz`). */
export function computeOcclusionCutoffHz(occlusion: number): number {
  const occ = sanitizeOcclusion(occlusion);
  const ratio = OCCLUSION_CLOSED_CUTOFF_HZ / OCCLUSION_OPEN_CUTOFF_HZ;
  return OCCLUSION_OPEN_CUTOFF_HZ * Math.pow(ratio, occ);
}
