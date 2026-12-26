use std::collections::BTreeSet;

use aetheria_ecs::ComponentMeta;
use aetheria_math::{StateHash, Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
