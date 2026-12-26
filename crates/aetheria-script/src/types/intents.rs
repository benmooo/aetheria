use aetheria_ecs::EntityId;
use aetheria_math::{Tick, Vec2};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::ScriptCapability;
#[allow(unused_imports)]
use super::ScriptLimits;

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
