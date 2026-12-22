/**
 * Backwards-compatible wrapper around `WebAudioBackend` consuming deterministic `PresentationCue`s.
 */

import type { PresentationCueRecord } from './types';
import {
  DEFAULT_AUDIO_TABLE,
  WebAudioBackend,
  type AudioBus,
  type AudioTableSpec,
} from './webAudioBackend';

export { WebAudioBackend, DEFAULT_AUDIO_TABLE };
export type { AudioBus, AudioTableSpec };

export class AudioCueSynth {
  private readonly backend: WebAudioBackend;

  constructor(table: AudioTableSpec = DEFAULT_AUDIO_TABLE) {
    this.backend = new WebAudioBackend({ table });
  }

  getBackend(): WebAudioBackend {
    return this.backend;
  }

  setMuted(muted: boolean): void {
    this.backend.setMuted(muted);
  }

  isMuted(): boolean {
    return this.backend.isMuted();
  }

  setBusGain(bus: AudioBus, gain: number): void {
    this.backend.setBusGain(bus, gain);
  }

  getBusGain(bus: AudioBus): number {
    return this.backend.getBusGain(bus);
  }

  updateListener(x: number, y: number): void {
    this.backend.updateListener(x, y);
  }

  ingest(cues: readonly PresentationCueRecord[], nowMs?: number): number {
    return this.backend.ingest(cues, nowMs);
  }

  playCue(cueId: string, intensity = 0.5, x = 0, y = 0, nowMs?: number): void {
    this.backend.playCue(cueId, intensity, x, y, nowMs);
  }

  stopAll(): void {
    this.backend.stopAll();
  }
}
