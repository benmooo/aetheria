//! Core capability-gated scripting types, errors, limits, and host trait boundary.

use crate::guard::HostGuard;
use aetheria_ecs::EntityId;
use aetheria_math::{StateHash, Tick, Vec2};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Default ceiling on `query-radius` results (ADR-0003 §2).
pub const DEFAULT_MAX_QUERY_RESULTS: u32 = 128;

/// Default byte cap on `emit-event` payloads (ADR-0003 §2).
pub const DEFAULT_MAX_EVENT_BYTES: usize = 4_096;

/// Default per-tick event emission cap per script module.
pub const DEFAULT_MAX_EVENTS_PER_TICK: u32 = 64;

/// Default synchronous fuel budget per module per tick (ADR-0003 §1).
pub const DEFAULT_FUEL_PER_TICK: u64 = 500_000;

/// Default 16 MiB Wasm linear memory cap per module (ADR-0003 §1).
pub const DEFAULT_MAX_LINEAR_MEMORY_BYTES: usize = 16 * 1024 * 1024;

/// Allowlisted script capabilities declared in `game.toml` (ADR-0003 §2).
///
/// Strictly `postcard`-compatible (unit variants only).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum ScriptCapability {
    /// Allows read-only world queries (`get-pos`, `get-hp-bp`, `query-radius`).
    ReadWorld,
    /// Allows queuing `apply-impulse` intents.
    ApplyImpulse,
    /// Allows queuing `spawn-prefab` intents.
    SpawnPrefab,
    /// Allows queuing `emit-event` intents.
    EmitEvent,
    /// Allows drawing from deterministic `RngSubsystem::Script` streams.
    Rng,
}

impl ScriptCapability {
    /// Returns the canonical `game.toml` capability identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadWorld => "read_world",
            Self::ApplyImpulse => "apply_impulse",
            Self::SpawnPrefab => "spawn_prefab",
            Self::EmitEvent => "emit_event",
            Self::Rng => "rng",
        }
    }

    /// Parses a `game.toml` capability identifier string.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "read_world" => Some(Self::ReadWorld),
            "apply_impulse" => Some(Self::ApplyImpulse),
            "spawn_prefab" => Some(Self::SpawnPrefab),
            "emit_event" => Some(Self::EmitEvent),
            "rng" => Some(Self::Rng),
            _ => None,
        }
    }
}

/// Engine-enforced sandbox and Behavior IR resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptLimits {
    /// Ceiling applied to `query-radius` `max_results`.
    pub max_query_results: u32,
    /// Maximum UTF-8 byte length of a single `emit-event` payload.
    pub max_event_bytes: usize,
    /// Maximum number of `emit-event` calls permitted per module per tick.
    pub max_events_per_tick: u32,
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

/// Explicit mutation intents emitted by Tier-1 Behavior IR or Tier-2 Wasm scripts.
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
    /// Emits a non-authoritative presentation cue (excluded from `state_hash`).
    EmitCue {
        /// Associated entity.
        entity: EntityId,
        /// Cue identifier (e.g., `"sfx_pulse_fire"`).
        cue_id: String,
    },
    /// Emits an authoritative script event.
    EmitEvent {
        /// Event kind string.
        kind: String,
        /// UTF-8 JSON event payload (size-capped by [`ScriptLimits::max_event_bytes`]).
        payload_json: String,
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

    /// Event payload exceeded [`ScriptLimits::max_event_bytes`].
    #[error("ERR_PAYLOAD_TOO_LARGE: event payload {actual_bytes} bytes exceeds limit {max_bytes}")]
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

    /// Behavior IR validation or compilation error.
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

/// Atomic output produced by running a single script module for one tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptTickOutput {
    /// Module identifier.
    pub module_id: String,
    /// Committed mutation intents (empty if the module failed/trapped this tick).
    pub intents: Vec<ScriptIntent>,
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
    /// Deterministic base seed for `RngSubsystem::Script` draws.
    pub rng_seed: u64,
    /// Per-stream draw counters for reproducible sequential RNG draws.
    pub rng_counters: BTreeMap<u32, u32>,
}

impl ScriptWorldView for OwnedScriptWorld {
    fn get_pos(&self, id: EntityId) -> Option<Vec2> {
        self.positions.get(&id).copied().map(Vec2::canonicalized)
    }

    fn get_hp_bp(&self, id: EntityId) -> Option<i64> {
        self.hp_bp.get(&id).copied()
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
}

/// Read-only world query and RNG interface exposed to scripts via [`HostGuard`].
///
/// Matches the canonical `aetheria:sim@0.1.0` WIT `host` interface (ADR-0003 §2).
pub trait ScriptWorldView {
    /// Returns the world-space position of `id`, if alive and positioned.
    fn get_pos(&self, id: EntityId) -> Option<Vec2>;

    /// Returns current HP in basis points for `id`, if alive and possessing health.
    fn get_hp_bp(&self, id: EntityId) -> Option<i64>;

    /// Returns entities within `radius` of `center` matching `tag`, capped at `max_results`.
    fn query_radius(&self, center: Vec2, radius: f32, tag: &str, max_results: u32)
    -> Vec<EntityId>;

    /// Draws the next deterministic `u32` from `RngSubsystem::Script(stream)`.
    fn rng_next_u32(&mut self, stream: u32) -> u32;

    /// Exports an owned `'static` snapshot for native `wasmtime` execution (zero `unsafe`).
    fn to_owned_snapshot(&self) -> OwnedScriptWorld {
        OwnedScriptWorld::default()
    }
}

/// Narrow execution trait implemented by Tier-2 Wasmtime modules and test/mock hosts.
pub trait ScriptHost: Send {
    /// Returns static module metadata (ID, hash, fuel budget, capabilities).
    fn meta(&self) -> &ScriptModuleMeta;

    /// Executes one deterministic simulation tick through the capability-gated `guard`.
    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError>;
}
