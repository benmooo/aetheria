use aetheria_ecs::{CommandBuffer, DiffMode, World, WorldDiff};
use aetheria_math::{StateHash, Tick};
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_spec::CompiledProject;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SimError;
use crate::events::{InvariantViolation, PresentationCue, SimEvent, TickPhase};
use crate::input::{InputFrame, InputScript};

/// Mutable context passed to [`SimHooks`] during each phase of a simulation tick.
pub struct PhaseContext<'a> {
    /// Tick currently being executed (transitions from `T` to `T + 1` at `HashAndCheckpoint`).
    pub tick: Tick,
    /// Deterministic world RNG seed.
    pub world_seed: u64,
    /// Authoritative Sparse-Set ECS world.
    pub world: &'a mut World,
    /// Authoritative Y-down 2D physics world.
    pub physics: &'a mut Rapier2dBackend,
    /// Immutable compiled project specifications.
    pub project: &'a CompiledProject,
    /// Active Tier-2 script registry.
    pub scripts: &'a mut ScriptRegistry,
    /// Deferred ECS command buffer flushed deterministically at the end of `CombatAndState`.
    pub commands: &'a mut CommandBuffer,
    /// Clamped quantized inputs effective on this tick (sorted by `player_id`).
    pub inputs: &'a [InputFrame],
    /// Authoritative simulation event buffer for the current tick.
    pub events: &'a mut Vec<SimEvent>,
    /// Downstream visual/audio cues (excluded from `BLAKE3` state hash).
    pub presentation_cues: &'a mut Vec<PresentationCue>,
    /// Invariant violations detected during the current tick.
    pub violations: &'a mut Vec<InvariantViolation>,
    /// Monotonic event sequence counter.
    pub next_event_seq: &'a mut u64,
}

impl PhaseContext<'_> {
    /// Allocates the next monotonic event sequence number.
    #[inline]
    pub fn alloc_event_seq(&mut self) -> u64 {
        let seq = *self.next_event_seq;
        *self.next_event_seq = self.next_event_seq.wrapping_add(1);
        seq
    }

    /// Pushes an authoritative event with a freshly allocated sequence number.
    pub fn emit_event(
        &mut self,
        phase: TickPhase,
        source_entity: Option<aetheria_ecs::EntityId>,
        target_entity: Option<aetheria_ecs::EntityId>,
        kind: impl Into<String>,
        payload_json: impl Into<String>,
    ) {
        let seq = self.alloc_event_seq();
        self.events.push(SimEvent {
            phase,
            source_entity,
            target_entity,
            kind: kind.into(),
            seq,
            payload_json: payload_json.into(),
        });
    }

    /// Pushes a downstream [`PresentationCue`] (never included in `BLAKE3` state hashes).
    pub fn emit_cue(&mut self, cue: PresentationCue) {
        self.presentation_cues.push(cue);
    }
}

