import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_AUDIO_TABLE,
  DEFAULT_LOWPASS_OPEN_HZ,
  DEFAULT_LOWPASS_PAUSE_HZ,
  DEFAULT_LOWPASS_UNDERWATER_HZ,
  DEFAULT_LOWPASS_UNDERWATER_Q,
  WebAudioBackend,
  computeAdaptiveLayerGains,
  computeSpatialAudio,
  generateImpulseResponseSamples,
  samplePitchJitter,
  type AudioTableSpec,
} from '../webAudioBackend';

function makeTestTable(): AudioTableSpec {
  return {
    buses: { master_gain: 1.0, bgm_gain: 0.7, sfx_gain: 0.8, ui_gain: 0.5 },
    cue: {
      fire: {
        asset: 'pulse',
        bus: 'sfx',
        gain: 0.5,
        pitch_jitter: 0.1,
        min_interval_ms: 50,
        max_voices: 2,
        spatial_falloff_radius: 200,
      },
      ui_ok: {
        asset: 'click',
        bus: 'ui',
        gain: 1.0,
        pitch_jitter: 0,
        min_interval_ms: 0,
        max_voices: 4,
        spatial_falloff_radius: 0,
      },
    },
    bgm: {
      hub: {
        asset: 'hub_track',
        bus: 'bgm',
        gain: 0.6,
        looping: true,
        crossfade_ms: 300,
      },
    },
  };
}

interface ParamRampRecord {
  op: 'set' | 'linear' | 'cancel';
  value?: number;
  time: number;
}

function makeMockParam(initial = 1) {
  const ops: ParamRampRecord[] = [];
  const param = {
    value: initial,
    ops,
    setValueAtTime(v: number, t: number) {
      param.value = v;
      ops.push({ op: 'set', value: v, time: t });
    },
    linearRampToValueAtTime(v: number, t: number) {
      param.value = v;
      ops.push({ op: 'linear', value: v, time: t });
    },
    exponentialRampToValueAtTime(v: number, t: number) {
      param.value = v;
      ops.push({ op: 'linear', value: v, time: t });
    },
    cancelScheduledValues(t: number) {
      ops.push({ op: 'cancel', time: t });
    },
  };
  return param;
}

function makeFullMockAudioContext() {
  const gains: Array<{ gain: ReturnType<typeof makeMockParam>; connections: unknown[] }> = [];
  const filters: Array<{
    type: string;
    frequency: ReturnType<typeof makeMockParam>;
    Q: ReturnType<typeof makeMockParam>;
    connections: unknown[];
  }> = [];
  const convolvers: Array<{ buffer: unknown; connections: unknown[] }> = [];
  const sources: Array<{
    buffer: unknown;
    loop: boolean;
    started: boolean;
    stopped: boolean;
    playbackRate: { value: number };
  }> = [];
  let decodedCalls = 0;

  const destination = { kind: 'destination' };
  const ctx = {
    state: 'running',
    currentTime: 10.0,
    sampleRate: 48000,
    destination,
    createGain: () => {
      const node = {
        gain: makeMockParam(1),
        connections: [] as unknown[],
        connect(target: unknown) {
          node.connections.push(target);
          return target;
        },
      };
      gains.push(node);
      return node;
    },
    createBiquadFilter: () => {
      const node = {
        type: 'lowpass',
        frequency: makeMockParam(20000),
        Q: makeMockParam(0.707),
        connections: [] as unknown[],
        connect(target: unknown) {
          node.connections.push(target);
          return target;
        },
      };
      filters.push(node);
      return node;
    },
    createConvolver: () => {
      const node = {
        buffer: null as unknown,
        connections: [] as unknown[],
        connect(target: unknown) {
          node.connections.push(target);
          return target;
        },
      };
      convolvers.push(node);
      return node;
    },
    createBuffer: (channels: number, length: number, sampleRate: number) => {
      const data = Array.from({ length: channels }, () => new Float32Array(length));
      return {
        numberOfChannels: channels,
        length,
        sampleRate,
        duration: length / sampleRate,
        getChannelData: (ch: number) => data[ch]!,
      };
    },
    createBufferSource: () => {
      const src = {
        buffer: null as unknown,
        loop: false,
        started: false,
        stopped: false,
        playbackRate: { value: 1 },
        connect(target: unknown) {
          return target;
        },
        start() {
          src.started = true;
        },
        stop() {
          src.stopped = true;
        },
      };
      sources.push(src);
      return src;
    },
    createStereoPanner: () => ({
      pan: { value: 0 },
      connect(target: unknown) {
        return target;
      },
    }),
    createOscillator: () => ({
      type: 'sine',
      frequency: makeMockParam(440),
      connect(target: unknown) {
        return target;
      },
      start() {},
      stop() {},
    }),
    decodeAudioData: async () => {
      decodedCalls += 1;
      return { duration: 1.5 } as AudioBuffer;
    },
  };

  return {
    ctx: ctx as unknown as AudioContext,
    gains,
    filters,
    convolvers,
    sources,
    getDecodedCalls: () => decodedCalls,
  };
}

