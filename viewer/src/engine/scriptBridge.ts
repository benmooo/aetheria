/**
 * Browser `WebAssembly.Instance` host bridge matching `aetheria:sim@0.2.0` / `ScriptHostApi`
 * (ADR-0010 §3–§4).
 *
 * Enforces identical host-boundary guardrails to native `WasmtimeScriptHost` and
 * `StaticPluginHost` with zero external dependencies:
 * - Finite-float canonicalization (`-0.0` -> `+0.0`, reject `NaN`/`±Infinity` with `script_invalid_float`)
 * - Capability allowlist gating (returns `ERR_CAPABILITY_DENIED` on denied calls)
 * - Bounded query/payload/per-tick caps (`max_results <= 128`, JSON payload `<= 4096` bytes)
 * - Canonical intent ordering by `(script_priority, invocation_order, entity_id.index, entity_id.gen)`
 * - Step/call fuel budget metering (`script_fuel_exhausted` on overrun)
 * - Stateless per-tick instantiation matching `WasmtimeScriptHost`
 */

export const WIT_PACKAGE = 'aetheria:sim@0.2.0';
export const HOST_MODULE_NAME = 'aetheria_host';

export const DEFAULT_MAX_QUERY_RESULTS = 128;
export const DEFAULT_MAX_EVENT_BYTES = 4_096;
export const DEFAULT_MAX_EVENTS_PER_TICK = 64;
export const DEFAULT_MAX_CUES_PER_TICK = 64;
export const DEFAULT_MAX_UI_SIGNALS_PER_TICK = 64;
export const DEFAULT_MAX_PATCHES_PER_TICK = 64;
export const DEFAULT_FUEL_PER_TICK = 500_000;
export const DEFAULT_MAX_LINEAR_MEMORY_BYTES = 16 * 1024 * 1024;

export interface ScriptEntityId {
  index: number;
  gen: number;
}

/** Matches `aetheria_ecs::EntityId::INVALID` (`index = u32::MAX, gen = 0`). */
export const ENTITY_ID_INVALID: Readonly<ScriptEntityId> = {
  index: 0xffff_ffff,
  gen: 0,
};

export interface ScriptVec2 {
  x: number;
  y: number;
}

export interface ScriptAabb {
  min_x: number;
  min_y: number;
  max_x: number;
  max_y: number;
}

export interface ScriptInputState {
  player_id: number;
  move_x: number;
  move_y: number;
  aim_x: number;
  aim_y: number;
  action_bits: number;
}

export type ScriptCapability =
  | 'read_world'
  | 'mutate_world'
  | 'apply_impulse'
  | 'spawn_prefab'
  | 'despawn'
  | 'level_flow'
  | 'emit_event'
  | 'emit_cue'
  | 'emit_ui_signal'
  | 'rng';

export type ScriptCapabilityAlias = 'spawn' | 'cues' | 'ui_signals';
export type ScriptCapabilityInput = ScriptCapability | ScriptCapabilityAlias;

export const ALL_SCRIPT_CAPABILITIES: readonly ScriptCapability[] = [
  'read_world',
  'mutate_world',
  'apply_impulse',
  'spawn_prefab',
  'despawn',
  'level_flow',
  'emit_event',
  'emit_cue',
  'emit_ui_signal',
  'rng',
];

export const CAPABILITY_ALIASES: Readonly<Record<ScriptCapabilityAlias, ScriptCapability>> = {
  spawn: 'spawn_prefab',
  cues: 'emit_cue',
  ui_signals: 'emit_ui_signal',
};

/** Parses a `game.toml` capability string including ADR-0010 §3 aliases. */
export function parseScriptCapability(name: string): ScriptCapability | null {
  switch (name) {
    case 'read_world':
      return 'read_world';
    case 'mutate_world':
      return 'mutate_world';
    case 'apply_impulse':
      return 'apply_impulse';
    case 'spawn_prefab':
    case 'spawn':
      return 'spawn_prefab';
    case 'despawn':
      return 'despawn';
    case 'level_flow':
      return 'level_flow';
    case 'emit_event':
      return 'emit_event';
    case 'emit_cue':
    case 'cues':
      return 'emit_cue';
    case 'emit_ui_signal':
    case 'ui_signals':
      return 'emit_ui_signal';
    case 'rng':
      return 'rng';
    default:
      return null;
  }
}

export type ScriptErrorCode =
  | 'ERR_CAPABILITY_DENIED'
  | 'script_invalid_float'
  | 'script_fuel_exhausted'
  | 'script_trapped'
  | 'ERR_PAYLOAD_TOO_LARGE'
  | 'ERR_EVENT_CAP_EXCEEDED'
  | 'ERR_CUE_CAP_EXCEEDED'
  | 'ERR_UI_SIGNAL_CAP_EXCEEDED'
  | 'ERR_PATCH_CAP_EXCEEDED'
  | 'ERR_INVALID_SCRIPT';

export interface ScriptHostErrorDetails {
  field?: string;
  valueBits?: string;
  capability?: ScriptCapability;
  fuelConsumed?: number;
  fuelBudget?: number;
}

export class ScriptHostError extends Error {
  readonly code: ScriptErrorCode;
  readonly field?: string;
  readonly valueBits?: string;
  readonly capability?: ScriptCapability;
  readonly fuelConsumed?: number;
  readonly fuelBudget?: number;

