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

export type ScriptCastShape =
  | { kind: 'circle'; radius: number }
  | { kind: 'cuboid'; half_width: number; half_height: number };

export interface ScriptRaycastHit {
  entity: ScriptEntityId;
  distance: number;
  point: ScriptVec2;
  normal: ScriptVec2;
  is_sensor: boolean;
}

export interface ScriptShapeCastHit {
  entity: ScriptEntityId;
  distance: number;
  point: ScriptVec2;
  normal: ScriptVec2;
  is_sensor: boolean;
}

export interface ScriptBusEvent {
  tick: number;
  seq: number;
  kind: string;
  payload_json: string;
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
  query_raycast?(
    origin: ScriptVec2,
    dir: ScriptVec2,
    max_distance: number,
    tag: string,
    max_results: number,
  ): ReadonlyArray<ScriptRaycastHit>;
  query_shapecast?(
    origin: ScriptVec2,
    dir: ScriptVec2,
    shape: ScriptCastShape,
    max_distance: number,
    tag: string,
    max_results: number,
  ): ReadonlyArray<ScriptShapeCastHit>;
  read_bus_events?(
    kind: string,
    since_seq: number | bigint,
    max_results: number,
  ): ReadonlyArray<ScriptBusEvent>;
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

export {
  KV_CANONICAL_MAGIC,
  MAX_KV_ENTRIES,
  MAX_KV_KEY_BYTES,
  MAX_KV_TOTAL_BYTES,
  MAX_KV_VALUE_BYTES,
  ScriptKvError,
  ScriptKvStore,
  type ScriptKvErrorCode,
  type ScriptKvErrorDetails,
} from './kvStore';
