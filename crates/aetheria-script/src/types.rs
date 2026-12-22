//! Core capability-gated scripting types, errors, limits, and host trait boundaries
//! for both `aetheria:sim@0.1.0` (ADR-0003) and `aetheria:sim@0.2.0` (ADR-0010).

use crate::guard::HostGuard;
use aetheria_ecs::{ComponentMeta, EntityId};
use aetheria_math::{StateHash, Tick, Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Default ceiling on spatial/tag query results (ADR-0003 §2, ADR-0010 §3).
pub const DEFAULT_MAX_QUERY_RESULTS: u32 = 128;

/// Default byte cap on `emit-event`, `emit-ui-signal`, and `patch-component-json` payloads
/// (ADR-0003 §2, ADR-0010 §3).
pub const DEFAULT_MAX_EVENT_BYTES: usize = 4_096;

/// Default per-tick event emission cap per script module.
pub const DEFAULT_MAX_EVENTS_PER_TICK: u32 = 64;

/// Default per-tick presentation cue emission cap per script module.
pub const DEFAULT_MAX_CUES_PER_TICK: u32 = 64;

/// Default per-tick UI signal emission cap per script module.
pub const DEFAULT_MAX_UI_SIGNALS_PER_TICK: u32 = 64;

/// Default per-tick component patch cap per script module.
pub const DEFAULT_MAX_PATCHES_PER_TICK: u32 = 64;

/// Default synchronous fuel budget per module per tick (ADR-0003 §1).
pub const DEFAULT_FUEL_PER_TICK: u64 = 500_000;

/// Default 16 MiB Wasm linear memory cap per module (ADR-0003 §1).
pub const DEFAULT_MAX_LINEAR_MEMORY_BYTES: usize = 16 * 1024 * 1024;

const fn default_max_cues_per_tick() -> u32 {
    DEFAULT_MAX_CUES_PER_TICK
}

const fn default_max_ui_signals_per_tick() -> u32 {
    DEFAULT_MAX_UI_SIGNALS_PER_TICK
}

const fn default_max_patches_per_tick() -> u32 {
    DEFAULT_MAX_PATCHES_PER_TICK
}

/// Allowlisted script capabilities declared in `game.toml` (ADR-0003 §2, ADR-0010 §3).
///
/// Strictly `postcard`-compatible (unit variants only).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum ScriptCapability {
    /// Allows read-only world and input queries (`get-pos`, `get-hp-bp`, `get-input`,
    /// `get-component-json`, `query-radius`, `query-aabb`, `query-tag`).
    ReadWorld,
    /// Allows schema-validated component mutations (`patch-component-json`).
    MutateWorld,
    /// Allows queuing `apply-impulse` intents.
    ApplyImpulse,
    /// Allows queuing `spawn-prefab` intents.
    SpawnPrefab,
    /// Allows queuing `despawn` intents.
    Despawn,
    /// Allows queuing `request-level-transition` intents.
    LevelFlow,
    /// Allows queuing `emit-event` intents.
    EmitEvent,
    /// Allows queuing `emit-cue` presentation cue intents.
    EmitCue,
    /// Allows queuing `emit-ui-signal` intents.
    EmitUiSignal,
    /// Allows drawing from deterministic `RngSubsystem::Script` streams.
    Rng,
}

impl ScriptCapability {
    /// Returns the canonical `game.toml` capability identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadWorld => "read_world",
            Self::MutateWorld => "mutate_world",
            Self::ApplyImpulse => "apply_impulse",
            Self::SpawnPrefab => "spawn_prefab",
            Self::Despawn => "despawn",
            Self::LevelFlow => "level_flow",
            Self::EmitEvent => "emit_event",
            Self::EmitCue => "emit_cue",
            Self::EmitUiSignal => "emit_ui_signal",
            Self::Rng => "rng",
        }
    }

    /// Parses a `game.toml` capability identifier string.
    ///
    /// Accepts all `@0.1.0` strings and ADR-0010 §3 shorthand aliases (`"spawn"`,
    /// `"cues"`, `"ui_signals"`).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "read_world" => Some(Self::ReadWorld),
            "mutate_world" => Some(Self::MutateWorld),
            "apply_impulse" => Some(Self::ApplyImpulse),
            "spawn_prefab" | "spawn" => Some(Self::SpawnPrefab),
            "despawn" => Some(Self::Despawn),
            "level_flow" => Some(Self::LevelFlow),
            "emit_event" => Some(Self::EmitEvent),
            "emit_cue" | "cues" => Some(Self::EmitCue),
            "emit_ui_signal" | "ui_signals" => Some(Self::EmitUiSignal),
            "rng" => Some(Self::Rng),
            _ => None,
        }
    }
}