/// Extension seam allowing `aetheria-blueprint` and `aetheria-verify` to attach
/// gameplay logic and invariant checks to the 7-phase tick pipeline without circular deps.
pub trait SimHooks {
    /// Phase 1 (`InputIngest`): inspect or react to sorted quantized input frames.
    fn on_input_ingest(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 2 (`ScriptPreStep`): execute Tier-1 Behavior IR / Tier-2 scripts.
    fn on_script_pre_step(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 3 (`GameplayIntent`): apply movement, dash, attacks, cooldowns, economy mutations.
    fn on_gameplay_intent(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 4 (`PhysicsStep`, post-step): called immediately after `physics.step()`.
    fn on_after_physics_step(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 5 (`CombatAndState`): resolve damage, status effects, deaths, spawns, loot, rooms.
    fn on_combat_and_state(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 6 (`InvariantCheck`): evaluate active runtime invariants and append violations.
    fn on_invariant_check(&mut self, _ctx: &mut PhaseContext<'_>) {}

    /// Phase 7 (`HashAndCheckpoint`): observe final tick state hash after tick advance.
    fn on_hash_and_checkpoint(&mut self, _ctx: &mut PhaseContext<'_>, _hash: StateHash) {}

    /// Optional hook snapshot serialization for stateful hooks (included in `SimSnapshot`).
    fn snapshot_hooks(&self) -> Option<Vec<u8>> {
        None
    }

    /// Optional hook state restoration invoked during `rewind` / `restore_snapshot`.
    fn restore_hooks(&mut self, _bytes: &[u8]) -> Result<(), SimError> {
        Ok(())
    }
}

/// Default no-op [`SimHooks`] implementation.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopHooks;

impl SimHooks for NoopHooks {}

/// Result of executing a single simulation tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StepReport {
    /// New simulation tick after stepping.
    pub tick: Tick,
    /// Canonical `BLAKE3` state hash after the tick (excludes `presentation_cues`).
    pub hash: StateHash,
    /// Authoritative events sorted by `(phase, source_entity, target_entity, kind, seq)`.
    pub events: Vec<SimEvent>,
    /// Downstream visual/audio cues emitted during this tick.
    pub presentation_cues: Vec<PresentationCue>,
    /// Runtime invariant violations detected during this tick.
    pub violations: Vec<InvariantViolation>,
    /// Number of alive ECS entities after the tick.
    pub entity_count: u32,
}

/// Bounded multi-tick execution request (`Time-as-an-API`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunRequest {
    /// Deterministic world RNG seed.
    pub seed: u64,
    /// Starting tick recorded in the report.
    pub start_tick: Tick,
    /// Number of ticks to advance.
    pub ticks: u64,
    /// Sparse input script driving the run.
    pub inputs: InputScript,
    /// Optional checkpoint stride override (`None` keeps ring buffer's configured stride).
    pub checkpoint_every: Option<u64>,
}

/// Aggregated result of executing [`RunRequest`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunReport {
    /// Starting tick of the run.
    pub start_tick: Tick,
    /// Final tick reached after the run.
    pub end_tick: Tick,
    /// Final canonical `BLAKE3` state hash.
    pub final_hash: StateHash,
    /// Checkpointed `(tick, hash)` pairs recorded during the run (always includes `end_tick`).
    pub tick_hashes: Vec<(Tick, StateHash)>,
    /// Authoritative events emitted across the run.
    pub events: Vec<SimEvent>,
    /// Downstream presentation cues emitted across the run (excluded from `final_hash`).
    pub presentation_cues: Vec<PresentationCue>,
    /// Runtime invariant violations recorded across the run.
    pub violations: Vec<InvariantViolation>,
    /// Number of alive ECS entities at `end_tick`.
    pub entity_count: u32,
}

/// Result of rewinding a [`super::SimWorld`] to an earlier tick.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RewindReport {
    /// Resulting simulation tick (equals requested `target_tick`).
    pub tick: Tick,
    /// Canonical `BLAKE3` state hash at `target_tick`.
    pub hash: StateHash,
    /// Checkpoint tick restored before deterministic replay forward.
    pub restored_from_checkpoint: Tick,
    /// Number of ticks replayed forward from the checkpoint.
    pub replayed_ticks: u64,
}

/// Result of verifying a [`crate::input::ReplayLog`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayVerifyReport {
    /// `true` iff all checkpoints matched (and in strict mode, spec & script hashes also matched).
    pub ok: bool,
    /// Earliest checkpoint tick whose hash differed from expected.
    pub first_mismatch_tick: Option<Tick>,
    /// Expected hex digest at `first_mismatch_tick`.
    pub expected_hash: Option<String>,
    /// Actual hex digest at `first_mismatch_tick`.
    pub actual_hash: Option<String>,
    /// `true` when `replay.spec_hash` differs from the loaded `CompiledProject::spec_hash`.
    pub spec_hash_mismatch: bool,
    /// `true` when `replay.script_hashes` differs from active `ScriptRegistry::script_hashes()`.
    pub script_hash_mismatch: bool,
    /// Number of checkpoints verified before completing or halting on mismatch.
    pub checked_checkpoints: usize,
    /// Runtime invariant violations observed during replay.
    pub violations: Vec<InvariantViolation>,
}

/// Backend-agnostic Time-as-an-API runner trait.
pub trait SimRunner {
    /// Current simulation tick.
    fn tick(&self) -> Tick;
    /// Current canonical `BLAKE3` state hash.
    fn state_hash(&self) -> Result<StateHash, SimError>;
    /// Advances the simulation by one fixed timestep.
    fn step(&mut self, inputs: &[InputFrame]) -> StepReport;
    /// Executes a bounded scenario described by `req`.
    fn run(&mut self, req: &RunRequest) -> RunReport;
    /// Rewinds deterministically to `target_tick` using checkpoint seek + forward replay.
    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError>;
    /// Computes a structural ECS diff between `tick_a` and `tick_b`.
    fn diff(
        &self,
        tick_a: Tick,
        tick_b: Tick,
        mode: DiffMode,
        max_entries: usize,
    ) -> Result<WorldDiff, SimError>;
}