describe('WebAudioBackend spatial, bus, debounce, and polyphony logic', () => {
  test('computeSpatialAudio matches quadratic distance attenuation and linear stereo pan', () => {
    const center = computeSpatialAudio(100, 100, 100, 100, 200);
    expect(center).toEqual({ distance: 0, attenuation: 1, pan: 0 });

    const rightHalf = computeSpatialAudio(200, 100, 100, 100, 200);
    expect(rightHalf).not.toBeNull();
    expect(rightHalf!.distance).toBeCloseTo(100, 5);
    expect(rightHalf!.attenuation).toBeCloseTo(0.25, 5);
    expect(rightHalf!.pan).toBeCloseTo(0.5, 5);

    const left = computeSpatialAudio(0, 100, 100, 100, 200);
    expect(left!.pan).toBeCloseTo(-0.5, 5);

    expect(computeSpatialAudio(300, 100, 100, 100, 200)).toBeNull();
    expect(computeSpatialAudio(999, 999, 0, 0, 0)).toEqual({
      distance: 0,
      attenuation: 1,
      pan: 0,
    });
  });

  test('samplePitchJitter stays bounded around 1.0', () => {
    expect(samplePitchJitter(0, 0.99)).toBe(1.0);
    expect(samplePitchJitter(0.1, 0)).toBeCloseTo(0.9, 5);
    expect(samplePitchJitter(0.1, 0.5)).toBeCloseTo(1.0, 5);
    expect(samplePitchJitter(0.1, 1)).toBeCloseTo(1.1, 5);
  });

  test('applies bus gains, debounce, per-cue max_voices, and global polyphony caps', () => {
    const backend = new WebAudioBackend({
      table: makeTestTable(),
      globalMaxVoices: 3,
      defaultVoiceDurationMs: 200,
      randomFn: () => 0.75, // +0.5 * 0.1 = +0.05 pitch
    });
    backend.updateListener(0, 0);

    // First shot plays with master(1.0) * sfx(0.8) * cue(0.5) * intensity(1.0) * atten(1.0) = 0.4
    const p1 = backend.planCue({ tick: 1, cue_id: 'fire', x: 0, y: 0, intensity: 1.0 }, 1000);
    expect(p1.kind).toBe('play');
    if (p1.kind === 'play') {
      expect(p1.plan.gain).toBeCloseTo(0.4, 5);
      expect(p1.plan.pitch).toBeCloseTo(1.05, 5);
      expect(p1.plan.pan).toBe(0);
    }

    // Immediate retry within 50ms is debounced.
    const p2 = backend.planCue({ tick: 2, cue_id: 'fire', x: 0, y: 0, intensity: 1.0 }, 1020);
    expect(p2).toEqual({ kind: 'drop', cueId: 'fire', reason: 'debounced' });

    // After debounce window, second voice plays.
    const p3 = backend.planCue({ tick: 3, cue_id: 'fire', x: 50, y: 0, intensity: 1.0 }, 1060);
    expect(p3.kind).toBe('play');

    // Third overlapping voice hits per-cue max_voices (2).
    const p4 = backend.planCue({ tick: 4, cue_id: 'fire', x: 0, y: 0, intensity: 1.0 }, 1120);
    expect(p4).toEqual({ kind: 'drop', cueId: 'fire', reason: 'voice_cap' });

    // One UI cue fits within globalMaxVoices=3, next hits global cap.
    const p5 = backend.planCue({ tick: 5, cue_id: 'ui_ok', x: 0, y: 0, intensity: 1.0 }, 1120);
    expect(p5.kind).toBe('play');
    const p6 = backend.planCue({ tick: 6, cue_id: 'ui_ok', x: 0, y: 0, intensity: 1.0 }, 1125);
    expect(p6).toEqual({ kind: 'drop', cueId: 'ui_ok', reason: 'global_voice_cap' });

    // After voices expire at 1200/1260ms, cue plays again.
    const p7 = backend.planCue({ tick: 7, cue_id: 'fire', x: 0, y: 0, intensity: 1.0 }, 1400);
    expect(p7.kind).toBe('play');

    // Out-of-range spatial cue dropped.
    const p8 = backend.planCue({ tick: 8, cue_id: 'fire', x: 500, y: 0, intensity: 1.0 }, 1500);
    expect(p8).toEqual({ kind: 'drop', cueId: 'fire', reason: 'out_of_range' });

    // Mute drops cues cleanly.
    backend.setMuted(true);
    const p9 = backend.planCue({ tick: 9, cue_id: 'ui_ok', x: 0, y: 0, intensity: 1.0 }, 1500);
    expect(p9).toEqual({ kind: 'drop', cueId: 'ui_ok', reason: 'muted' });

    backend.setMuted(false);
    backend.setBusGain('sfx', 0);
    const p10 = backend.planCue({ tick: 10, cue_id: 'fire', x: 0, y: 0, intensity: 1.0 }, 1600);
    expect(p10).toEqual({ kind: 'drop', cueId: 'fire', reason: 'zero_gain' });

    const stats = backend.getStats(1600);
    expect(stats.played).toBe(4);
    expect(stats.droppedDebounced).toBe(1);
    expect(stats.droppedVoiceCap).toBe(1);
    expect(stats.droppedGlobalCap).toBe(1);
    expect(stats.droppedOutOfRange).toBe(1);
    expect(stats.droppedMuted).toBe(1);
    expect(stats.droppedZeroGain).toBe(1);
  });

  test('ingest extracts camera_shake and dispatches cues cleanly', () => {
    const backend = new WebAudioBackend({ table: DEFAULT_AUDIO_TABLE });
    const shake = backend.ingest(
      [
        { tick: 1, cue_id: 'camera_shake', x: 0, y: 0, intensity: 6 },
        { tick: 1, cue_id: 'sfx_pulse_fire', x: 0, y: 0, intensity: 0.7 },
        { tick: 1, cue_id: 'unknown_visual_cue', x: 0, y: 0, intensity: 1.0 },
      ],
      2000,
    );
    expect(shake).toBe(6);
    expect(backend.getStats(2000).played).toBe(1);
    expect(backend.getStats(2000).droppedUnknown).toBe(1);
    expect(backend.setBgm('bgm_hub')).toBe(true);
    expect(backend.getCurrentBgm()).toBe('bgm_hub');
    backend.stopAll();
    expect(backend.getCurrentBgm()).toBeNull();
  });

  test('loadAsset uses real decodeAudioData hook when AudioContext provides it', async () => {
    const mock = makeFullMockAudioContext();
    const backend = new WebAudioBackend({ table: makeTestTable(), audioContext: mock.ctx });
    const ok = await backend.loadAsset('pulse', new ArrayBuffer(16));
    expect(ok).toBe(true);
    expect(mock.getDecodedCalls()).toBe(1);
    expect(backend.hasDecodedAsset('pulse')).toBe(true);
  });
});

