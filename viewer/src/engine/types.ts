/** Shared types, bitflags, and canonical determinism constants for the Director Console. */

export type ConsoleMode = 'wasm' | 'daemon' | 'compare';
export type LevelId = 'floor_01_hub' | 'floor_01_benchmark';

/** Matches `aetheria_perception::LayerMask` bit positions exactly. */
export const LayerMask = {
  TILES: 1 << 0,
  SPRITES: 1 << 1,
  HITBOXES: 1 << 2,
  HURTBOXES: 1 << 3,
  VELOCITIES: 1 << 4,
  NAVGRID: 1 << 5,
  IDS: 1 << 6,
  VIOLATIONS: 1 << 7,
  DEFAULT_DEBUG:
    (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 6) | (1 << 7),
  CLEAN: (1 << 0) | (1 << 1),
  ALL:
    (1 << 0) |
    (1 << 1) |
    (1 << 2) |
    (1 << 3) |
    (1 << 4) |
    (1 << 5) |
    (1 << 6) |
    (1 << 7),
} as const;

export interface LayerToggleMeta {
  key: string;
  label: string;
  bit: number;
  swatch: string;
}

export const LAYER_TOGGLES: readonly LayerToggleMeta[] = [
  { key: 'tiles', label: 'Tiles', bit: LayerMask.TILES, swatch: '#475569' },
  { key: 'sprites', label: 'Sprites', bit: LayerMask.SPRITES, swatch: '#38bdf8' },
  { key: 'hitboxes', label: 'Hitboxes', bit: LayerMask.HITBOXES, swatch: '#ef4444' },
  { key: 'hurtboxes', label: 'Hurtboxes', bit: LayerMask.HURTBOXES, swatch: '#22d3ee' },
  { key: 'velocities', label: 'Velocities', bit: LayerMask.VELOCITIES, swatch: '#fde047' },
  { key: 'navgrid', label: 'NavGrid', bit: LayerMask.NAVGRID, swatch: '#22c55e' },
  { key: 'ids', label: 'IDs', bit: LayerMask.IDS, swatch: '#e2e8f0' },
  { key: 'violations', label: 'Violations', bit: LayerMask.VIOLATIONS, swatch: '#ff0080' },
];

/** Matches `aetheria_sim::BUTTON_*` quantized input flags. */
export const Buttons = {
  PRIMARY: 1 << 0,
  SECONDARY: 1 << 1,
  DASH: 1 << 2,
  INTERACT: 1 << 3,
  USE_ITEM: 1 << 4,
} as const;

export const DEFAULT_BENCHMARK_SEED = '0xae74e21a00000001';

/** Canonical 11 macOS ARM64 checkpoint BLAKE3 hashes (`floor_01_benchmark`, seed `0xAE74_E21A_0000_0001`). */
export const CANONICAL_BENCHMARK_HASHES: ReadonlyArray<{ tick: number; hash: string }> = [
  { tick: 0, hash: 'db2e076fd86f4ee5ed8fa54f8d8fd3c77dd425e19e7e8139cb0274d8803c0fa1' },
  { tick: 1000, hash: 'c7d1d6c6c89dafcd08d36bf75225bf500cf16263b2952ee33497b3d7db4c8a3f' },
  { tick: 2000, hash: 'e55ec13d857fe517f228a993318a0f42706829149b96f585f2ed861b0197de7b' },
  { tick: 3000, hash: 'ec90f8c7a3114a1a7eaaa5bd1626d62a9036c9e1b6f2866539310020190b3851' },
  { tick: 4000, hash: 'a3f1048a289460a7b4ba6f30906cf78144abdb530232eaf96f712ee801b1724f' },
  { tick: 5000, hash: '63a9061fac45fc7b80d6c31703a7ba4c566d75d00621df84896806fdf41a7e54' },
  { tick: 6000, hash: '8392534c498af622ef7c781e35b7af078009c4a35070adaf63877fcc27ce2a7a' },
  { tick: 7000, hash: 'a3089f571c9f3d49e5e8ec9cef56ab7e7b8393f0345809d418a4fe167b622a0c' },
  { tick: 8000, hash: 'd7c3aba9cc6bbdadfc60f612ed1fb2600de2ab1e0476ac5b6f6ae5f6c4c4cedf' },
  { tick: 9000, hash: 'a9eab5a29fffce900321325ba2517f92b57527dd91d80b871461b9b60968815c' },
  { tick: 10000, hash: 'df2e0985b86b6a3b4e1a829d04e71067440359dba5365732daa2f49d376021fd' },
];

export interface InputSnapshot {
  moveX: number;
  moveY: number;
  aimX: number;
  aimY: number;
  buttons: number;
}

export interface ViolationRecord {
  rule_id: string;
  severity: string;
  tick: number;
  phase?: string;
  entities?: unknown[];
  detail: string;
}

export interface PresentationCueRecord {
  tick: number;
  cue_id: string;
  x: number;
  y: number;
  intensity: number;
  payload_json?: string;
}

export interface StepResult {
  tick: number;
  hash: string;
  entity_count: number;
  violations: ViolationRecord[];
  events_count: number;
  presentation_cues: PresentationCueRecord[];
  checkpoint_ticks: number[];
  player_hp_bp: number;
  player_max_hp_bp: number;
}

export interface RewindResult {
  tick: number;
  hash: string;
  restored_from_checkpoint: number;
  replayed_ticks: number;
}

export interface SemanticDigest {
  mode: unknown;
  tick: number;
  state_hash: string;
  player?: Record<string, unknown>;
  nearby_entities: Array<Record<string, unknown>>;
  events_this_tick: Array<Record<string, unknown>>;
  violations: Array<Record<string, unknown>>;
  omitted_entities: number;
  omitted_events: number;
  estimated_tokens: number;
}

