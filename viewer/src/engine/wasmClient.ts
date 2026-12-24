/** Zero-dependency typed TypeScript wrapper around `aetheria_wasm.wasm`. */

import type { RenderScene } from './webgpuPresenter';
import type {
  ScriptCapabilitiesReport,
  ScriptIntentValidateInput,
  ScriptIntentValidateReport,
} from './scriptBridge';
import type {
  AudioInspectReport,
  HudOverlayPayload,
  UiScreenValidationInput,
  UiValidationReport,
} from './uiOverlay';
import type {
  BenchmarkResult,
  KnobDescriptor,
  KnobPatchResponse,
  ReachabilityReport,
  RewindResult,
  SemanticDigest,
  StepResult,
} from './types';

interface AetheriaWasmExports {
  memory: WebAssembly.Memory;
  aetheria_alloc(len: number): number;
  aetheria_dealloc(ptr: number, len: number): void;
  aetheria_result_ptr(): number;
  aetheria_rgba_ptr(): number;
  aetheria_create_world(
    levelPtr: number,
    levelLen: number,
    seedLo: number,
    seedHi: number,
    checkpointEvery: number,
  ): number;
  aetheria_destroy_world(handle: number): void;
  aetheria_step(
    handle: number,
    moveX: number,
    moveY: number,
    aimX: number,
    aimY: number,
    buttons: number,
    ticks: number,
  ): number;
  aetheria_rewind(handle: number, targetTick: number): number;
  aetheria_render_rgba(handle: number, width: number, height: number, layerMask: number): number;
  aetheria_get_digest(handle: number, maxTokens: number): number;
  aetheria_get_draw_list(handle: number, layerMask: number): number;
  aetheria_get_knobs(handle: number): number;
  aetheria_patch_knob(handle: number, jsonPtr: number, jsonLen: number): number;
  aetheria_verify_reachability(handle: number): number;
  aetheria_export_replay(handle: number): number;
  aetheria_run_benchmark(ticks: number): number;
  aetheria_ui_validate_json?(jsonPtr: number, jsonLen: number): number;
  aetheria_audio_inspect_json?(jsonPtr: number, jsonLen: number): number;
  aetheria_render_hud_frame?(
    handle: number,
    width: number,
    height: number,
    layerMask: number,
    hudPtr: number,
    hudLen: number,
  ): number;
  aetheria_script_capabilities_json?(): number;
  aetheria_script_validate_intent_json?(jsonPtr: number, jsonLen: number): number;
  export_render_scene_json?(handle: number, width: number, height: number, layerMask: number): number;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

const PATCHABLE_WEAPON_FIELDS = new Set([
  'damage_bp',
  'cooldown_ticks',
  'burst_count',
  'knockback_impulse',
]);

const PATCHABLE_ENEMY_FIELDS = new Set([
  'hp_bp',
  'move_speed',
  'telegraph_ticks',
  'damage_bp',
]);

function knobRangeForField(field: string, baseline: number): { min: number; max: number; step: number } {
  switch (field) {
    case 'damage_bp':
    case 'hp_bp':
      return { min: 100, max: Math.max(baseline * 4, 10_000), step: 100 };
    case 'cooldown_ticks':
    case 'telegraph_ticks':
      return { min: 1, max: Math.max(baseline * 3, 60), step: 1 };
    case 'burst_count':
      return { min: 1, max: 12, step: 1 };
    case 'knockback_impulse':
      return { min: 0, max: Math.max(baseline * 3, 400), step: 10 };
    case 'move_speed':
      return { min: 0, max: Math.max(baseline * 3, 200), step: 4 };
    default:
      return {
        min: 0,
        max: Math.max(baseline * 3, 100),
        step: Number.isInteger(baseline) ? 1 : 0.5,
      };
  }
}

/** Flattens the `{ spec_hash, weapons, enemies, overrides }` JSON returned by `aetheria_get_knobs`. */
export function normalizeKnobsPayload(payload: unknown): KnobDescriptor[] {
  if (!payload || typeof payload !== 'object') {
    return [];
  }
  const root = payload as Record<string, unknown>;
  const out: KnobDescriptor[] = [];

  const weapons = root.weapons;
  if (weapons && typeof weapons === 'object') {
    for (const [id, entry] of Object.entries(weapons as Record<string, unknown>)) {
      if (!entry || typeof entry !== 'object') continue;
      for (const [field, val] of Object.entries(entry as Record<string, unknown>)) {
        if (!PATCHABLE_WEAPON_FIELDS.has(field)) continue;
        if (typeof val !== 'number' || !Number.isFinite(val)) continue;
        const range = knobRangeForField(field, val);
        out.push({ scope: 'weapon', id, field, value: val, baseline: val, ...range });
      }
    }
  }

  const enemies = root.enemies;
  if (enemies && typeof enemies === 'object') {
    for (const [id, entry] of Object.entries(enemies as Record<string, unknown>)) {
      if (!entry || typeof entry !== 'object') continue;
      for (const [field, val] of Object.entries(entry as Record<string, unknown>)) {
        if (!PATCHABLE_ENEMY_FIELDS.has(field)) continue;
        if (typeof val !== 'number' || !Number.isFinite(val)) continue;
        const range = knobRangeForField(field, val);
        out.push({ scope: 'enemy', id, field, value: val, baseline: val, ...range });
      }
    }
  }

  return out;
}

export class AetheriaWasmClient {
  private readonly exports: AetheriaWasmExports;

