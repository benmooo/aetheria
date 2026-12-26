/**
 * Full WebAudio backend matching `tables/audio.toml` schema (ADR-0009 §4) plus Stage 2 DSP:
 * - Master low-pass `BiquadFilterNode` for pause / underwater muffle
 * - Procedural impulse-response `ConvolverNode` reverb send (SFX & BGM buses)
 * - Sidechain ducking gain stage on the BGM bus
 * - Multi-layer adaptive BGM intensity crossfading (`ambient` / `explore` / `combat` / `boss`)
 */

export {
  ADAPTIVE_MUSIC_LAYERS,
  DEFAULT_AUDIO_TABLE,
  DEFAULT_GLOBAL_MAX_VOICES,
  DEFAULT_LOWPASS_OPEN_HZ,
  DEFAULT_LOWPASS_PAUSE_HZ,
  DEFAULT_LOWPASS_UNDERWATER_HZ,
  DEFAULT_LOWPASS_UNDERWATER_Q,
  DEFAULT_VOICE_DURATION_MS,
  OCCLUSION_CLOSED_CUTOFF_HZ,
  OCCLUSION_MIN_GAIN,
  OCCLUSION_OPEN_CUTOFF_HZ,
  type AdaptiveMusicLayer,
  type AudioBackendStats,
  type AudioBus,
  type AudioBusesSpec,
  type AudioCueDef,
  type AudioDropReason,
  type AudioDspState,
  type AudioPlanOutcome,
  type AudioPlayOptions,
  type AudioPlayPlan,
  type AudioTableSpec,
  type BgmTrackDef,
  type SpatialAudioResult,
  type VoicePriority,
  type VoiceStealStats,
  type WebAudioBackendOptions,
} from './webAudioBackend/types';

export {
  computeAdaptiveLayerGains,
  computeOcclusionCutoffHz,
  computeOcclusionGain,
  computeSpatialAudio,
  generateImpulseResponseSamples,
  samplePitchJitter,
  sanitizeOcclusion,
} from './webAudioBackend/dspMath';

export {
  VoicePriorityPool,
  priorityRank,
  resolveCuePriority,
  selectVoiceToSteal,
  type ActiveVoiceRecord,
} from './webAudioBackend/priority';

export { WebAudioBackend } from './webAudioBackend/backend';
