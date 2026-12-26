export type AudioBus = 'master' | 'bgm' | 'sfx' | 'ui';

export type VoicePriority = 'critical' | 'high' | 'normal' | 'low';

export type AdaptiveMusicLayer = 'ambient' | 'explore' | 'combat' | 'boss';

export const ADAPTIVE_MUSIC_LAYERS: readonly AdaptiveMusicLayer[] = [
  'ambient',
  'explore',
  'combat',
  'boss',
] as const;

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
  priority?: VoicePriority;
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

export interface AudioPlayOptions {
  priority?: VoicePriority;
  occlusion?: number;
  allowEqualSteal?: boolean;
}

export interface VoiceStealStats {
  stolenVoices: number;
  rejectedVoices: number;
}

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
  priority: VoicePriority;
  occlusion: number;
  voiceId?: number;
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
  stolenVoices?: number;
  rejectedVoices?: number;
}

export interface SpatialAudioResult {
  distance: number;
  attenuation: number;
  pan: number;
}

export interface AudioDspState {
  lowPassCutoffHz: number;
  lowPassQ: number;
  pausedMuffle: boolean;
  underwaterMuffle: boolean;
  reverbSendSfx: number;
  reverbSendBgm: number;
  autoDuckEnabled: boolean;
  duckTargetGain: number;
  musicIntensity: AdaptiveMusicLayer;
  adaptiveLayerGains: Record<AdaptiveMusicLayer, number>;
  adaptiveActive: boolean;
}

export const DEFAULT_GLOBAL_MAX_VOICES = 32;
export const DEFAULT_VOICE_DURATION_MS = 220;
export const DEFAULT_LOWPASS_OPEN_HZ = 20000;
export const DEFAULT_LOWPASS_PAUSE_HZ = 420;
export const DEFAULT_LOWPASS_UNDERWATER_HZ = 650;
export const DEFAULT_LOWPASS_UNDERWATER_Q = 2.2;
export const OCCLUSION_OPEN_CUTOFF_HZ = 20000;
export const OCCLUSION_CLOSED_CUTOFF_HZ = 450;
export const OCCLUSION_MIN_GAIN = 0.25;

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

export interface WebAudioBackendOptions {
  table?: AudioTableSpec;
  globalMaxVoices?: number;
  defaultVoiceDurationMs?: number;
  /** Injectable PRNG in `[0, 1)` for deterministic unit tests (presentation-only). */
  randomFn?: () => number;
  /** Optional custom `AudioContext` instance (for tests or shared graph). */
  audioContext?: AudioContext | null;
  /** Reverb impulse response length in seconds (default `1.4`). */
  reverbDurationSec?: number;
  /** Initial SFX reverb wet send `[0, 1]` (default `0.18`). */
  reverbSendSfx?: number;
  /** Initial BGM reverb wet send `[0, 1]` (default `0.08`). */
  reverbSendBgm?: number;
  /** Automatically duck BGM on high-intensity SFX cues (default `true`). */
  autoDuckEnabled?: boolean;
}