/// Axis-aligned bounding box matching WIT `aetheria:sim@0.2.0` `record aabb`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptAabb {
    /// Minimum X world coordinate.
    pub min_x: f32,
    /// Minimum Y world coordinate.
    pub min_y: f32,
    /// Maximum X world coordinate.
    pub max_x: f32,
    /// Maximum Y world coordinate.
    pub max_y: f32,
}

impl ScriptAabb {
    /// Constructs a new [`ScriptAabb`].
    #[must_use]
    pub const fn new(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> Self {
        Self {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    /// Normalizes `-0.0` to `+0.0` on all four coordinates.
    #[must_use]
    pub fn canonicalized(self) -> Self {
        Self {
            min_x: canonicalize_f32(self.min_x),
            min_y: canonicalize_f32(self.min_y),
            max_x: canonicalize_f32(self.max_x),
            max_y: canonicalize_f32(self.max_y),
        }
    }

    /// Returns `true` when `p` lies inside or on the boundary of this AABB.
    #[must_use]
    pub fn contains(self, p: Vec2) -> bool {
        p.x >= self.min_x && p.x <= self.max_x && p.y >= self.min_y && p.y <= self.max_y
    }
}

/// Quantized player input snapshot matching WIT `aetheria:sim@0.2.0` `record input-state`.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptInputState {
    /// Player slot index.
    pub player_id: u8,
    /// Quantized horizontal movement axis.
    pub move_x: i8,
    /// Quantized vertical movement axis.
    pub move_y: i8,
    /// Quantized horizontal aim axis.
    pub aim_x: i16,
    /// Quantized vertical aim axis.
    pub aim_y: i16,
    /// Action bitmask (`input.toml` bit assignments).
    pub action_bits: u32,
}

/// Serializable schema metadata used to validate `patch-component-json` calls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptComponentSchema {
    /// Canonical component name (e.g., `"combat.health"`).
    pub canonical_name: String,
    /// Canonical key-sorted JSON Schema 2020-12 generated by `schemars`.
    pub json_schema: Value,
    /// When `true`, guest `patch-component-json` calls targeting this component are rejected.
    pub read_only: bool,
}

impl ScriptComponentSchema {
    /// Builds a [`ScriptComponentSchema`] from ECS [`ComponentMeta`].
    #[must_use]
    pub fn from_meta(meta: &ComponentMeta, read_only: bool) -> Self {
        Self {
            canonical_name: meta.canonical_name.to_string(),
            json_schema: meta.json_schema.clone(),
            read_only,
        }
    }
}

/// Engine-enforced sandbox and Behavior IR resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptLimits {
    /// Ceiling applied to spatial/tag query `max_results` (`<= 128`).
    pub max_query_results: u32,
    /// Maximum UTF-8 byte length of a single JSON payload (`emit-event`, `emit-ui-signal`, `patch-component-json`).
    pub max_event_bytes: usize,
    /// Maximum number of `emit-event` calls permitted per module per tick.
    pub max_events_per_tick: u32,
    /// Maximum number of `emit-cue` calls permitted per module per tick.
    #[serde(default = "default_max_cues_per_tick")]
    pub max_cues_per_tick: u32,
    /// Maximum number of `emit-ui-signal` calls permitted per module per tick.
    #[serde(default = "default_max_ui_signals_per_tick")]
    pub max_ui_signals_per_tick: u32,
    /// Maximum number of `patch-component-json` calls permitted per module per tick.
    #[serde(default = "default_max_patches_per_tick")]
    pub max_patches_per_tick: u32,
    /// Default per-tick instruction fuel budget.
    pub default_fuel_per_tick: u64,
    /// Maximum linear memory size per Wasm module instance (bytes).
    pub max_linear_memory_bytes: usize,
    /// Maximum funcref/externref table elements per Wasm module instance.
    pub max_table_elements: u32,
    /// Maximum nested component instances per module.
    pub max_instances: u32,
    /// Maximum linear memories per module.
    pub max_memories: u32,
    /// Maximum tables per module.
    pub max_tables: u32,
    /// Maximum allowed nesting depth for Tier-1 `Predicate` expressions.
    pub max_predicate_depth: usize,
    /// Maximum number of rules in a single Tier-1 `BehaviorProgram`.
    pub max_rules_per_program: usize,
    /// Maximum number of actions in a single Tier-1 `BehaviorRule`.
    pub max_actions_per_rule: usize,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self {
            max_query_results: DEFAULT_MAX_QUERY_RESULTS,
            max_event_bytes: DEFAULT_MAX_EVENT_BYTES,
            max_events_per_tick: DEFAULT_MAX_EVENTS_PER_TICK,
            max_cues_per_tick: DEFAULT_MAX_CUES_PER_TICK,
            max_ui_signals_per_tick: DEFAULT_MAX_UI_SIGNALS_PER_TICK,
            max_patches_per_tick: DEFAULT_MAX_PATCHES_PER_TICK,
            default_fuel_per_tick: DEFAULT_FUEL_PER_TICK,
            max_linear_memory_bytes: DEFAULT_MAX_LINEAR_MEMORY_BYTES,
            max_table_elements: 4_096,
            max_instances: 4,
            max_memories: 1,
            max_tables: 2,
            max_predicate_depth: 16,
            max_rules_per_program: 256,
            max_actions_per_rule: 32,
        }
    }
}