  constructor(code: ScriptErrorCode, message: string, details: ScriptHostErrorDetails = {}) {
    super(message);
    this.name = 'ScriptHostError';
    this.code = code;
    this.field = details.field;
    this.valueBits = details.valueBits;
    this.capability = details.capability;
    this.fuelConsumed = details.fuelConsumed;
    this.fuelBudget = details.fuelBudget;
  }
}

export interface ScriptLimits {
  max_query_results: number;
  max_event_bytes: number;
  max_events_per_tick: number;
  max_cues_per_tick: number;
  max_ui_signals_per_tick: number;
  max_patches_per_tick: number;
  default_fuel_per_tick: number;
  max_linear_memory_bytes: number;
}

export function defaultScriptLimits(overrides: Partial<ScriptLimits> = {}): ScriptLimits {
  const maxQueryResults = overrides.max_query_results ?? DEFAULT_MAX_QUERY_RESULTS;
  return {
    max_query_results: Math.min(Math.max(0, Math.floor(maxQueryResults)), DEFAULT_MAX_QUERY_RESULTS),
    max_event_bytes: overrides.max_event_bytes ?? DEFAULT_MAX_EVENT_BYTES,
    max_events_per_tick: overrides.max_events_per_tick ?? DEFAULT_MAX_EVENTS_PER_TICK,
    max_cues_per_tick: overrides.max_cues_per_tick ?? DEFAULT_MAX_CUES_PER_TICK,
    max_ui_signals_per_tick: overrides.max_ui_signals_per_tick ?? DEFAULT_MAX_UI_SIGNALS_PER_TICK,
    max_patches_per_tick: overrides.max_patches_per_tick ?? DEFAULT_MAX_PATCHES_PER_TICK,
    default_fuel_per_tick: overrides.default_fuel_per_tick ?? DEFAULT_FUEL_PER_TICK,
    max_linear_memory_bytes: overrides.max_linear_memory_bytes ?? DEFAULT_MAX_LINEAR_MEMORY_BYTES,
  };
}

export interface ScriptModuleMeta {
  module_id: string;
  blake3_hash?: string;
  fuel_per_tick: number;
  script_priority?: number;
  capabilities: ReadonlyArray<ScriptCapabilityInput | string>;
}

export type ScriptIntent =
  | { kind: 'ApplyImpulse'; entity: ScriptEntityId; dx: number; dy: number }
  | { kind: 'SpawnPrefab'; prefab: string; pos: ScriptVec2 }
  | { kind: 'Despawn'; entity: ScriptEntityId }
  | {
      kind: 'PatchComponentJson';
      entity: ScriptEntityId;
      component: string;
      patch_json: string;
    }
  | { kind: 'RequestLevelTransition'; level_id: string; entry_spawn: string }
  | { kind: 'EmitEvent'; event_kind: string; payload_json: string }
  | { kind: 'EmitCueAt'; cue_id: string; pos: ScriptVec2; intensity: number }
  | { kind: 'EmitUiSignal'; key: string; value_json: string };

export interface QueuedScriptIntent {
  script_priority: number;
  invocation_order: number;
  entity_id: ScriptEntityId;
  intent: ScriptIntent;
}

export interface ScriptViolation {
  rule_id: string;
  module_id: string;
  tick: number;
  fuel_consumed: number;
  detail: string;
}

export interface ScriptTickOutput {
  module_id: string;
  ok: boolean;
  intents: ScriptIntent[];
  queued_intents: QueuedScriptIntent[];
  violations: ScriptViolation[];
  fuel_consumed: number;
  error?: ScriptHostError;
}

export interface ScriptComponentSchemaInfo {
  read_only?: boolean;
  allowed_keys?: ReadonlyArray<string>;
  required_keys?: ReadonlyArray<string>;
}

export interface ScriptWorldView {
  get_pos?(id: ScriptEntityId): ScriptVec2 | null;
  get_hp_bp?(id: ScriptEntityId): number | bigint | null;
  get_input?(player_id: number): ScriptInputState | null;
  get_component_json?(id: ScriptEntityId, component: string): string | null;
  query_radius?(
    center: ScriptVec2,
    radius: number,
    tag: string,
    max_results: number,
  ): ReadonlyArray<ScriptEntityId>;
  query_aabb?(
    bounds: ScriptAabb,
    tag: string,
    max_results: number,
  ): ReadonlyArray<ScriptEntityId>;
  query_tag?(tag: string, max_results: number): ReadonlyArray<ScriptEntityId>;
  component_schema?(component: string): ScriptComponentSchemaInfo | null;
  rng_next_u32?(stream: number): number;
}

/** Shapes returned by `aetheria_script_capabilities_json` and `aetheria_script_validate_intent_json`. */
export interface ScriptCapabilitiesReport {
  wit_package: string;
  host_module: string;
  capabilities: string[];
  aliases: Record<string, string>;
  limits: ScriptLimits;
  intent_sort_key: string[];
}

export interface ScriptIntentValidateCandidate {
  kind: string;
  script_priority?: number;
  invocation_order?: number;
  entity_id?: ScriptEntityId;
  floats?: Record<string, number | 'NaN' | 'Infinity' | '-Infinity'>;
  payload_json?: string;
  max_results?: number;
  level_id?: string;
  entry_spawn?: string;
  component?: string;
  prefab?: string;
  cue_id?: string;
  key?: string;
  event_kind?: string;
}

