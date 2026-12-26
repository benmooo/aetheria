import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_NORMAL2D_SHININESS,
  LIGHT_UNIFORM_FLOATS,
  WEBGPU_LIGHTING_WGSL,
  evaluateNormalLighting2D,
  evaluateNormalPointLight2D,
  packSceneBuffers,
  type NormalPointLight2D,
  type RenderScene,
} from '../webgpuPresenter';
import {
  OCCLUSION_CLOSED_CUTOFF_HZ,
  OCCLUSION_MIN_GAIN,
  OCCLUSION_OPEN_CUTOFF_HZ,
  WebAudioBackend,
  computeOcclusionCutoffHz,
  computeOcclusionGain,
  priorityRank,
  type AudioTableSpec,
} from '../webAudioBackend';

function makeNormalScene(normalLights: NormalPointLight2D[]): RenderScene {
  return {
    version: 1,
    tick: 1,
    viewport_w: 320,
    viewport_h: 180,
    clear_color: [0.04, 0.05, 0.08, 1.0],
    camera: { x: 160, y: 90, zoom: 1.0, width: 320, height: 180 },
    parallax: [],
    instances: [],
    lights: [{ x: 160, y: 90, radius: 120, color: [1, 0.9, 0.7], intensity: 1.0 }],
    normal_lights: normalLights,
    particles: [],
    postfx: {
      exposure: 1.0,
      bloom_threshold: 0.85,
      bloom_intensity: 0.3,
      bloom_radius: 1.2,
      ambient_color: [0.1, 0.12, 0.18],
      ambient_intensity: 0.4,
      vignette: 0.2,
      normal_shininess: 24,
    },
  };
}

function makeAudioTable(): AudioTableSpec {
  return {
    buses: { master_gain: 1.0, bgm_gain: 0.7, sfx_gain: 1.0, ui_gain: 1.0 },
    cue: {
      ambient_hum: {
        asset: 'hum',
        bus: 'sfx',
        gain: 0.6,
        pitch_jitter: 0,
        min_interval_ms: 0,
        max_voices: 8,
        spatial_falloff_radius: 0,
        priority: 'low',
      },
      sword_hit: {
        asset: 'hit',
        bus: 'sfx',
        gain: 0.8,
        pitch_jitter: 0,
        min_interval_ms: 0,
        max_voices: 8,
        spatial_falloff_radius: 0,
        priority: 'normal',
      },
      boss_roar: {
        asset: 'roar',
        bus: 'sfx',
        gain: 0.9,
        pitch_jitter: 0,
        min_interval_ms: 0,
        max_voices: 4,
        spatial_falloff_radius: 0,
        priority: 'critical',
      },
    },
    bgm: {},
  };
}

describe('M7b-2 WebGPU NormalPointLight2D & scene packing parity', () => {
  test('evaluates NormalPointLight2D diffuse/specular with Y-down normal parity and packs uniforms', () => {
    const nl: NormalPointLight2D = {
      position: [100, 50],
      height: 48,
      color: [1.0, 0.85, 0.6],
      intensity: 1.5,
      radius: 200,
      specular_strength: 0.5,
    };

    const center = evaluateNormalPointLight2D(nl, [100, 50], [0, 0, 1], DEFAULT_NORMAL2D_SHININESS);
    expect(center.attenuation).toBeCloseTo(1.0, 6);
    expect(center.ndotl).toBeCloseTo(1.0, 6);
    expect(center.diffuse[0]).toBeCloseTo(1.5, 5);
    expect(center.specular[0]).toBeCloseTo(0.75, 5);

    const eastTilt = evaluateNormalPointLight2D(nl, [60, 50], [0.8, 0, 0.6], DEFAULT_NORMAL2D_SHININESS);
    const westTilt = evaluateNormalPointLight2D(nl, [60, 50], [-0.8, 0, 0.6], DEFAULT_NORMAL2D_SHININESS);
    expect(eastTilt.ndotl).toBeGreaterThan(westTilt.ndotl);
    expect(eastTilt.specular[0]).toBeGreaterThan(westTilt.specular[0]);

    const lit = evaluateNormalLighting2D([nl], [100, 50], [0, 0, 1], [0.5, 0.5, 0.5], [0.1, 0.1, 0.1]);
    expect(lit[0]).toBeGreaterThan(0.8);

    const scene = makeNormalScene([nl]);
    const packed = packSceneBuffers(scene, 320, 180);
    expect(packed.lightUniforms.length).toBe(LIGHT_UNIFORM_FLOATS);
    expect(packed.lightCount).toBe(2);
    expect(packed.normalLightCount).toBe(1);
    expect(packed.lightUniforms[10]).toBe(24);
    // Second light slot (offset 12 + 12 = 24) carries NormalPointLight2D mode flag.
    expect(packed.lightUniforms[24 + 0]).toBe(100);
    expect(packed.lightUniforms[24 + 1]).toBe(50);
    expect(packed.lightUniforms[24 + 7]).toBe(48);
    expect(packed.lightUniforms[24 + 8]).toBe(0.5);
    expect(packed.lightUniforms[24 + 9]).toBe(1.0);

    expect(WEBGPU_LIGHTING_WGSL).toContain('eval_normal_point_light_2d');
    expect(WEBGPU_LIGHTING_WGSL).toContain('spec_mode_pad');
  });
});