/// Static manifest metadata for a registered script module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptModuleMeta {
    /// Stable module identifier (matches `[scripts.<module_id>]` in `game.toml`).
    pub module_id: String,
    /// Content `BLAKE3` digest recorded into `.replay.json`.
    pub blake3_hash: StateHash,
    /// Per-tick fuel budget (capped at engine maximum if needed).
    pub fuel_per_tick: u64,
    /// Deterministic execution and intent-ordering priority (lower runs first).
    #[serde(default)]
    pub script_priority: i32,
    /// Explicitly granted capability allowlist.
    pub capabilities: BTreeSet<ScriptCapability>,
}

impl ScriptModuleMeta {
    /// Returns `true` when `cap` is granted to this module.
    #[must_use]
    pub fn has_capability(&self, cap: ScriptCapability) -> bool {
        self.capabilities.contains(&cap)
    }
}

/// Explicit mutation intents emitted by Tier-1 Behavior IR or Tier-2 Wasm/static scripts.
///
/// Strictly `postcard`-compatible (externally tagged enum, flat fields).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum ScriptIntent {
    /// Applies a physics impulse to `entity`.
    ApplyImpulse {
        /// Target entity.
        entity: EntityId,
        /// X impulse component (finite, signed-zero normalized).
        dx: f32,
        /// Y impulse component (finite, signed-zero normalized).
        dy: f32,
    },
    /// Spawns a named prefab at world position `pos`.
    SpawnPrefab {
        /// Prefab identifier.
        prefab: String,
        /// World-space spawn position (finite, signed-zero normalized).
        pos: Vec2,
    },
    /// Despawns `entity` at the end of `ScriptPreStep`.
    Despawn {
        /// Target entity.
        entity: EntityId,
    },
    /// Applies a schema-validated canonical JSON patch to `entity`'s `component`.
    PatchComponentJson {
        /// Target entity.
        entity: EntityId,
        /// Registered writable component name.
        component: String,
        /// Canonicalized UTF-8 JSON patch payload.
        patch_json: String,
    },
    /// Requests a deterministic level/stage transition.
    RequestLevelTransition {
        /// Target level identifier.
        level_id: String,
        /// Spawn anchor identifier inside the target level.
        entry_spawn: String,
    },
    /// Spawns a projectile owned by `source`.
    SpawnProjectile {
        /// Firing entity.
        source: EntityId,
        /// Projectile prefab identifier.
        prefab: String,
        /// Initial speed in world units/sec (finite, signed-zero normalized).
        speed: f32,
        /// Damage in fixed-point basis points.
        damage_bp: i64,
    },
    /// Applies a timed status effect to `target`.
    ApplyStatus {
        /// Target entity.
        target: EntityId,
        /// Status effect identifier.
        kind: String,
        /// Duration in discrete simulation ticks.
        duration_ticks: u32,
        /// Effect potency in basis points.
        potency_bp: i64,
    },
    /// Adjusts a basis-point stat on `target`.
    ModifyStatBp {
        /// Target entity.
        target: EntityId,
        /// Stat name (e.g., `"hp_bp"`, `"stamina_bp"`).
        stat: String,
        /// Signed basis-point delta.
        delta_bp: i64,
    },
    /// Emits a non-authoritative presentation cue tied to an entity (Tier-1 Behavior IR).
    EmitCue {
        /// Associated entity.
        entity: EntityId,
        /// Cue identifier (e.g., `"sfx_pulse_fire"`).
        cue_id: String,
    },
    /// Emits a non-authoritative positional presentation cue (`aetheria:sim@0.2.0`).
    EmitCueAt {
        /// Cue identifier (e.g., `"sfx_jump"`).
        cue_id: String,
        /// World-space position (finite, signed-zero normalized).
        pos: Vec2,
        /// Intensity scalar (finite, signed-zero normalized).
        intensity: f32,
    },
    /// Emits an authoritative script event.
    EmitEvent {
        /// Event kind string.
        kind: String,
        /// UTF-8 JSON event payload (size-capped by [`ScriptLimits::max_event_bytes`]).
        payload_json: String,
    },
    /// Emits a downstream UI signal (`aetheria:sim@0.2.0`).
    EmitUiSignal {
        /// UI binding key.
        key: String,
        /// Canonicalized UTF-8 JSON value payload.
        value_json: String,
    },
    /// Requests an FSM state transition on `entity`.
    TransitionState {
        /// Target entity.
        entity: EntityId,
        /// Destination state name.
        state: String,
    },
    /// Sets a named cooldown timer on `entity`.
    SetCooldown {
        /// Target entity.
        entity: EntityId,
        /// Cooldown slot name.
        slot: String,
        /// Duration in discrete simulation ticks.
        ticks: u32,
    },
}