export interface ScriptIntentValidateInput {
  capabilities: string[];
  max_event_bytes?: number;
  max_query_results?: number;
  intents: ScriptIntentValidateCandidate[];
}

export interface ScriptIntentValidateDiagnostic {
  severity: 'error' | 'warning';
  code: string;
  index?: number;
  field?: string;
  value_bits?: string;
  capability?: string;
  message: string;
}

export interface ScriptCanonicalValidatedIntent {
  script_priority: number;
  invocation_order: number;
  entity_id: ScriptEntityId;
  kind: string;
  floats: Record<string, number>;
  clamped_max_results?: number;
  payload_json?: string;
}

export interface ScriptIntentValidateReport {
  ok: boolean;
  error_codes: string[];
  diagnostics: ScriptIntentValidateDiagnostic[];
  canonical_intents: ScriptCanonicalValidatedIntent[];
  clamped_max_query_results: number;
  max_event_bytes: number;
}

const f32Buf = new ArrayBuffer(4);
const f32View = new DataView(f32Buf);
const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder('utf-8', { fatal: true });

const I64_MIN = BigInt('-9223372036854775808');

/** Returns the IEEE-754 `f32` bit pattern as `0x`-prefixed 8-hex-digit string. */
export function f32ToBitsHex(value: number): string {
  f32View.setFloat32(0, Math.fround(value), true);
  const bits = f32View.getUint32(0, true) >>> 0;
  return `0x${bits.toString(16).padStart(8, '0')}`;
}

/**
 * Validates that `value` is a finite IEEE-754 `f32` and normalizes `-0.0` to `+0.0`.
 * Throws [`ScriptHostError`] with code `script_invalid_float` on `NaN` or `±Infinity`.
 */
export function canonicalizeF32(value: number, field = 'value'): number {
  const f = Math.fround(value);
  if (!Number.isFinite(f)) {
    const bitsHex = f32ToBitsHex(f);
    throw new ScriptHostError(
      'script_invalid_float',
      `script_invalid_float: non-finite float in \`${field}\` (bits ${bitsHex})`,
      { field, valueBits: bitsHex },
    );
  }
  return f === 0 ? 0 : f;
}

/** Returns exact UTF-8 byte length of a string. */
export function utf8ByteLength(text: string): number {
  return textEncoder.encode(text).byteLength;
}

/** Recursively sorts object keys lexicographically and normalizes `-0` to `+0`. */
export function canonicalizeJsonValue(value: unknown): unknown {
  if (typeof value === 'number') {
    return value === 0 ? 0 : value;
  }
  if (Array.isArray(value)) {
    return value.map(canonicalizeJsonValue);
  }
  if (value !== null && typeof value === 'object') {
    const sorted: Record<string, unknown> = {};
    const keys = Object.keys(value as Record<string, unknown>).sort();
    for (const k of keys) {
      sorted[k] = canonicalizeJsonValue((value as Record<string, unknown>)[k]);
    }
    return sorted;
  }
  return value;
}

/** Canonical unsigned lexicographical ordering matching `aetheria_ecs::EntityId`. */
export function compareEntityIds(a: ScriptEntityId, b: ScriptEntityId): number {
  const ai = a.index >>> 0;
  const bi = b.index >>> 0;
  if (ai !== bi) {
    return ai < bi ? -1 : 1;
  }
  const ag = a.gen >>> 0;
  const bg = b.gen >>> 0;
  if (ag !== bg) {
    return ag < bg ? -1 : 1;
  }
  return 0;
}

/** Returns a copy sorted by `(script_priority, invocation_order, entity_id.index, entity_id.gen)`. */
export function sortCanonicalIntents(intents: readonly QueuedScriptIntent[]): QueuedScriptIntent[] {
  return [...intents].sort((a, b) => {
    if (a.script_priority !== b.script_priority) {
      return a.script_priority < b.script_priority ? -1 : 1;
    }
    const ao = a.invocation_order >>> 0;
    const bo = b.invocation_order >>> 0;
    if (ao !== bo) {
      return ao < bo ? -1 : 1;
    }
    return compareEntityIds(a.entity_id, b.entity_id);
  });
}

/** Merges and canonically sorts intents across multiple module tick outputs. */
export function mergeAndSortScriptOutputs(
  outputs: readonly ScriptTickOutput[],
): QueuedScriptIntent[] {
  const merged: QueuedScriptIntent[] = [];
  for (const out of outputs) {
    if (out.ok) {
      merged.push(...out.queued_intents);
    }
  }
  return sortCanonicalIntents(merged);
}

function targetEntityOf(intent: ScriptIntent): ScriptEntityId {
  switch (intent.kind) {
    case 'ApplyImpulse':
    case 'Despawn':
    case 'PatchComponentJson':
      return intent.entity;
    case 'SpawnPrefab':
    case 'RequestLevelTransition':
    case 'EmitEvent':
    case 'EmitCueAt':
    case 'EmitUiSignal':
      return ENTITY_ID_INVALID;
  }
}

