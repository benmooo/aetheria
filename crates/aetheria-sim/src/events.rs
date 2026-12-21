//! Authoritative simulation events, tick phases, violations, and downstream presentation cues.

use aetheria_ecs::EntityId;
use aetheria_math::{Tick, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Canonical 7-phase fixed-timestep execution order (RFC-0001 §5.1).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum TickPhase {
    /// Phase 1: Decode and sort quantized `InputFrame`s by `player_id`.
    InputIngest,
    /// Phase 2: Execute Tier-1 Behavior IR and Tier-2 scripts within fuel budgets.
    ScriptPreStep,
    /// Phase 3: Apply movement, dash, attack, cooldown, and fixed-point economy mutations.
    GameplayIntent,
    /// Phase 4: Step `rapier2d` and emit canonically sorted collision/sensor events.
    PhysicsStep,
    /// Phase 5: Resolve damage, status effects, deaths, spawns, loot drops, and room transitions.
    CombatAndState,
    /// Phase 6: Evaluate active runtime invariants and record violations.
    InvariantCheck,
    /// Phase 7: Compute canonical `BLAKE3` state hash and push checkpoint snapshot.
    HashAndCheckpoint,
}

/// Severity level for runtime invariant violations.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum Severity {
    /// Informational note.
    Info,
    /// Non-fatal warning (e.g., performance budget exceedance).
    Warn,
    /// Authoritative invariant failure.
    Error,
    /// Fatal simulation integrity failure (e.g., `NaN`/`Inf` transform).
    Fatal,
}

/// Authoritative simulation event buffered and canonically sorted each tick.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimEvent {
    /// Tick phase in which this event was emitted.
    pub phase: TickPhase,
    /// Optional source entity.
    pub source_entity: Option<EntityId>,
    /// Optional target entity.
    pub target_entity: Option<EntityId>,
    /// Stable event kind tag (e.g., `"contact_started"`, `"damage_dealt"`).
    pub kind: String,
    /// Monotonic sequence number within the simulation run.
    pub seq: u64,
    /// Optional structured JSON payload string (empty string if unused).
    pub payload_json: String,
}

impl SimEvent {
    /// Canonical sort key `(phase, source_entity, target_entity, kind, seq)`.
    #[inline]
    pub fn sort_key(&self) -> (TickPhase, Option<EntityId>, Option<EntityId>, &str, u64) {
        (
            self.phase,
            self.source_entity,
            self.target_entity,
            self.kind.as_str(),
            self.seq,
        )
    }
}

/// Purely visual/audio cue emitted for downstream consumers (`aetheria-render`, audio).
///
/// **Explicitly excluded from `BLAKE3` state hashes** so tweaking juice, screen shake,
/// particles, or SFX volume never invalidates replays (`docs/specs/blueprint-roguelike.md` §5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PresentationCue {
    /// Tick on which the cue was emitted.
    pub tick: Tick,
    /// Stable cue identifier (e.g., `"sfx_pulse_fire"`, `"camera_shake"`).
    pub cue_id: String,
    /// Optional associated entity.
    pub entity_id: Option<EntityId>,
    /// World X coordinate (Y-down, normalized).
    pub x: f32,
    /// World Y coordinate (Y-down, normalized).
    pub y: f32,
    /// Optional intensity scalar (normalized).
    pub intensity: f32,
    /// Optional metadata payload JSON string.
    pub payload_json: String,
}

impl PresentationCue {
    /// Creates a new downstream [`PresentationCue`] with signed-zero-normalized coordinates.
    #[must_use]
    pub fn new(
        tick: Tick,
        cue_id: impl Into<String>,
        entity_id: Option<EntityId>,
        x: f32,
        y: f32,
        intensity: f32,
    ) -> Self {
        Self {
            tick,
            cue_id: cue_id.into(),
            entity_id,
            x: canonicalize_f32(x),
            y: canonicalize_f32(y),
            intensity: canonicalize_f32(intensity),
            payload_json: String::new(),
        }
    }
}

/// Recorded runtime invariant violation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InvariantViolation {
    /// Invariant rule identifier (e.g., `"no_wall_tunneling"`).
    pub rule_id: String,
    /// Violation severity.
    pub severity: Severity,
    /// Tick when the violation occurred.
    pub tick: Tick,
    /// Tick phase when detected.
    pub phase: TickPhase,
    /// Entities implicated in the violation (sorted canonically).
    pub entities: Vec<EntityId>,
    /// Human-readable diagnostic explanation.
    pub detail: String,
}