impl ScriptIntent {
    /// Returns the primary target [`EntityId`] associated with this intent, if any.
    #[must_use]
    pub const fn target_entity(&self) -> Option<EntityId> {
        match self {
            Self::ApplyImpulse { entity, .. }
            | Self::Despawn { entity }
            | Self::PatchComponentJson { entity, .. }
            | Self::EmitCue { entity, .. }
            | Self::TransitionState { entity, .. }
            | Self::SetCooldown { entity, .. } => Some(*entity),
            Self::SpawnProjectile { source, .. } => Some(*source),
            Self::ApplyStatus { target, .. } | Self::ModifyStatBp { target, .. } => Some(*target),
            Self::SpawnPrefab { .. }
            | Self::RequestLevelTransition { .. }
            | Self::EmitCueAt { .. }
            | Self::EmitEvent { .. }
            | Self::EmitUiSignal { .. } => None,
        }
    }
}

/// A validated intent annotated with its canonical ADR-0010 §3 ordering key:
/// `(script_priority, invocation_order, EntityId)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QueuedScriptIntent {
    /// Originating module's `script_priority` (lower runs first).
    pub script_priority: i32,
    /// Zero-based invocation sequence number within the module's execution.
    pub invocation_order: u32,
    /// Target entity ID (`EntityId::INVALID` for non-entity intents).
    pub entity_id: EntityId,
    /// Validated, float-canonicalized mutation intent.
    pub intent: ScriptIntent,
}

impl QueuedScriptIntent {
    /// Returns the canonical sorting key `(script_priority, invocation_order, EntityId)`.
    #[must_use]
    pub const fn sort_key(&self) -> (i32, u32, EntityId) {
        (self.script_priority, self.invocation_order, self.entity_id)
    }
}

/// Sorts queued script intents in canonical ADR-0010 §3 order:
/// `(script_priority, invocation_order, EntityId)`.
pub fn sort_canonical_intents(intents: &mut [QueuedScriptIntent]) {
    intents.sort_by_key(QueuedScriptIntent::sort_key);
}