function ruleIdForError(err: ScriptHostError): string {
  switch (err.code) {
    case 'script_fuel_exhausted':
      return 'script_fuel_exhausted';
    case 'script_invalid_float':
      return 'script_invalid_float';
    default:
      return 'script_trapped';
  }
}

/**
 * Stateful per-invocation host session implementing `aetheria:sim@0.2.0` / `ScriptHostApi`.
 *
 * Mirrors `crates/aetheria-script/src/host_api.rs` (`ScriptHostCore` + `ScriptApiSession`).
 */
export class ScriptHostSession {
  readonly moduleId: string;
  readonly scriptPriority: number;
  readonly tick: number;
  readonly limits: ScriptLimits;
  readonly fuelBudget: number;

  private readonly capabilities: Set<ScriptCapability>;
  private readonly world: ScriptWorldView;

  private _fuelConsumed = 0;
  private eventsEmitted = 0;
  private cuesEmitted = 0;
  private uiSignalsEmitted = 0;
  private patchesEmitted = 0;
  private nextInvocationOrder = 0;
  private pendingIntents: QueuedScriptIntent[] = [];
  private violations: ScriptViolation[] = [];
  private firstError: ScriptHostError | null = null;

  constructor(
    meta: ScriptModuleMeta,
    world: ScriptWorldView,
    tick: number,
    limitsOverrides: Partial<ScriptLimits> = {},
  ) {
    this.moduleId = meta.module_id;
    this.scriptPriority = meta.script_priority ?? 0;
    this.tick = tick;
    this.limits = defaultScriptLimits(limitsOverrides);
    this.fuelBudget =
      meta.fuel_per_tick > 0 ? Math.floor(meta.fuel_per_tick) : this.limits.default_fuel_per_tick;
    this.world = world;
    this.capabilities = new Set<ScriptCapability>();
    for (const raw of meta.capabilities) {
      const parsed = parseScriptCapability(raw);
      if (parsed) {
        this.capabilities.add(parsed);
      }
    }
  }

  get fuelConsumed(): number {
    return this._fuelConsumed;
  }

  /** Accounts `amount` fuel units; throws `script_fuel_exhausted` if budget is exceeded. */
  consumeFuel(amount: number): void {
    const inc = Math.max(0, Math.floor(amount));
    const next = this._fuelConsumed + inc;
    if (next > this.fuelBudget) {
      this._fuelConsumed = next;
      const err = new ScriptHostError(
        'script_fuel_exhausted',
        `script_fuel_exhausted: module \`${this.moduleId}\` at tick ${this.tick} consumed ${next}/${this.fuelBudget}`,
        { fuelConsumed: next, fuelBudget: this.fuelBudget },
      );
      this.recordViolation('script_fuel_exhausted', err.message);
      this.captureFirstError(err);
      throw err;
    }
    this._fuelConsumed = next;
  }

  private captureFirstError(err: ScriptHostError): void {
    if (!this.firstError) {
      this.firstError = err;
    }
  }

  private fail(err: ScriptHostError): never {
    this.captureFirstError(err);
    throw err;
  }

  private recordViolation(ruleId: string, detail: string): void {
    this.violations.push({
      rule_id: ruleId,
      module_id: this.moduleId,
      tick: this.tick,
      fuel_consumed: this._fuelConsumed,
      detail,
    });
  }

  private requireCapability(cap: ScriptCapability): void {
    if (!this.capabilities.has(cap)) {
      this.fail(
        new ScriptHostError(
          'ERR_CAPABILITY_DENIED',
          `ERR_CAPABILITY_DENIED: module \`${this.moduleId}\` lacks capability \`${cap}\``,
          { capability: cap },
        ),
      );
    }
  }

  private validateF32(value: number, field: string): number {
    try {
      return canonicalizeF32(value, field);
    } catch (e) {
      if (e instanceof ScriptHostError) {
        this.recordViolation('script_invalid_float', e.message);
        this.fail(e);
      }
      throw e;
    }
  }

  private validateVec2(v: ScriptVec2, field: string): ScriptVec2 {
    return {
      x: this.validateF32(v.x, `${field}.x`),
      y: this.validateF32(v.y, `${field}.y`),
    };
  }

