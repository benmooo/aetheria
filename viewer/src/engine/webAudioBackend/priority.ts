import { computeOcclusionCutoffHz, computeOcclusionGain, sanitizeOcclusion } from './dspMath';
import type { AudioPlayPlan, VoicePriority, VoiceStealStats } from './types';

export interface ActiveVoiceRecord {
  id: number;
  cueId: string;
  priority: VoicePriority;
  expiresAtMs: number;
  createdSeq: number;
  occlusion: number;
  baseGain: number;
  sourceNode?: AudioBufferSourceNode | null;
  filterNode?: BiquadFilterNode | null;
  gainNode?: GainNode | null;
}

export function priorityRank(priority: VoicePriority): number {
  switch (priority) {
    case 'critical':
      return 3;
    case 'high':
      return 2;
    case 'normal':
      return 1;
    case 'low':
    default:
      return 0;
  }
}

export function resolveCuePriority(
  overridePriority?: VoicePriority,
  cuePriority?: VoicePriority,
): VoicePriority {
  return overridePriority ?? cuePriority ?? 'normal';
}

/**
 * Deterministically selects the lowest-priority (oldest on ties) voice index to steal.
 * When `allowEqualSteal` is false, only voices strictly lower than `incomingPriority` can be stolen.
 */
export function selectVoiceToSteal(
  voices: readonly ActiveVoiceRecord[],
  incomingPriority: VoicePriority,
  allowEqualSteal = false,
): number | null {
  if (voices.length === 0) return null;
  let bestIdx = 0;
  let best = voices[0]!;
  for (let i = 1; i < voices.length; i += 1) {
    const cur = voices[i]!;
    const bestRank = priorityRank(best.priority);
    const curRank = priorityRank(cur.priority);
    if (curRank < bestRank || (curRank === bestRank && cur.createdSeq < best.createdSeq)) {
      bestIdx = i;
      best = cur;
    }
  }
  const incomingRank = priorityRank(incomingPriority);
  const victimRank = priorityRank(best.priority);
  const canSteal = allowEqualSteal ? victimRank <= incomingRank : victimRank < incomingRank;
  return canSteal ? bestIdx : null;
}

export class VoicePriorityPool {
  private voices: ActiveVoiceRecord[] = [];
  private nextId = 1;
  private nextSeq = 1;
  private stats: VoiceStealStats = { stolenVoices: 0, rejectedVoices: 0 };

  pruneExpired(nowMs: number): void {
    if (this.voices.length === 0) return;
    this.voices = this.voices.filter((v) => v.expiresAtMs > nowMs);
  }

  countActive(nowMs: number): number {
    this.pruneExpired(nowMs);
    return this.voices.length;
  }

  countForCue(cueId: string, nowMs: number): number {
    this.pruneExpired(nowMs);
    let count = 0;
    for (const v of this.voices) {
      if (v.cueId === cueId) count += 1;
    }
    return count;
  }

  getActiveVoices(nowMs: number): readonly ActiveVoiceRecord[] {
    this.pruneExpired(nowMs);
    return this.voices;
  }

  getStealStats(): VoiceStealStats {
    return { ...this.stats };
  }

  resetStats(): void {
    this.stats = { stolenVoices: 0, rejectedVoices: 0 };
  }

  clear(): void {
    for (const v of this.voices) {
      if (v.sourceNode) {
        try {
          v.sourceNode.stop();
        } catch {
          // Already stopped.
        }
      }
    }
    this.voices = [];
  }

  tryAcquireSlot(
    cueId: string,
    priority: VoicePriority,
    expiresAtMs: number,
    occlusion: number,
    baseGain: number,
    globalMaxVoices: number,
    nowMs: number,
    allowEqualSteal = false,
  ): { acquired: true; voiceId: number; stolenId: number | null } | { acquired: false } {
    this.pruneExpired(nowMs);
    let stolenId: number | null = null;
    if (this.voices.length >= Math.max(1, globalMaxVoices)) {
      const victimIdx = selectVoiceToSteal(this.voices, priority, allowEqualSteal);
      if (victimIdx === null) {
        this.stats.rejectedVoices += 1;
        return { acquired: false };
      }
      const [victim] = this.voices.splice(victimIdx, 1);
      if (victim) {
        stolenId = victim.id;
        if (victim.sourceNode) {
          try {
            victim.sourceNode.stop();
          } catch {
            // Already stopped.
          }
        }
      }
      this.stats.stolenVoices += 1;
    }

    const id = this.nextId;
    this.nextId += 1;
    const seq = this.nextSeq;
    this.nextSeq += 1;
    this.voices.push({
      id,
      cueId,
      priority,
      expiresAtMs,
      createdSeq: seq,
      occlusion: sanitizeOcclusion(occlusion),
      baseGain,
    });
    return { acquired: true, voiceId: id, stolenId };
  }

  setVoiceBaseGain(voiceId: number, baseGain: number): void {
    const v = this.voices.find((item) => item.id === voiceId);
    if (v) v.baseGain = baseGain;
  }

  attachNodes(
    voiceId: number,
    sourceNode: AudioBufferSourceNode,
    filterNode: BiquadFilterNode | null,
    gainNode: GainNode,
  ): void {
    const v = this.voices.find((item) => item.id === voiceId);
    if (!v) return;
    v.sourceNode = sourceNode;
    v.filterNode = filterNode;
    v.gainNode = gainNode;
  }

  setVoiceOcclusion(voiceId: number, occlusion: number): boolean {
    const v = this.voices.find((item) => item.id === voiceId);
    if (!v) return false;
    const occ = sanitizeOcclusion(occlusion);
    v.occlusion = occ;
    if (v.filterNode) {
      v.filterNode.frequency.value = computeOcclusionCutoffHz(occ);
    }
    if (v.gainNode) {
      v.gainNode.gain.value = Math.min(1.0, v.baseGain * computeOcclusionGain(occ));
    }
    return true;
  }

  getVoiceOcclusion(voiceId: number): number | null {
    const v = this.voices.find((item) => item.id === voiceId);
    return v ? v.occlusion : null;
  }
}

export function dispatchDecodedVoiceWithOcclusion(
  ctx: AudioContext,
  targetNode: AudioNode,
  decoded: AudioBuffer,
  plan: AudioPlayPlan,
  pool: VoicePriorityPool,
): void {
  const src = ctx.createBufferSource();
  src.buffer = decoded;
  src.playbackRate.value = plan.pitch;

  const gain = ctx.createGain();
  // `plan.gain` already includes occlusion gain scaling when planned; clamp cleanly.
  gain.gain.value = Math.min(1.0, plan.gain);

  let filterNode: BiquadFilterNode | null = null;
  if (plan.occlusion > 1e-4 && typeof ctx.createBiquadFilter === 'function') {
    const filter = ctx.createBiquadFilter();
    filter.type = 'lowpass';
    filter.frequency.value = computeOcclusionCutoffHz(plan.occlusion);
    filter.Q.value = Math.SQRT1_2;
    src.connect(filter).connect(gain).connect(targetNode);
    filterNode = filter;
  } else {
    src.connect(gain).connect(targetNode);
  }
  src.start(ctx.currentTime);

  if (plan.voiceId !== undefined) {
    pool.attachNodes(plan.voiceId, src, filterNode, gain);
  }
}