/// Deterministic error returned by scripting compilation, capability checks, or execution.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ScriptError {
    /// Module invoked a host import without the required capability.
    #[error("ERR_CAPABILITY_DENIED: module `{module_id}` lacks capability `{}`", capability.as_str())]
    CapabilityDenied {
        /// Offending module ID.
        module_id: String,
        /// Missing capability.
        capability: ScriptCapability,
    },

    /// Guest or Behavior IR supplied a non-finite floating-point number (`NaN`/`Inf`).
    #[error("script_invalid_float: non-finite float in `{field}` (bits 0x{value_bits:08x})")]
    InvalidFloat {
        /// Field or argument name.
        field: String,
        /// Raw IEEE-754 `f32` bit pattern.
        value_bits: u32,
    },

    /// Module exhausted its deterministic per-tick fuel budget.
    #[error(
        "script_fuel_exhausted: module `{module_id}` at tick {tick} consumed {fuel_consumed}/{fuel_budget}"
    )]
    FuelExhausted {
        /// Offending module ID.
        module_id: String,
        /// Simulation tick where exhaustion occurred.
        tick: Tick,
        /// Configured budget.
        fuel_budget: u64,
        /// Total fuel consumed when halted.
        fuel_consumed: u64,
    },

    /// Module trapped during execution or dry-run validation.
    #[error("script_trapped: module `{module_id}` at tick {tick}: {reason}")]
    Trapped {
        /// Offending module ID.
        module_id: String,
        /// Simulation tick where the trap occurred.
        tick: Tick,
        /// Deterministic trap reason.
        reason: String,
    },

    /// JSON payload exceeded [`ScriptLimits::max_event_bytes`].
    #[error("ERR_PAYLOAD_TOO_LARGE: payload {actual_bytes} bytes exceeds limit {max_bytes}")]
    PayloadTooLarge {
        /// Actual UTF-8 payload byte length.
        actual_bytes: usize,
        /// Maximum allowed byte length.
        max_bytes: usize,
    },

    /// Module exceeded [`ScriptLimits::max_events_per_tick`].
    #[error("ERR_EVENT_CAP_EXCEEDED: exceeded {max_events} events per tick")]
    EventCapExceeded {
        /// Maximum allowed events per tick.
        max_events: u32,
    },

    /// Module exceeded [`ScriptLimits::max_cues_per_tick`].
    #[error("ERR_CUE_CAP_EXCEEDED: exceeded {max_cues} cues per tick")]
    CueCapExceeded {
        /// Maximum allowed cues per tick.
        max_cues: u32,
    },

    /// Module exceeded [`ScriptLimits::max_ui_signals_per_tick`].
    #[error("ERR_UI_SIGNAL_CAP_EXCEEDED: exceeded {max_signals} ui signals per tick")]
    UiSignalCapExceeded {
        /// Maximum allowed UI signals per tick.
        max_signals: u32,
    },

    /// Module exceeded [`ScriptLimits::max_patches_per_tick`].
    #[error("ERR_PATCH_CAP_EXCEEDED: exceeded {max_patches} component patches per tick")]
    PatchCapExceeded {
        /// Maximum allowed component patches per tick.
        max_patches: u32,
    },

    /// Behavior IR, schema patch, or host argument validation error.
    #[error("ERR_INVALID_SCRIPT: {0}")]
    ValidationFailed(String),

    /// Requested module ID was not found in active or staged slots.
    #[error("ERR_MODULE_NOT_FOUND: module `{0}` not found")]
    ModuleNotFound(String),

    /// `postcard` serialization error.
    #[error("postcard serialization error: {0}")]
    Postcard(String),
}

impl ScriptError {
    /// Returns the canonical diagnostic/invariant rule code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::CapabilityDenied { .. } => "ERR_CAPABILITY_DENIED",
            Self::InvalidFloat { .. } => "script_invalid_float",
            Self::FuelExhausted { .. } => "script_fuel_exhausted",
            Self::Trapped { .. } => "script_trapped",
            Self::PayloadTooLarge { .. } => "ERR_PAYLOAD_TOO_LARGE",
            Self::EventCapExceeded { .. } => "ERR_EVENT_CAP_EXCEEDED",
            Self::CueCapExceeded { .. } => "ERR_CUE_CAP_EXCEEDED",
            Self::UiSignalCapExceeded { .. } => "ERR_UI_SIGNAL_CAP_EXCEEDED",
            Self::PatchCapExceeded { .. } => "ERR_PATCH_CAP_EXCEEDED",
            Self::ValidationFailed(_) => "ERR_INVALID_SCRIPT",
            Self::ModuleNotFound(_) => "ERR_MODULE_NOT_FOUND",
            Self::Postcard(_) => "ERR_SERIALIZATION",
        }
    }
}