  private validateAabb(bounds: ScriptAabb, field: string): ScriptAabb {
    const min_x = this.validateF32(bounds.min_x, `${field}.min_x`);
    const min_y = this.validateF32(bounds.min_y, `${field}.min_y`);
    const max_x = this.validateF32(bounds.max_x, `${field}.max_x`);
    const max_y = this.validateF32(bounds.max_y, `${field}.max_y`);
    if (min_x > max_x || min_y > max_y) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `${field} has inverted bounds (${min_x},${min_y})..(${max_x},${max_y})`,
          { field },
        ),
      );
    }
    return { min_x, min_y, max_x, max_y };
  }

  private validateJsonSize(payload: string): void {
    const bytes = utf8ByteLength(payload);
    if (bytes > this.limits.max_event_bytes) {
      this.fail(
        new ScriptHostError(
          'ERR_PAYLOAD_TOO_LARGE',
          `ERR_PAYLOAD_TOO_LARGE: payload ${bytes} bytes exceeds limit ${this.limits.max_event_bytes}`,
        ),
      );
    }
  }

  private pushIntent(intent: ScriptIntent): void {
    const invocationOrder = this.nextInvocationOrder;
    this.nextInvocationOrder += 1;
    this.pendingIntents.push({
      script_priority: this.scriptPriority,
      invocation_order: invocationOrder,
      entity_id: targetEntityOf(intent),
      intent,
    });
  }

  get_pos(id: ScriptEntityId): ScriptVec2 | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    const pos = this.world.get_pos?.(id) ?? null;
    if (!pos) return null;
    return {
      x: canonicalizeF32(pos.x, 'get_pos.x'),
      y: canonicalizeF32(pos.y, 'get_pos.y'),
    };
  }

  get_hp_bp(id: ScriptEntityId): number | bigint | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    return this.world.get_hp_bp?.(id) ?? null;
  }

  get_input(playerId: number): ScriptInputState | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    if (!Number.isInteger(playerId) || playerId < 0 || playerId > 255) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `get_input player_id ${playerId} exceeds u8::MAX`,
          { field: 'get_input.player_id' },
        ),
      );
    }
    return this.world.get_input?.(playerId) ?? null;
  }

  get_component_json(id: ScriptEntityId, component: string): string | null {
    this.requireCapability('read_world');
    this.consumeFuel(2);
    return this.world.get_component_json?.(id, component) ?? null;
  }

  query_radius(center: ScriptVec2, radius: number, tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const normCenter = this.validateVec2(center, 'query_radius.center');
    const normRadius = this.validateF32(radius, 'query_radius.radius');
    if (normRadius < 0) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          'query_radius radius must be non-negative',
          { field: 'query_radius.radius' },
        ),
      );
    }
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_radius?.(normCenter, normRadius, tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  query_aabb(bounds: ScriptAabb, tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const normBounds = this.validateAabb(bounds, 'query_aabb.bounds');
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_aabb?.(normBounds, tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  query_tag(tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_tag?.(tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  spawn_prefab(prefab: string, pos: ScriptVec2): ScriptEntityId | null {
    this.requireCapability('spawn_prefab');
    this.consumeFuel(4);
    const normPos = this.validateVec2(pos, 'spawn_prefab.pos');
    this.pushIntent({ kind: 'SpawnPrefab', prefab, pos: normPos });
    return null;
  }

  despawn(id: ScriptEntityId): void {
    this.requireCapability('despawn');
    this.consumeFuel(2);
    this.pushIntent({
      kind: 'Despawn',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
    });
  }

  patch_component_json(id: ScriptEntityId, component: string, patchJson: string): void {
    this.requireCapability('mutate_world');
    this.consumeFuel(4);
    this.validateJsonSize(patchJson);
    if (this.patchesEmitted >= this.limits.max_patches_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_PATCH_CAP_EXCEEDED',
          `ERR_PATCH_CAP_EXCEEDED: exceeded ${this.limits.max_patches_per_tick} component patches per tick`,
        ),
      );
    }
    if (this.world.component_schema) {
      const schema = this.world.component_schema(component);
      if (!schema) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `component \`${component}\` is not registered`,
            { field: component },
          ),
        );
      }
      if (schema.read_only) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `component \`${component}\` is read-only`,
            { field: component },
          ),
        );
      }
      let parsedPatch: unknown;
      try {
        parsedPatch = JSON.parse(patchJson);
      } catch (e) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `invalid patch JSON for \`${component}\`: ${String(e)}`,
            { field: component },
          ),
        );
      }
      if (parsedPatch === null || typeof parsedPatch !== 'object' || Array.isArray(parsedPatch)) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `patch JSON for \`${component}\` must be an object`,
            { field: component },
          ),
        );
      }
      const patchKeys = Object.keys(parsedPatch as Record<string, unknown>);
      if (schema.allowed_keys) {
        const allowed = new Set(schema.allowed_keys);
        for (const k of patchKeys) {
          if (!allowed.has(k)) {
            this.fail(
              new ScriptHostError(
                'ERR_INVALID_SCRIPT',
                `component \`${component}\` patch contains unknown key \`${k}\``,
                { field: `${component}.${k}` },
              ),
            );
          }
        }
      }
      const encoded = JSON.stringify(canonicalizeJsonValue(parsedPatch));
      this.patchesEmitted += 1;
      this.pushIntent({
        kind: 'PatchComponentJson',
        entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
        component,
        patch_json: encoded,
      });
      return;
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(patchJson);
    } catch (e) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `invalid patch JSON for \`${component}\`: ${String(e)}`,
          { field: component },
        ),
      );
    }
    const encoded = JSON.stringify(canonicalizeJsonValue(parsed));
    this.patchesEmitted += 1;
    this.pushIntent({
      kind: 'PatchComponentJson',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
      component,
      patch_json: encoded,
    });
  }

  apply_impulse(id: ScriptEntityId, dx: number, dy: number): void {
    this.requireCapability('apply_impulse');
    this.consumeFuel(2);
    const normDx = this.validateF32(dx, 'apply_impulse.dx');
    const normDy = this.validateF32(dy, 'apply_impulse.dy');
    this.pushIntent({
      kind: 'ApplyImpulse',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
      dx: normDx,
      dy: normDy,
    });
  }

  request_level_transition(levelId: string, entrySpawn: string): void {
    this.requireCapability('level_flow');
    this.consumeFuel(4);
    if (!levelId) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          'request_level_transition level_id must be non-empty',
          { field: 'request_level_transition.level_id' },
        ),
      );
    }
    this.pushIntent({
      kind: 'RequestLevelTransition',
      level_id: levelId,
      entry_spawn: entrySpawn,
    });
  }

  emit_event(eventKind: string, payloadJson: string): void {
    this.requireCapability('emit_event');
    this.consumeFuel(2);
    this.validateJsonSize(payloadJson);
    if (this.eventsEmitted >= this.limits.max_events_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_EVENT_CAP_EXCEEDED',
          `ERR_EVENT_CAP_EXCEEDED: exceeded ${this.limits.max_events_per_tick} events per tick`,
        ),
      );
    }
    this.eventsEmitted += 1;
    this.pushIntent({
      kind: 'EmitEvent',
      event_kind: eventKind,
      payload_json: payloadJson,
    });
  }

  emit_cue(cueId: string, pos: ScriptVec2, intensity: number): void {
    this.requireCapability('emit_cue');
    this.consumeFuel(2);
    if (this.cuesEmitted >= this.limits.max_cues_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_CUE_CAP_EXCEEDED',
          `ERR_CUE_CAP_EXCEEDED: exceeded ${this.limits.max_cues_per_tick} cues per tick`,
        ),
      );
    }
    const normPos = this.validateVec2(pos, 'emit_cue.pos');
    const normIntensity = this.validateF32(intensity, 'emit_cue.intensity');
    this.cuesEmitted += 1;
    this.pushIntent({
      kind: 'EmitCueAt',
      cue_id: cueId,
      pos: normPos,
      intensity: normIntensity,
    });
  }

  emit_ui_signal(key: string, valueJson: string): void {
    this.requireCapability('emit_ui_signal');
    this.consumeFuel(2);
    this.validateJsonSize(valueJson);
    if (this.uiSignalsEmitted >= this.limits.max_ui_signals_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_UI_SIGNAL_CAP_EXCEEDED',
          `ERR_UI_SIGNAL_CAP_EXCEEDED: exceeded ${this.limits.max_ui_signals_per_tick} ui signals per tick`,
        ),
      );
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(valueJson);
    } catch (e) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `invalid UI signal JSON for \`${key}\`: ${String(e)}`,
          { field: key },
        ),
      );
    }
    const encoded = JSON.stringify(canonicalizeJsonValue(parsed));
    this.uiSignalsEmitted += 1;
    this.pushIntent({ kind: 'EmitUiSignal', key, value_json: encoded });
  }

  rng_next_u32(stream: number): number {
    this.requireCapability('rng');
    this.consumeFuel(1);
    return (this.world.rng_next_u32?.(stream >>> 0) ?? 0) >>> 0;
  }

  /**
   * Builds the `aetheria_host` import object matching `crates/aetheria-script/src/wasmtime_host.rs`
   * for binding directly into `new WebAssembly.Instance(module, imports)`.
   */
  buildImports(getMemory: () => WebAssembly.Memory | null): WebAssembly.ModuleImports {
    const requireMem = (): WebAssembly.Memory => {
      const mem = getMemory();
      if (!mem) {
        this.fail(
          new ScriptHostError(
            'script_trapped',
            'guest module does not export linear `memory`',
          ),
        );
      }
      return mem;
    };

    const readStr = (ptr: number, len: number): string => {
      const mem = requireMem();
      const start = ptr >>> 0;
      const count = len >>> 0;
      const end = start + count;
      if (end > mem.buffer.byteLength) {
        this.fail(
          new ScriptHostError(
            'script_trapped',
            `guest string read [${start}..${end}) out of bounds (len=${mem.buffer.byteLength})`,
          ),
        );
      }
      const slice = new Uint8Array(mem.buffer, start, count);
      try {
        return textDecoder.decode(slice);
      } catch {
        this.fail(new ScriptHostError('script_trapped', 'guest string is not valid UTF-8'));
      }
    };

    const writeBytes = (ptr: number, bytes: Uint8Array): void => {
      const mem = requireMem();
      const start = ptr >>> 0;
      const end = start + bytes.byteLength;
      if (end > mem.buffer.byteLength) {
        this.fail(
          new ScriptHostError('script_trapped', 'guest memory write out of bounds'),
        );
      }
      new Uint8Array(mem.buffer, start, bytes.byteLength).set(bytes);
    };

    const writeEntityIds = (outPtr: number, ids: ReadonlyArray<ScriptEntityId>): number => {
      if (ids.length > 0) {
        const buf = new Uint8Array(ids.length * 8);
        const view = new DataView(buf.buffer);
        for (let i = 0; i < ids.length; i++) {
          view.setUint32(i * 8, ids[i].index >>> 0, true);
          view.setUint32(i * 8 + 4, ids[i].gen >>> 0, true);
        }
        writeBytes(outPtr, buf);
      }
      return ids.length | 0;
    };

    return {
      get_pos: (index: number, gen: number, outPtr: number): number => {
        const pos = this.get_pos({ index: index >>> 0, gen: gen >>> 0 });
        if (!pos) return 0;
        const buf = new Uint8Array(8);
        const view = new DataView(buf.buffer);
        view.setFloat32(0, pos.x, true);
        view.setFloat32(4, pos.y, true);
        writeBytes(outPtr, buf);
        return 1;
      },
      get_hp_bp: (index: number, gen: number): bigint => {
        const hp = this.get_hp_bp({ index: index >>> 0, gen: gen >>> 0 });
        if (hp === null) return I64_MIN;
        return typeof hp === 'bigint' ? hp : BigInt(Math.trunc(hp));
      },
      get_input: (playerId: number, outPtr: number): number => {
        const input = this.get_input(playerId >>> 0);
        if (!input) return 0;
        const buf = new Uint8Array(12);
        const view = new DataView(buf.buffer);
        view.setUint8(0, input.player_id & 0xff);
        view.setInt8(1, input.move_x);
        view.setInt8(2, input.move_y);
        view.setUint8(3, 0);
        view.setInt16(4, input.aim_x, true);
        view.setInt16(6, input.aim_y, true);
        view.setUint32(8, input.action_bits >>> 0, true);
        writeBytes(outPtr, buf);
        return 1;
      },
      get_component_json: (
        index: number,
        gen: number,
        compPtr: number,
        compLen: number,
        outPtr: number,
        outCap: number,
      ): number => {
        const component = readStr(compPtr, compLen);
        const json = this.get_component_json({ index: index >>> 0, gen: gen >>> 0 }, component);
        if (json === null) return -1;
        const bytes = textEncoder.encode(json);
        if (bytes.byteLength > (outCap >>> 0)) return -2;
        writeBytes(outPtr, bytes);
        return bytes.byteLength | 0;
      },
      query_radius: (
        cx: number,
        cy: number,
        radius: number,
        tagPtr: number,
        tagLen: number,
        maxResults: number,
        outPtr: number,
      ): number => {
        const tag = readStr(tagPtr, tagLen);
        const ids = this.query_radius({ x: cx, y: cy }, radius, tag, maxResults >>> 0);
        return writeEntityIds(outPtr, ids);
      },
      query_aabb: (
        minX: number,
        minY: number,
        maxX: number,
        maxY: number,
        tagPtr: number,
        tagLen: number,
        maxResults: number,
        outPtr: number,
      ): number => {
        const tag = readStr(tagPtr, tagLen);
        const ids = this.query_aabb(
          { min_x: minX, min_y: minY, max_x: maxX, max_y: maxY },
          tag,
          maxResults >>> 0,
        );
        return writeEntityIds(outPtr, ids);
      },
      query_tag: (tagPtr: number, tagLen: number, maxResults: number, outPtr: number): number => {
        const tag = readStr(tagPtr, tagLen);
        const ids = this.query_tag(tag, maxResults >>> 0);
        return writeEntityIds(outPtr, ids);
      },
      spawn_prefab: (prefabPtr: number, prefabLen: number, x: number, y: number): number => {
        const prefab = readStr(prefabPtr, prefabLen);
        this.spawn_prefab(prefab, { x, y });
        return 0;
      },
      despawn: (index: number, gen: number): number => {
        this.despawn({ index: index >>> 0, gen: gen >>> 0 });
        return 0;
      },
      patch_component_json: (
        index: number,
        gen: number,
        compPtr: number,
        compLen: number,
        patchPtr: number,
        patchLen: number,
      ): number => {
        const component = readStr(compPtr, compLen);
        const patchJson = readStr(patchPtr, patchLen);
        this.patch_component_json({ index: index >>> 0, gen: gen >>> 0 }, component, patchJson);
        return 0;
      },
      apply_impulse: (index: number, gen: number, dx: number, dy: number): number => {
        this.apply_impulse({ index: index >>> 0, gen: gen >>> 0 }, dx, dy);
        return 0;
      },
      request_level_transition: (
        levelPtr: number,
        levelLen: number,
        spawnPtr: number,
        spawnLen: number,
      ): number => {
        const levelId = readStr(levelPtr, levelLen);
        const entrySpawn = readStr(spawnPtr, spawnLen);
        this.request_level_transition(levelId, entrySpawn);
        return 0;
      },
      emit_event: (
        kindPtr: number,
        kindLen: number,
        payloadPtr: number,
        payloadLen: number,
      ): number => {
        const kind = readStr(kindPtr, kindLen);
        const payload = readStr(payloadPtr, payloadLen);
        this.emit_event(kind, payload);
        return 0;
      },
      emit_cue: (
        cuePtr: number,
        cueLen: number,
        x: number,
        y: number,
        intensity: number,
      ): number => {
        const cueId = readStr(cuePtr, cueLen);
        this.emit_cue(cueId, { x, y }, intensity);
        return 0;
      },
      emit_ui_signal: (
        keyPtr: number,
        keyLen: number,
        valPtr: number,
        valLen: number,
      ): number => {
        const key = readStr(keyPtr, keyLen);
        const valueJson = readStr(valPtr, valLen);
        this.emit_ui_signal(key, valueJson);
        return 0;
      },
      rng_next_u32: (stream: number): number => {
        return this.rng_next_u32(stream >>> 0) | 0;
      },
    };
  }

  /**
   * Finalizes the invocation atomically: on `null` error returns canonical sorted intents;
   * on any error discards **all** queued intents and records the canonical violation.
   */
  finish(err: unknown = null): ScriptTickOutput {
    const resolvedErr =
      err === null || err === undefined
        ? null
        : this.firstError ??
          (err instanceof ScriptHostError
            ? err
            : new ScriptHostError('script_trapped', String(err)));

    if (resolvedErr) {
      this.pendingIntents = [];
      const ruleId = ruleIdForError(resolvedErr);
      if (!this.violations.some((v) => v.rule_id === ruleId)) {
        this.recordViolation(ruleId, resolvedErr.message);
      }
      return {
        module_id: this.moduleId,
        ok: false,
        intents: [],
        queued_intents: [],
        violations: this.violations,
        fuel_consumed: this._fuelConsumed,
        error: resolvedErr,
      };
    }

    const sorted = sortCanonicalIntents(this.pendingIntents);
    return {
      module_id: this.moduleId,
      ok: true,
      intents: sorted.map((q) => q.intent),
      queued_intents: sorted,
      violations: this.violations,
      fuel_consumed: this._fuelConsumed,
    };
  }
}

