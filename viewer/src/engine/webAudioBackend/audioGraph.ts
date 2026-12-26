import { clamp, generateImpulseResponseSamples } from './dspMath';
import type { AudioBus, AudioPlayPlan } from './types';

export interface AudioBusGraphNodes {
  busNodes: Partial<Record<AudioBus, GainNode>>;
  masterFilterNode: BiquadFilterNode | null;
  bgmDuckNode: GainNode | null;
  reverbConvolver: ConvolverNode | null;
  reverbReturnNode: GainNode | null;
  reverbSendSfxNode: GainNode | null;
  reverbSendBgmNode: GainNode | null;
}

export interface AudioBusGraphConfig {
  muted: boolean;
  busGains: Readonly<Record<AudioBus, number>>;
  lowPassCutoffHz: number;
  lowPassQ: number;
  reverbDurationSec: number;
  reverbSendSfx: number;
  reverbSendBgm: number;
}

export function createAudioBusGraph(
  ctx: AudioContext,
  config: AudioBusGraphConfig,
): AudioBusGraphNodes {
  const master = ctx.createGain();
  master.gain.value = config.muted ? 0 : config.busGains.master;
  master.connect(ctx.destination);

  let masterFilterNode: BiquadFilterNode | null = null;
  let reverbConvolver: ConvolverNode | null = null;
  let reverbReturnNode: GainNode | null = null;
  let reverbSendSfxNode: GainNode | null = null;
  let reverbSendBgmNode: GainNode | null = null;

  // Optional master low-pass filter node (pause / underwater muffle).
  let masterInput: AudioNode = master;
  if (typeof ctx.createBiquadFilter === 'function') {
    const filter = ctx.createBiquadFilter();
    filter.type = 'lowpass';
    filter.frequency.value = config.lowPassCutoffHz;
    filter.Q.value = config.lowPassQ;
    filter.connect(master);
    masterFilterNode = filter;
    masterInput = filter;
  }

  // Optional procedural IR convolver reverb send/return bus.
  if (typeof ctx.createConvolver === 'function' && typeof ctx.createBuffer === 'function') {
    const convolver = ctx.createConvolver();
    const sampleRate = ctx.sampleRate || 48000;
    const frames = Math.max(1, Math.floor(sampleRate * config.reverbDurationSec));
    const irBuffer = ctx.createBuffer(2, frames, sampleRate);
    if (typeof irBuffer.getChannelData === 'function') {
      irBuffer.getChannelData(0).set(
        generateImpulseResponseSamples(sampleRate, config.reverbDurationSec, 2.8, 1),
      );
      irBuffer.getChannelData(1).set(
        generateImpulseResponseSamples(sampleRate, config.reverbDurationSec, 2.8, 2),
      );
    }
    convolver.buffer = irBuffer;
    const reverbReturn = ctx.createGain();
    reverbReturn.gain.value = 1.0;
    convolver.connect(reverbReturn);
    reverbReturn.connect(masterInput);

    const sfxSend = ctx.createGain();
    sfxSend.gain.value = config.reverbSendSfx;
    sfxSend.connect(convolver);

    const bgmSend = ctx.createGain();
    bgmSend.gain.value = config.reverbSendBgm;
    bgmSend.connect(convolver);

    reverbConvolver = convolver;
    reverbReturnNode = reverbReturn;
    reverbSendSfxNode = sfxSend;
    reverbSendBgmNode = bgmSend;
  }

  // BGM bus -> sidechain ducking gain -> master input (+ optional reverb send).
  const bgmDuck = ctx.createGain();
  bgmDuck.gain.value = 1.0;
  bgmDuck.connect(masterInput);

  const bgm = ctx.createGain();
  bgm.gain.value = config.busGains.bgm;
  bgm.connect(bgmDuck);
  if (reverbSendBgmNode) {
    bgm.connect(reverbSendBgmNode);
  }

  const sfx = ctx.createGain();
  sfx.gain.value = config.busGains.sfx;
  sfx.connect(masterInput);
  if (reverbSendSfxNode) {
    sfx.connect(reverbSendSfxNode);
  }

  const ui = ctx.createGain();
  ui.gain.value = config.busGains.ui;
  ui.connect(masterInput);

  return {
    busNodes: { master, bgm, sfx, ui },
    masterFilterNode,
    bgmDuckNode: bgmDuck,
    reverbConvolver,
    reverbReturnNode,
    reverbSendSfxNode,
    reverbSendBgmNode,
  };
}

export function buildOutputNode(
  ctx: AudioContext,
  busNodes: Partial<Record<AudioBus, GainNode>>,
  plan: AudioPlayPlan,
): AudioNode {
  const busNode = busNodes[plan.bus] ?? ctx.destination;
  if (plan.pan !== 0 && typeof ctx.createStereoPanner === 'function') {
    const panner = ctx.createStereoPanner();
    panner.pan.value = clamp(plan.pan, -1, 1);
    panner.connect(busNode);
    return panner;
  }
  return busNode;
}

export function playProceduralFallback(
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