/// Structured deterministic violation emitted on trap, fuel exhaustion, or invalid float.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptViolation {
    /// Canonical violation rule ID (e.g., `"script_fuel_exhausted"`, `"script_trapped"`, `"script_invalid_float"`).
    pub rule_id: String,
    /// Module ID responsible for the violation.
    pub module_id: String,
    /// Tick at which the violation occurred.
    pub tick: Tick,
    /// Fuel consumed prior to abort.
    pub fuel_consumed: u64,
    /// Human-readable deterministic detail.
    pub detail: String,
}

/// Atomic output produced by running a single script module for one tick or `on_load`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptTickOutput {
    /// Module identifier.
    pub module_id: String,
    /// Committed mutation intents (empty if the module failed/trapped this tick).
    pub intents: Vec<ScriptIntent>,
    /// Committed mutation intents paired with canonical `(script_priority, invocation_order, EntityId)` keys.
    #[serde(default)]
    pub queued_intents: Vec<QueuedScriptIntent>,
    /// Violations recorded during execution (empty on clean run).
    pub violations: Vec<ScriptViolation>,
    /// Fuel consumed during execution.
    pub fuel_consumed: u64,
}

/// Owned, `'static` snapshot of [`ScriptWorldView`] enabling zero-`unsafe`
/// execution inside `wasmtime::Store<T: 'static>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnedScriptWorld {
    /// World-space entity positions keyed by canonical [`EntityId`].
    pub positions: BTreeMap<EntityId, Vec2>,
    /// Entity HP values in basis points keyed by canonical [`EntityId`].
    pub hp_bp: BTreeMap<EntityId, i64>,
    /// Entity tag sets keyed by canonical [`EntityId`].
    pub tags: BTreeMap<EntityId, BTreeSet<String>>,
    /// Per-player quantized input snapshots keyed by `player_id`.
    #[serde(default)]
    pub inputs: BTreeMap<u8, ScriptInputState>,
    /// Canonical JSON component values keyed by `(EntityId, component_name)`.
    #[serde(default)]
    pub components: BTreeMap<EntityId, BTreeMap<String, String>>,
    /// Registered component schemas keyed by canonical component name.
    #[serde(default)]
    pub component_schemas: BTreeMap<String, ScriptComponentSchema>,
    /// Deterministic base seed for `RngSubsystem::Script` draws.
    pub rng_seed: u64,
    /// Per-stream draw counters for reproducible sequential RNG draws.
    pub rng_counters: BTreeMap<u32, u32>,
}

impl OwnedScriptWorld {
    /// Inserts or updates a registered component schema from ECS [`ComponentMeta`].
    pub fn register_component_meta(&mut self, meta: &ComponentMeta, read_only: bool) {
        self.component_schemas.insert(
            meta.canonical_name.to_string(),
            ScriptComponentSchema::from_meta(meta, read_only),
        );
    }

    /// Sets a canonical JSON component value on `id`.
    pub fn set_component_json(
        &mut self,
        id: EntityId,
        component: impl Into<String>,
        value_json: impl Into<String>,
    ) {
        self.components
            .entry(id)
            .or_default()
            .insert(component.into(), value_json.into());
    }
}

impl ScriptWorldView for OwnedScriptWorld {
    fn get_pos(&self, id: EntityId) -> Option<Vec2> {
        self.positions.get(&id).copied().map(Vec2::canonicalized)
    }

    fn get_hp_bp(&self, id: EntityId) -> Option<i64> {
        self.hp_bp.get(&id).copied()
    }

    fn get_input(&self, player_id: u8) -> Option<ScriptInputState> {
        self.inputs.get(&player_id).copied()
    }

    fn get_component_json(&self, id: EntityId, component: &str) -> Option<String> {
        self.components
            .get(&id)
            .and_then(|map| map.get(component))
            .cloned()
    }

    fn component_schema(&self, component: &str) -> Option<ScriptComponentSchema> {
        self.component_schemas.get(component).cloned()
    }