export interface RunScriptModuleOptions {
  module: WebAssembly.Module | BufferSource;
  meta: ScriptModuleMeta;
  world: ScriptWorldView;
  tick: number;
  dtTicks?: number;
  levelId?: string;
  limits?: Partial<ScriptLimits>;
  importOverrides?: WebAssembly.Imports;
}

/**
 * Instantiates a fresh `WebAssembly.Instance` wired to `aetheria_host`, enforces
 * memory/fuel/capability/float/payload guardrails, runs optional `on_load` and
 * `on_tick`, and returns the atomic canonical [`ScriptTickOutput`].
 */
export function runScriptModuleWithHost(options: RunScriptModuleOptions): ScriptTickOutput {
  const { meta, world, tick, dtTicks = 1, levelId, limits, importOverrides } = options;
  const session = new ScriptHostSession(meta, world, tick, limits);

  let activeMemory: WebAssembly.Memory | null = null;
  const hostImports = session.buildImports(() => activeMemory);
  const imports: WebAssembly.Imports = {
    ...importOverrides,
    [HOST_MODULE_NAME]: {
      ...(importOverrides?.[HOST_MODULE_NAME] ?? {}),
      ...hostImports,
    },
  };

  try {
    const compiled =
      options.module instanceof WebAssembly.Module
        ? options.module
        : new WebAssembly.Module(options.module);
    const instance = new WebAssembly.Instance(compiled, imports);

    const exportedMem = instance.exports.memory;
    if (exportedMem instanceof WebAssembly.Memory) {
      if (exportedMem.buffer.byteLength > session.limits.max_linear_memory_bytes) {
        return session.finish(
          new ScriptHostError(
            'script_trapped',
            `linear memory ${exportedMem.buffer.byteLength} exceeds cap ${session.limits.max_linear_memory_bytes}`,
          ),
        );
      }
      activeMemory = exportedMem;
    }

    if (levelId !== undefined && typeof instance.exports.on_load === 'function') {
      const onLoad = instance.exports.on_load as (...args: number[]) => number;
      let status: number;
      if (onLoad.length >= 2) {
        const bytes = textEncoder.encode(levelId);
        let ptr = 0;
        if (bytes.byteLength > 0) {
          if (typeof instance.exports.alloc !== 'function' || !activeMemory) {
            return session.finish(
              new ScriptHostError(
                'script_trapped',
                'guest `on_load(i32, i32) -> i32` requires exported `alloc(i32) -> i32` and `memory`',
              ),
            );
          }
          const allocFn = instance.exports.alloc as (len: number) => number;
          ptr = allocFn(bytes.byteLength) >>> 0;
          if (ptr + bytes.byteLength > activeMemory.buffer.byteLength) {
            return session.finish(
              new ScriptHostError('script_trapped', 'guest `alloc` returned out-of-bounds buffer'),
            );
          }
          new Uint8Array(activeMemory.buffer, ptr, bytes.byteLength).set(bytes);
        }
        status = onLoad(ptr, bytes.byteLength) | 0;
      } else {
        status = onLoad() | 0;
      }
      if (status !== 0) {
        return session.finish(
          new ScriptHostError('script_trapped', `guest \`on_load\` returned non-zero status ${status}`),
        );
      }
    }

    const onTickExport = instance.exports.on_tick;
    if (typeof onTickExport !== 'function') {
      return session.finish(
        new ScriptHostError('script_trapped', 'missing export `on_tick`'),
      );
    }

    let status: number;
    try {
      // Match `aetheria:sim@0.2.0` (`on_tick(u64, u32) -> i32`) first.
      status = (onTickExport as (t: bigint, dt: number) => number)(BigInt(tick), dtTicks >>> 0) | 0;
    } catch (callErr) {
      if (callErr instanceof TypeError) {
        // Allow minimal `(i32, i32) -> i32` or `() -> i32` guest modules.
        const fn = onTickExport as (...args: number[]) => number;
        status = (fn.length === 0 ? fn() : fn(tick | 0, dtTicks >>> 0)) | 0;
      } else {
        throw callErr;
      }
    }

    if (status !== 0) {
      return session.finish(
        new ScriptHostError('script_trapped', `guest \`on_tick\` returned non-zero status ${status}`),
      );
    }

    return session.finish(null);
  } catch (err) {
    return session.finish(err);
  }
}