export interface KnobDescriptor {
  scope: 'weapon' | 'enemy' | 'player' | string;
  id: string;
  field: string;
  value: number;
  baseline?: number;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
}

export interface KnobPatchResponse {
  ok?: boolean;
  knobs?: unknown;
  spec_hash?: string;
  state_hash?: string;
  [key: string]: unknown;
}

export interface ReachabilityReport {
  reachable: boolean;
  solution_path: unknown[];
  unreached_targets: unknown[];
  softlocks: unknown[];
  clearance_issues: unknown[];
  expanded_states: number;
}

export interface BenchmarkCheckpoint {
  tick: number;
  hash: string;
}

export interface BenchmarkResult {
  ticks: number;
  final_hash: string;
  checkpoints: BenchmarkCheckpoint[];
  violations_count: number;
}

/** TTK percentile summary in fixed 60 Hz ticks (ADR-0011 §4). */
export interface TtkDistributionTicks {
  p25: number;
  p50: number;
  p90: number;
}

/** Quantitative game-feel & pacing telemetry matching `aetheria-verify`'s `FeelReport` (ADR-0011 §4). */
export interface FeelReport {
  input_to_cue_latency_ticks: number;
  ttk_distribution_ticks: TtkDistributionTicks;
  hitstop_shake_density: number;
  movement_coverage_pct: number;
  stuck_time_ratio: number;
  /** Rolling 600-tick combat/interaction event density series. */
  pacing_intensity_curve: number[];
  /** Median luminance contrast ratio on Tier-1 frame (targets >= 3.0 silhouettes / >= 4.5 HUD). */
  contrast_score_wcag: number;
}

/** Computed delta summary comparing Variant B against baseline Variant A. */
export interface FeelDeltaSummary {
  input_to_cue_latency_ticks: number;
  ttk_p25_ticks: number;
  ttk_p50_ticks: number;
  ttk_p90_ticks: number;
  hitstop_shake_density: number;
  movement_coverage_pct: number;
  stuck_time_ratio: number;
  contrast_score_wcag: number;
  pacing_peak_a: number;
  pacing_peak_b: number;
  pacing_mean_a: number;
  pacing_mean_b: number;
}

/** Matches `aetheria_ecs::EntityId` JSON representation (`{ index, gen }`). */
export interface EntityIdRef {
  index: number;
  gen: number;
}

/** Matches `aetheria_sim::TickPhase` enum serialization. */
export type TickPhase =
  | 'InputIngest'
  | 'ScriptPreStep'
  | 'GameplayIntent'
  | 'PhysicsStep'
  | 'CombatAndState'
  | 'InvariantCheck'
  | 'HashAndCheckpoint'
  | (string & {});

/** Matches `aetheria_sim::CausalEventLink` 1:1. */
export interface CausalEventLink {
  tick: number;
  phase: TickPhase;
  kind: string;
  source_entity: EntityIdRef | null;
  target_entity: EntityIdRef | null;
  seq: number;
  payload_json: string;
}

/** Matches `aetheria_sim::CausalEntityDelta` 1:1. */
export interface CausalEntityDelta {
  entity_id: EntityIdRef;
  change_kind: 'spawned' | 'despawned' | 'modified' | (string & {});
  changed_components: string[];
  linked_event_seqs: number[];
}

/** Matches `aetheria_physics::PhysicsEvent` 1:1. */
export interface PhysicsEventRecord {
  entity_a: number;
  entity_b: number;
  kind: string;
  seq: number;
  penetration_depth: number;
  normal: { x: number; y: number };
  total_impulse: number;
}

/** Matches `aetheria_sim::TickTraceReport` 1:1. */
export interface TickTraceReport {
  from_tick: number;
  to_tick: number;
  hash_before: string;
  hash_after: string;
  events: CausalEventLink[];
  physics_events: PhysicsEventRecord[];
  entity_deltas: CausalEntityDelta[];
  violations: ViolationRecord[];
  omitted_deltas: number;
  summary: string;
}

/** Matches `aetheria_verify::ReplayBranchReport` 1:1. */
export interface ReplayBranchReport {
  fork_tick: number;
  end_tick: number;
  ticks_compared: number;
  diverged: boolean;
  first_divergence_tick: number | null;
  baseline_final_hash: string;
  branch_final_hash: string;
  baseline_entity_count: number;
  branch_entity_count: number;
  entity_count_delta: number;
  baseline_event_count: number;
  branch_event_count: number;
  event_count_delta: number;
  metric_deltas: Record<string, number>;
}

/** Matches `aetheria_protocol::SliceCompareResult` counterfactual payload 1:1. */
export interface SliceCompareCounterfactualResponse {
  branch_report?: ReplayBranchReport;
  png_hash_a: string;
  png_hash_b: string;
  metric_deltas: Record<string, unknown>;
}

/** Parses a decimal or `0x`-prefixed 64-bit seed string into `(lo, hi)` `u32` halves. */
export function parseSeedU64(raw: string): { lo: number; hi: number; hex: string } {
  const cleaned = raw.trim().toLowerCase();
  let value: bigint;
  try {
    value = cleaned.startsWith('0x') ? BigInt(cleaned) : BigInt(cleaned || '0');
  } catch {
    value = 0xae74e21a00000001n;
  }
  const masked = value & 0xffffffffffffffffn;
  const lo = Number(masked & 0xffffffffn) >>> 0;
  const hi = Number((masked >> 32n) & 0xffffffffn) >>> 0;
  return {
    lo,
    hi,
    hex: `0x${masked.toString(16).padStart(16, '0')}`,
  };
}