describe('WebAudioBackend DSP (low-pass filter, reverb send, sidechain ducking, adaptive BGM)', () => {
  test('generateImpulseResponseSamples is deterministic, finite, and exponentially decaying', () => {
    const a = generateImpulseResponseSamples(16000, 0.5, 2.8, 1);
    const b = generateImpulseResponseSamples(16000, 0.5, 2.8, 1);
    expect(a.length).toBe(8000);
    expect(Array.from(a)).toEqual(Array.from(b));
    expect(Math.abs(a[a.length - 1]!)).toBeLessThan(0.01);
  });

  test('low-pass filter toggles pause and underwater muffle frequencies cleanly', () => {
    const mock = makeFullMockAudioContext();
    const backend = new WebAudioBackend({ table: makeTestTable(), audioContext: mock.ctx });
    expect(mock.filters.length).toBe(1);
    const filter = mock.filters[0]!;
    expect(filter.type).toBe('lowpass');

    backend.setPausedMuffle(true, 100);
    expect(backend.getDspState().pausedMuffle).toBe(true);
    expect(backend.getDspState().lowPassCutoffHz).toBe(DEFAULT_LOWPASS_PAUSE_HZ);
    expect(filter.frequency.ops.some((op) => op.op === 'linear' && op.value === DEFAULT_LOWPASS_PAUSE_HZ)).toBe(true);

    backend.setPausedMuffle(false, 80);
    backend.setUnderwaterMuffle(true, 120);
    expect(backend.getDspState().lowPassCutoffHz).toBe(DEFAULT_LOWPASS_UNDERWATER_HZ);
    expect(backend.getDspState().lowPassQ).toBeCloseTo(DEFAULT_LOWPASS_UNDERWATER_Q, 3);

    backend.setUnderwaterMuffle(false, 80);
    expect(backend.getDspState().lowPassCutoffHz).toBe(DEFAULT_LOWPASS_OPEN_HZ);
  });

  test('reverb ConvolverNode send and sidechain BGM ducking schedule envelopes cleanly', () => {
    const mock = makeFullMockAudioContext();
    const backend = new WebAudioBackend({
      table: makeTestTable(),
      audioContext: mock.ctx,
      reverbDurationSec: 0.4,
      reverbSendSfx: 0.25,
      reverbSendBgm: 0.1,
    });
    expect(mock.convolvers.length).toBe(1);
    expect(mock.convolvers[0]!.buffer).not.toBeNull();
    expect(backend.getReverbSend('sfx')).toBeCloseTo(0.25, 5);
    expect(backend.getReverbSend('bgm')).toBeCloseTo(0.1, 5);

    backend.setReverbSend(0.6, 'sfx');
    backend.setReverbSend(0.35, 'bgm');
    expect(backend.getReverbSend('sfx')).toBeCloseTo(0.6, 5);
    expect(backend.getReverbSend('bgm')).toBeCloseTo(0.35, 5);

    // Sidechain ducking node is wired between bgm bus and master filter (gain node index 4).
    const duckNode = mock.gains[4]!;
    backend.triggerDuck(0.5, 20, 60, 200);
    expect(backend.getDspState().duckTargetGain).toBeCloseTo(0.5, 5);
    expect(duckNode.gain.ops.some((op) => op.op === 'linear' && op.value === 0.5)).toBe(true);
    expect(duckNode.gain.ops.some((op) => op.op === 'linear' && op.value === 1.0)).toBe(true);

    // Auto-duck triggers on high-intensity SFX cue.
    const opsBefore = duckNode.gain.ops.length;
    backend.playCue('fire', 0.9, 0, 0, 3000);
    expect(duckNode.gain.ops.length).toBeGreaterThan(opsBefore);
  });

  test('adaptive BGM crossfades across ambient/explore/combat/boss stems and stops cleanly', async () => {
    expect(computeAdaptiveLayerGains('ambient')).toEqual({ ambient: 1, explore: 0, combat: 0, boss: 0 });
    expect(computeAdaptiveLayerGains('boss').boss).toBe(1);

    const mock = makeFullMockAudioContext();
    const backend = new WebAudioBackend({ table: makeTestTable(), audioContext: mock.ctx });
    await backend.loadAsset('stem_ambient', new ArrayBuffer(8));
    await backend.loadAsset('stem_explore', new ArrayBuffer(8));
    await backend.loadAsset('stem_combat', new ArrayBuffer(8));
    await backend.loadAsset('stem_boss', new ArrayBuffer(8));

    backend.setAdaptiveMusicLayers({
      ambient: 'stem_ambient',
      explore: 'stem_explore',
      combat: 'stem_combat',
      boss: 'stem_boss',
    });

    expect(backend.startAdaptiveMusic(250)).toBe(true);
    expect(mock.sources.length).toBe(4);
    expect(mock.sources.every((s) => s.started && s.loop)).toBe(true);
    expect(backend.getDspState().adaptiveActive).toBe(true);

    backend.setMusicIntensity('combat', 400);
    expect(backend.getMusicIntensity()).toBe('combat');
    expect(backend.getAdaptiveLayerGains().combat).toBe(1.0);
    expect(backend.getAdaptiveLayerGains().boss).toBe(0.0);

    backend.setMusicIntensity('boss', 300);
    expect(backend.getMusicIntensity()).toBe('boss');
    expect(backend.getAdaptiveLayerGains().boss).toBe(1.0);

    backend.stopAll();
    expect(mock.sources.every((s) => s.stopped)).toBe(true);
    expect(backend.getDspState().adaptiveActive).toBe(false);
  });
});