    fn query_radius(
        &self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Vec<EntityId> {
        let r_sq = radius * radius;
        let mut hits = Vec::new();
        // `self.positions` is a `BTreeMap`, so iteration is strictly ascending by `EntityId`.
        for (&id, &pos) in &self.positions {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|set| set.contains(tag)) {
                continue;
            }
            let dx = pos.x - center.x;
            let dy = pos.y - center.y;
            if dx * dx + dy * dy <= r_sq {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn query_aabb(&self, bounds: ScriptAabb, tag: &str, max_results: u32) -> Vec<EntityId> {
        let mut hits = Vec::new();
        for (&id, &pos) in &self.positions {
            if !tag.is_empty() && !self.tags.get(&id).is_some_and(|set| set.contains(tag)) {
                continue;
            }
            if bounds.contains(pos) {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn query_tag(&self, tag: &str, max_results: u32) -> Vec<EntityId> {
        let mut hits = Vec::new();
        for (&id, set) in &self.tags {
            if tag.is_empty() || set.contains(tag) {
                hits.push(id);
                if hits.len() >= max_results as usize {
                    break;
                }
            }
        }
        hits
    }

    fn rng_next_u32(&mut self, stream: u32) -> u32 {
        let counter = self.rng_counters.entry(stream).or_insert(0);
        let draw = *counter;
        *counter = counter.wrapping_add(1);
        let mut rng = aetheria_math::RngStream::new(
            self.rng_seed,
            aetheria_math::RngSubsystem::Script(stream),
            Tick::new(u64::from(draw)),
        );
        rng.next_u32()
    }

    fn to_owned_snapshot(&self) -> OwnedScriptWorld {
        self.clone()
    }
}

/// Read-only world query and RNG interface exposed to scripts via [`HostGuard`] and [`ScriptHostApi`].
///
/// Covers both `aetheria:sim@0.1.0` (ADR-0003 §2) and `aetheria:sim@0.2.0` (ADR-0010 §3).
pub trait ScriptWorldView {
    /// Returns the world-space position of `id`, if alive and positioned.
    fn get_pos(&self, id: EntityId) -> Option<Vec2>;

    /// Returns current HP in basis points for `id`, if alive and possessing health.
    fn get_hp_bp(&self, id: EntityId) -> Option<i64>;

    /// Returns quantized input state for `player_id` (`aetheria:sim@0.2.0`).
    fn get_input(&self, _player_id: u8) -> Option<ScriptInputState> {
        None
    }

    /// Returns canonical JSON for `component` on `id` (`aetheria:sim@0.2.0`).
    fn get_component_json(&self, _id: EntityId, _component: &str) -> Option<String> {
        None
    }

    /// Returns schema metadata for `component` to validate `patch-component-json`.
    fn component_schema(&self, _component: &str) -> Option<ScriptComponentSchema> {
        None
    }

    /// Returns entities within `radius` of `center` matching `tag`, capped at `max_results`.
    fn query_radius(&self, center: Vec2, radius: f32, tag: &str, max_results: u32)
    -> Vec<EntityId>;

    /// Returns entities inside `bounds` matching `tag`, capped at `max_results`.
    fn query_aabb(&self, _bounds: ScriptAabb, _tag: &str, _max_results: u32) -> Vec<EntityId> {
        Vec::new()
    }

    /// Returns entities carrying `tag`, capped at `max_results`.
    fn query_tag(&self, _tag: &str, _max_results: u32) -> Vec<EntityId> {
        Vec::new()
    }

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)`.
    fn rng_next_u32(&mut self, stream: u32) -> u32;

    /// Exports an owned `'static` snapshot for native `wasmtime` execution (zero `unsafe`).
    fn to_owned_snapshot(&self) -> OwnedScriptWorld {
        OwnedScriptWorld::default()
    }
}

/// Unified host validation & intent-queuing interface shared across `WasmtimeScriptHost`,
/// browser `WebAssembly.Instance` bridges, and [`StaticGuestPlugin`] (ADR-0010 §3–§4).
pub trait ScriptHostApi {
    // --- @0.1.0 backward-compatible read queries (`ReadWorld`) ---
    /// Reads an entity's world-space position (`ReadWorld`).
    fn get_pos(&mut self, id: EntityId) -> Result<Option<Vec2>, ScriptError>;

    /// Reads an entity's HP in basis points (`ReadWorld`).
    fn get_hp_bp(&mut self, id: EntityId) -> Result<Option<i64>, ScriptError>;

    // --- @0.2.0 read-only world & input queries (`ReadWorld`) ---
    /// Reads a player's quantized input state (`ReadWorld`).
    fn get_input(&mut self, player_id: u8) -> Result<Option<ScriptInputState>, ScriptError>;

    /// Reads a component's canonical JSON representation (`ReadWorld`).
    fn get_component_json(
        &mut self,
        id: EntityId,
        component: &str,
    ) -> Result<Option<String>, ScriptError>;

    /// Executes a bounded radius query (`ReadWorld`).
    fn query_radius(
        &mut self,
        center: Vec2,
        radius: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError>;

    /// Executes a bounded AABB query (`ReadWorld`).
    fn query_aabb(
        &mut self,
        bounds: ScriptAabb,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<EntityId>, ScriptError>;

    /// Executes a bounded tag query (`ReadWorld`).
    fn query_tag(&mut self, tag: &str, max_results: u32) -> Result<Vec<EntityId>, ScriptError>;

    // --- @0.2.0 explicit mutation intents ---
    /// Queues a `spawn-prefab` intent (`SpawnPrefab`).
    fn spawn_prefab(&mut self, prefab: &str, pos: Vec2) -> Result<Option<EntityId>, ScriptError>;

    /// Queues a `despawn` intent (`Despawn`).
    fn despawn(&mut self, id: EntityId) -> Result<(), ScriptError>;

    /// Validates against the ECS component schema and queues a `patch-component-json` intent (`MutateWorld`).
    fn patch_component_json(
        &mut self,
        id: EntityId,
        component: &str,
        patch_json: &str,
    ) -> Result<(), ScriptError>;

    /// Queues an `apply-impulse` intent (`ApplyImpulse`).
    fn apply_impulse(&mut self, id: EntityId, dx: f32, dy: f32) -> Result<(), ScriptError>;

    /// Queues a `request-level-transition` intent (`LevelFlow`).
    fn request_level_transition(
        &mut self,
        level_id: &str,
        entry_spawn: &str,
    ) -> Result<(), ScriptError>;

    // --- Authoritative events & presentation/UI signals ---
    /// Queues an `emit-event` intent (`EmitEvent`).
    fn emit_event(&mut self, kind: &str, payload_json: &str) -> Result<(), ScriptError>;

    /// Queues an `emit-cue` presentation intent (`EmitCue`).
    fn emit_cue(&mut self, cue_id: &str, pos: Vec2, intensity: f32) -> Result<(), ScriptError>;

    /// Queues an `emit-ui-signal` intent (`EmitUiSignal`).
    fn emit_ui_signal(&mut self, key: &str, value_json: &str) -> Result<(), ScriptError>;

    // --- Deterministic subsystem PRNG ---
    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)` (`Rng`).
    fn rng_next_u32(&mut self, stream: u32) -> Result<u32, ScriptError>;
}

/// Zero-overhead statically linked guest script trait compiled directly into release binaries
/// (ADR-0010 §4). Executes through the exact same [`ScriptHostApi`] layer as `WasmtimeScriptHost`.
pub trait StaticGuestPlugin: Send + Sync {
    /// Stable plugin identifier matching `[scripts.<id>]` in `game.toml`.
    fn id(&self) -> &'static str;

    /// Invoked once when entering or loading `level_id`.
    fn on_load(&mut self, host: &mut dyn ScriptHostApi, level_id: &str) -> Result<(), ScriptError>;

    /// Invoked once per deterministic simulation tick.
    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        tick: u64,
        dt_ticks: u32,
    ) -> Result<(), ScriptError>;
}

/// Narrow execution trait implemented by Tier-2 Wasmtime modules, [`crate::StaticPluginHost`],
/// and test/mock hosts.
pub trait ScriptHost: Send {
    /// Returns static module metadata (ID, hash, fuel budget, priority, capabilities).
    fn meta(&self) -> &ScriptModuleMeta;

    /// Optional `aetheria:sim@0.2.0` level-load hook. Defaults to a no-op for `@0.1.0` modules.
    fn on_load(&mut self, _level_id: &str, _guard: &mut HostGuard<'_>) -> Result<(), ScriptError> {
        Ok(())
    }

    /// Executes one deterministic simulation tick through the capability-gated `guard`.
    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError>;
}