  private constructor(instance: WebAssembly.Instance) {
    this.exports = instance.exports as unknown as AetheriaWasmExports;
  }

  /** Loads and instantiates `aetheria_wasm.wasm` from a URL (defaults to `/aetheria_wasm.wasm`). */
  static async loadFromUrl(url = '/aetheria_wasm.wasm'): Promise<AetheriaWasmClient> {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`Failed to fetch WASM (${response.status}): ${url}`);
    }
    const bytes = await response.arrayBuffer();
    return AetheriaWasmClient.loadFromBytes(bytes);
  }

  /** Instantiates `aetheria_wasm.wasm` directly from bytes (works in browser, Bun, and Node). */
  static async loadFromBytes(bytes: BufferSource): Promise<AetheriaWasmClient> {
    const module = await WebAssembly.compile(bytes);
    const instance = await WebAssembly.instantiate(module, {});
    return new AetheriaWasmClient(instance);
  }

  private withUtf8<T>(text: string, fn: (ptr: number, len: number) => T): T {
    const encoded = encoder.encode(text);
    const len = encoded.byteLength;
    const ptr = len > 0 ? this.exports.aetheria_alloc(len) : 0;
    if (len > 0) {
      new Uint8Array(this.exports.memory.buffer, ptr, len).set(encoded);
    }
    try {
      return fn(ptr, len);
    } finally {
      if (len > 0) {
        this.exports.aetheria_dealloc(ptr, len);
      }
    }
  }

  private readResultString(len: number): string {
    if (len === 0) return '';
    const ptr = this.exports.aetheria_result_ptr();
    const bytes = new Uint8Array(this.exports.memory.buffer, ptr, len);
    return decoder.decode(bytes);
  }

  private readResultJson<T>(len: number, context: string): T {
    const raw = this.readResultString(len);
    if (!raw) {
      throw new Error(`WASM ${context} returned empty result buffer`);
    }
    const parsed = JSON.parse(raw) as T & { error?: string };
    if (
      parsed &&
      typeof parsed === 'object' &&
      'error' in parsed &&
      typeof parsed.error === 'string' &&
      Object.keys(parsed).length === 1
    ) {
      throw new Error(`WASM ${context} error: ${parsed.error}`);
    }
    return parsed;
  }

  createWorld(
    levelId = 'floor_01_hub',
    seedLo = 0x00000001,
    seedHi = 0xae74e21a,
    checkpointEvery = 60,
  ): number {
    const handle = this.withUtf8(levelId, (ptr, len) =>
      this.exports.aetheria_create_world(ptr, len, seedLo >>> 0, seedHi >>> 0, checkpointEvery >>> 0),
    );
    if (handle === 0) {
      throw new Error(`Failed to create WASM world for level "${levelId}"`);
    }
    return handle;
  }

  destroyWorld(handle: number): void {
    if (handle > 0) {
      this.exports.aetheria_destroy_world(handle);
    }
  }

  step(
    handle: number,
    moveX: number,
    moveY: number,
    aimX: number,
    aimY: number,
    buttons: number,
    ticks = 1,
  ): StepResult {
    const len = this.exports.aetheria_step(
      handle,
      moveX | 0,
      moveY | 0,
      aimX | 0,
      aimY | 0,
      buttons >>> 0,
      ticks >>> 0,
    );
    return this.readResultJson<StepResult>(len, 'step');
  }

  rewind(handle: number, targetTick: number): RewindResult {
    const len = this.exports.aetheria_rewind(handle, targetTick >>> 0);
    return this.readResultJson<RewindResult>(len, 'rewind');
  }

  renderRgba(handle: number, width: number, height: number, layerMask: number): Uint8Array {
    const len = this.exports.aetheria_render_rgba(
      handle,
      width >>> 0,
      height >>> 0,
      layerMask >>> 0,
    );
    const expected = width * height * 4;
    if (len !== expected) {
      throw new Error(`WASM render_rgba returned ${len} bytes (expected ${expected})`);
    }
    const ptr = this.exports.aetheria_rgba_ptr();
    return new Uint8Array(this.exports.memory.buffer, ptr, len).slice();
  }

  getDigest(handle: number, maxTokens = 600): SemanticDigest {
    const len = this.exports.aetheria_get_digest(handle, maxTokens >>> 0);
    return this.readResultJson<SemanticDigest>(len, 'get_digest');
  }

  getDrawList(handle: number, layerMask: number): unknown {
    const len = this.exports.aetheria_get_draw_list(handle, layerMask >>> 0);
    return this.readResultJson<unknown>(len, 'get_draw_list');
  }

  getKnobsRaw(handle: number): unknown {
    const len = this.exports.aetheria_get_knobs(handle);
    return this.readResultJson<unknown>(len, 'get_knobs');
  }

  getKnobs(handle: number): KnobDescriptor[] {
    return normalizeKnobsPayload(this.getKnobsRaw(handle));
  }

  patchKnob(handle: number, patch: Record<string, unknown>): KnobPatchResponse {
    const payload = JSON.stringify(patch);
    const len = this.withUtf8(payload, (ptr, byteLen) =>
      this.exports.aetheria_patch_knob(handle, ptr, byteLen),
    );
    return this.readResultJson<KnobPatchResponse>(len, 'patch_knob');
  }

  verifyReachability(handle: number): ReachabilityReport {
    const len = this.exports.aetheria_verify_reachability(handle);
    return this.readResultJson<ReachabilityReport>(len, 'verify_reachability');
  }

  exportReplay(handle: number): string {
    const len = this.exports.aetheria_export_replay(handle);
    return this.readResultString(len);
  }

  runBenchmark(ticks = 10_000): BenchmarkResult {
    const len = this.exports.aetheria_run_benchmark(ticks >>> 0);
    return this.readResultJson<BenchmarkResult>(len, 'run_benchmark');
  }

  validateUiJson(input: UiScreenValidationInput): UiValidationReport {
    const fn = this.exports.aetheria_ui_validate_json;
    if (!fn) {
      throw new Error('WASM binary does not export aetheria_ui_validate_json');
    }
    const payload = JSON.stringify(input);
    const len = this.withUtf8(payload, (ptr, byteLen) => fn(ptr, byteLen));
    return this.readResultJson<UiValidationReport>(len, 'ui_validate_json');
  }

  inspectAudioJson(table: unknown): AudioInspectReport {
    const fn = this.exports.aetheria_audio_inspect_json;
    if (!fn) {
      throw new Error('WASM binary does not export aetheria_audio_inspect_json');
    }
    const payload = JSON.stringify(table);
    const len = this.withUtf8(payload, (ptr, byteLen) => fn(ptr, byteLen));
    return this.readResultJson<AudioInspectReport>(len, 'audio_inspect_json');
  }

  renderHudFrame(
    handle: number,
    width: number,
    height: number,
    layerMask: number,
    overlay?: HudOverlayPayload,
  ): Uint8Array {
    const fn = this.exports.aetheria_render_hud_frame;
    if (!fn) {
      return this.renderRgba(handle, width, height, layerMask);
    }
    const payload = overlay ? JSON.stringify(overlay) : '';
    const len = payload
      ? this.withUtf8(payload, (ptr, byteLen) =>
          fn(handle, width >>> 0, height >>> 0, layerMask >>> 0, ptr, byteLen),
        )
      : fn(handle, width >>> 0, height >>> 0, layerMask >>> 0, 0, 0);
    const expected = width * height * 4;
    if (len !== expected) {
      throw new Error(`WASM render_hud_frame returned ${len} bytes (expected ${expected})`);
    }
    const ptr = this.exports.aetheria_rgba_ptr();
    return new Uint8Array(this.exports.memory.buffer, ptr, len).slice();
  }

  getScriptCapabilities(): ScriptCapabilitiesReport {
    const fn = this.exports.aetheria_script_capabilities_json;
    if (!fn) {
      throw new Error('WASM binary does not export aetheria_script_capabilities_json');
    }
    const len = fn();
    return this.readResultJson<ScriptCapabilitiesReport>(len, 'script_capabilities_json');
  }

  validateScriptIntentJson(input: ScriptIntentValidateInput): ScriptIntentValidateReport {
    const fn = this.exports.aetheria_script_validate_intent_json;
    if (!fn) {
      throw new Error('WASM binary does not export aetheria_script_validate_intent_json');
    }
    const payload = JSON.stringify(input);
    const len = this.withUtf8(payload, (ptr, byteLen) => fn(ptr, byteLen));
    return this.readResultJson<ScriptIntentValidateReport>(len, 'script_validate_intent_json');
  }

  exportRenderScene(
    handle: number,
    width = 0,
    height = 0,
    layerMask = 0xff,
  ): RenderScene {
    const fn = this.exports.export_render_scene_json;
    if (!fn) {
      throw new Error('WASM binary does not export export_render_scene_json');
    }
    const len = fn(handle, width >>> 0, height >>> 0, layerMask >>> 0);
    return this.readResultJson<RenderScene>(len, 'export_render_scene_json');
  }
}