describe('M7b-2 WebAudioBackend voice priority stealing and occlusion', () => {
  test('steals lower-priority voices deterministically and rejects lower incoming priority', () => {
    expect(priorityRank('low')).toBeLessThan(priorityRank('normal'));
    expect(priorityRank('normal')).toBeLessThan(priorityRank('high'));
    expect(priorityRank('high')).toBeLessThan(priorityRank('critical'));

    const backend = new WebAudioBackend({
      table: makeAudioTable(),
      globalMaxVoices: 2,
      defaultVoiceDurationMs: 500,
    });

    const low1 = backend.playCue('ambient_hum', 1.0, 0, 0, 100);
    const norm1 = backend.playCue('sword_hit', 1.0, 0, 0, 100);
    expect(low1.kind).toBe('play');
    expect(norm1.kind).toBe('play');
    expect(backend.getStats(100).activeVoices).toBe(2);

    // Critical steals the 'low' voice.
    const crit = backend.playCue('boss_roar', 1.0, 0, 0, 110);
    expect(crit.kind).toBe('play');
    expect(backend.getStealStats().stolenVoices).toBe(1);

    // Next Critical steals 'normal' voice.
    const crit2 = backend.playCue('boss_roar', 1.0, 0, 0, 120);
    expect(crit2.kind).toBe('play');
    expect(backend.getStealStats().stolenVoices).toBe(2);

    // Now active voices are [critical, critical]; incoming 'low' cannot steal!
    const lowRejected = backend.playCue('ambient_hum', 1.0, 0, 0, 130);
    expect(lowRejected).toEqual({ kind: 'drop', cueId: 'ambient_hum', reason: 'global_voice_cap' });
    expect(backend.getStealStats().rejectedVoices).toBe(1);
  });

  test('applies occlusion gain attenuation and per-voice low-pass filter nodes', async () => {
    expect(computeOcclusionGain(0)).toBeCloseTo(1.0, 6);
    expect(computeOcclusionGain(1)).toBeCloseTo(OCCLUSION_MIN_GAIN, 6);
    expect(computeOcclusionCutoffHz(0)).toBeCloseTo(OCCLUSION_OPEN_CUTOFF_HZ, 1);
    expect(computeOcclusionCutoffHz(1)).toBeCloseTo(OCCLUSION_CLOSED_CUTOFF_HZ, 1);

    const filters: Array<{ type: string; frequency: { value: number }; Q: { value: number } }> = [];
    const gains: Array<{ gain: { value: number } }> = [];
    const mockCtx = {
      state: 'running',
      currentTime: 0,
      sampleRate: 48000,
      destination: {},
      createGain: () => {
        const g = { gain: { value: 1 }, connect: (t: unknown) => t };
        gains.push(g);
        return g;
      },
      createBiquadFilter: () => {
        const f = { type: 'lowpass', frequency: { value: 20000 }, Q: { value: 0.707 }, connect: (t: unknown) => t };
        filters.push(f);
        return f;
      },
      createBufferSource: () => ({
        buffer: null,
        playbackRate: { value: 1 },
        connect: (t: unknown) => t,
        start: () => {},
        stop: () => {},
      }),
      decodeAudioData: async () => ({ duration: 1.0 }) as AudioBuffer,
    } as unknown as AudioContext;

    const backend = new WebAudioBackend({ table: makeAudioTable(), audioContext: mockCtx });
    await backend.loadAsset('hit', new ArrayBuffer(8));

    const clearOut = backend.playCue('sword_hit', 1.0, 0, 0, 1000, { occlusion: 0 });
    const occOut = backend.playCue('sword_hit', 1.0, 0, 0, 1010, { occlusion: 1.0 });
    expect(clearOut.kind).toBe('play');
    expect(occOut.kind).toBe('play');
    if (clearOut.kind === 'play' && occOut.kind === 'play') {
      expect(occOut.plan.gain).toBeCloseTo(clearOut.plan.gain * OCCLUSION_MIN_GAIN, 5);
      expect(filters.length).toBe(2); // 1 master filter + 1 per-voice occlusion filter
      expect(filters[1]!.frequency.value).toBeCloseTo(OCCLUSION_CLOSED_CUTOFF_HZ, 1);

      expect(backend.setVoiceOcclusion(occOut.plan.voiceId!, 0.5)).toBe(true);
      expect(backend.getVoiceOcclusion(occOut.plan.voiceId!)).toBeCloseTo(0.5, 5);
      expect(filters[1]!.frequency.value).toBeCloseTo(computeOcclusionCutoffHz(0.5), 1);
    }
  });
});
