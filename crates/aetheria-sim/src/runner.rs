//! Fixed-timestep `SimWorld`, `SimHooks` seam, `SimRunner` trait, rewind, diff, and replay verify.

use std::collections::BTreeMap;

use aetheria_ecs::{CommandBuffer, DiffMode, World, WorldDiff, diff_snapshots};
use aetheria_math::{StateHash, Tick};
use aetheria_physics::{PhysicsBackend, Rapier2dBackend};
use aetheria_script::ScriptRegistry;
use aetheria_spec::CompiledProject;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SimError;
use crate::events::{InvariantViolation, PresentationCue, SimEvent, TickPhase};
use crate::input::{HoldMode, InputFrame, InputScript, ReplayLog};
use crate::snapshot::{SimHashHeader, SimSnapshot, SnapshotRingBuffer, compute_sim_hash};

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

/// Result of rewinding a [`SimWorld`] to an earlier tick.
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

/// Result of verifying a [`ReplayLog`].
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

/// Authoritative deterministic simulation container.
pub struct SimWorld {
    world: World,
    physics: Rapier2dBackend,
    project: CompiledProject,
    scripts: ScriptRegistry,
    ring_buffer: SnapshotRingBuffer,
    input_script: InputScript,
    recorded_inputs: BTreeMap<Tick, Vec<InputFrame>>,
    hooks: Box<dyn SimHooks>,
    last_inputs: Vec<InputFrame>,
    next_event_seq: u64,
    last_hash: StateHash,
}

impl SimWorld {
    /// Creates a new [`SimWorld`] with [`NoopHooks`] and captures tick-0 checkpoint.
    #[must_use]
    pub fn new(
        project: CompiledProject,
        world: World,
        physics: Rapier2dBackend,
        scripts: ScriptRegistry,
        checkpoint_every: u64,
        max_retained: usize,
    ) -> Self {
        let mut sim = Self {
            world,
            physics,
            project,
            scripts,
            ring_buffer: SnapshotRingBuffer::new(checkpoint_every, max_retained),
            input_script: InputScript::with_hold_mode(HoldMode::HoldLast),
            recorded_inputs: BTreeMap::new(),
            hooks: Box::new(NoopHooks),
            last_inputs: Vec::new(),
            next_event_seq: 0,
            last_hash: StateHash::ZERO,
        };
        if let Ok(snap) = sim.capture_snapshot() {
            sim.last_hash = snap.hash;
            sim.ring_buffer.push(snap);
        }
        sim
    }

    /// Installs custom [`SimHooks`] and refreshes the tick-0 snapshot hash.
    #[must_use]
    pub fn with_hooks(mut self, hooks: Box<dyn SimHooks>) -> Self {
        self.hooks = hooks;
        self.refresh_initial_checkpoint();
        self
    }

    /// Replaces the installed [`SimHooks`] instance.
    pub fn set_hooks(&mut self, hooks: Box<dyn SimHooks>) {
        self.hooks = hooks;
    }

    /// Returns a shared reference to the ECS [`World`].
    #[must_use]
    pub const fn world(&self) -> &World {
        &self.world
    }

    /// Returns a mutable reference to the ECS [`World`].
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Returns a shared reference to the [`Rapier2dBackend`].
    #[must_use]
    pub const fn physics(&self) -> &Rapier2dBackend {
        &self.physics
    }

    /// Returns a mutable reference to the [`Rapier2dBackend`].
    pub fn physics_mut(&mut self) -> &mut Rapier2dBackend {
        &mut self.physics
    }

    /// Returns a shared reference to the [`CompiledProject`].
    #[must_use]
    pub const fn project(&self) -> &CompiledProject {
        &self.project
    }

    /// Returns a shared reference to the [`ScriptRegistry`].
    #[must_use]
    pub const fn scripts(&self) -> &ScriptRegistry {
        &self.scripts
    }

    /// Returns a mutable reference to the [`ScriptRegistry`].
    pub fn scripts_mut(&mut self) -> &mut ScriptRegistry {
        &mut self.scripts
    }

    /// Returns a shared reference to the [`SnapshotRingBuffer`].
    #[must_use]
    pub const fn ring_buffer(&self) -> &SnapshotRingBuffer {
        &self.ring_buffer
    }

    /// Returns the active [`InputScript`].
    #[must_use]
    pub const fn input_script(&self) -> &InputScript {
        &self.input_script
    }

    /// Replaces the active [`InputScript`].
    pub fn set_input_script(&mut self, script: InputScript) {
        self.input_script = script;
    }

    /// Returns a retained checkpoint snapshot at `tick`, if present.
    #[must_use]
    pub fn snapshot_at(&self, tick: Tick) -> Option<&SimSnapshot> {
        self.ring_buffer.get(tick)
    }

    /// Returns the cached hash computed at the end of the most recent step or restore.
    #[inline]
    pub const fn last_hash(&self) -> StateHash {
        self.last_hash
    }

    /// Returns active [`SimHooks`] reference.
    #[must_use]
    pub fn hooks(&self) -> &dyn SimHooks {
        self.hooks.as_ref()
    }

    /// Returns mutable [`SimHooks`] reference.
    pub fn hooks_mut(&mut self) -> &mut dyn SimHooks {
        self.hooks.as_mut()
    }

    /// Refreshes the retained checkpoint at the current tick (useful after initial world setup).
    pub fn refresh_initial_checkpoint(&mut self) {
        if let Ok(snap) = self.capture_snapshot() {
            self.last_hash = snap.hash;
            self.ring_buffer.push(snap);
        }
    }

    /// Captures a complete [`SimSnapshot`] of the current authoritative state.
    pub fn capture_snapshot(&self) -> Result<SimSnapshot, SimError> {
        let ecs_snapshot_bytes = self.world.snapshot_bytes()?;
        let physics_snapshot_bytes = self.physics.snapshot_bytes()?;
        let hooks_state_bytes = self.hooks.snapshot_hooks();
        let tick = self.world.tick();
        let world_seed = self.world.world_seed();
        let tick_hz = self.world.tick_hz();
        let hash = compute_sim_hash(
            SimHashHeader {
                tick,
                world_seed,
                tick_hz,
                next_event_seq: self.next_event_seq,
            },
            &ecs_snapshot_bytes,
            &physics_snapshot_bytes,
            hooks_state_bytes.as_deref(),
            &self.last_inputs,
        );
        Ok(SimSnapshot {
            tick,
            world_seed,
            tick_hz,
            next_event_seq: self.next_event_seq,
            ecs_snapshot_bytes,
            physics_snapshot_bytes,
            hooks_state_bytes,
            last_inputs: self.last_inputs.clone(),
            hash,
        })
    }

    /// Restores the complete simulation state from a previously captured [`SimSnapshot`].
    pub fn restore_snapshot(&mut self, snapshot: &SimSnapshot) -> Result<(), SimError> {
        self.world.restore_bytes(&snapshot.ecs_snapshot_bytes)?;
        self.physics
            .restore_bytes(&snapshot.physics_snapshot_bytes)?;
        if let Some(bytes) = &snapshot.hooks_state_bytes {
            self.hooks.restore_hooks(bytes)?;
        }
        self.next_event_seq = snapshot.next_event_seq;
        self.last_inputs = snapshot.last_inputs.clone();
        self.last_hash = snapshot.hash;
        Ok(())
    }

    /// Verifies a [`ReplayLog`] by replaying from the current initial state and comparing
    /// every expected checkpoint hash (plus spec and script hashes).
    pub fn verify_replay(&mut self, replay: &ReplayLog, strict: bool) -> ReplayVerifyReport {
        let spec_hash_mismatch =
            !replay.spec_hash.is_empty() && replay.spec_hash != self.project.spec_hash.to_hex();
        let active_scripts: BTreeMap<String, String> = self
            .scripts
            .script_hashes()
            .into_iter()
            .map(|(k, v)| (k, v.to_hex()))
            .collect();
        let script_hash_mismatch =
            !replay.script_hashes.is_empty() && replay.script_hashes != active_scripts;

        let script = replay.to_input_script();
        let mut expected_by_tick: BTreeMap<Tick, &str> = BTreeMap::new();
        for cp in &replay.expected_checkpoints {
            expected_by_tick.insert(Tick::new(cp.tick), cp.hash.as_str());
        }

        let mut violations = Vec::new();
        let mut checked_checkpoints = 0usize;
        let mut first_mismatch_tick = None;
        let mut expected_hash = None;
        let mut actual_hash = None;

        // Check tick 0 if listed.
        if let Some(exp) = expected_by_tick.get(&self.world.tick()) {
            checked_checkpoints += 1;
            let actual = self.state_hash().unwrap_or(self.last_hash).to_hex();
            if actual != *exp {
                first_mismatch_tick = Some(self.world.tick());
                expected_hash = Some((*exp).to_string());
                actual_hash = Some(actual);
            }
        }

        if first_mismatch_tick.is_none() {
            for offset in 0..replay.total_ticks {
                let tick = self.world.tick();
                let frames = script.frames_at(tick);
                let report = self.step(&frames);
                violations.extend(report.violations);

                if let Some(exp) = expected_by_tick.get(&report.tick) {
                    checked_checkpoints += 1;
                    let actual = report.hash.to_hex();
                    if actual != *exp {
                        first_mismatch_tick = Some(report.tick);
                        expected_hash = Some((*exp).to_string());
                        actual_hash = Some(actual);
                        break;
                    }
                }
                let _ = offset;
            }
        }

        let hash_ok = first_mismatch_tick.is_none();
        let ok = if strict {
            hash_ok && !spec_hash_mismatch && !script_hash_mismatch
        } else {
            hash_ok
        };

        ReplayVerifyReport {
            ok,
            first_mismatch_tick,
            expected_hash,
            actual_hash,
            spec_hash_mismatch,
            script_hash_mismatch,
            checked_checkpoints,
            violations,
        }
    }

    fn execute_step(&mut self, inputs: &[InputFrame], record_input: bool) -> StepReport {
        let step_tick = self.world.tick();
        let mut normalized_inputs: Vec<InputFrame> =
            inputs.iter().copied().map(InputFrame::clamped).collect();
        normalized_inputs.sort_by_key(|f| f.player_id);
        normalized_inputs.dedup_by_key(|f| f.player_id);

        if record_input {
            self.recorded_inputs
                .insert(step_tick, normalized_inputs.clone());
        }
        self.last_inputs = normalized_inputs.clone();

        let mut events = Vec::new();
        let mut presentation_cues = Vec::new();
        let mut violations = Vec::new();
        let mut commands = CommandBuffer::new();
        let world_seed = self.world.world_seed();

        {
            let mut ctx = PhaseContext {
                tick: step_tick,
                world_seed,
                world: &mut self.world,
                physics: &mut self.physics,
                project: &self.project,
                scripts: &mut self.scripts,
                commands: &mut commands,
                inputs: &normalized_inputs,
                events: &mut events,
                presentation_cues: &mut presentation_cues,
                violations: &mut violations,
                next_event_seq: &mut self.next_event_seq,
            };

            // Phase 1: InputIngest
            self.hooks.on_input_ingest(&mut ctx);
            // Phase 2: ScriptPreStep
            self.hooks.on_script_pre_step(&mut ctx);
            // Phase 3: GameplayIntent
            self.hooks.on_gameplay_intent(&mut ctx);
            // Phase 4: PhysicsStep
            ctx.physics.step();
            self.hooks.on_after_physics_step(&mut ctx);
            // Phase 5: CombatAndState
            self.hooks.on_combat_and_state(&mut ctx);
            if let Err(err) = ctx.world.flush_commands(ctx.commands) {
                ctx.violations.push(InvariantViolation {
                    rule_id: "command_buffer_flush".to_string(),
                    severity: crate::events::Severity::Fatal,
                    tick: step_tick,
                    phase: TickPhase::CombatAndState,
                    entities: Vec::new(),
                    detail: err.to_string(),
                });
            }
            // Phase 6: InvariantCheck
            self.hooks.on_invariant_check(&mut ctx);
        }

        // Canonical event sorting before finalizing the tick report.
        events.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

        // Phase 7: HashAndCheckpoint
        let next_tick = step_tick.next();
        self.world.set_tick(next_tick);
        self.world.set_event_cursor(self.next_event_seq);

        let snap = self.capture_snapshot().ok();
        let hash = snap.as_ref().map_or(self.last_hash, |s| s.hash);
        self.last_hash = hash;

        {
            let mut ctx = PhaseContext {
                tick: next_tick,
                world_seed,
                world: &mut self.world,
                physics: &mut self.physics,
                project: &self.project,
                scripts: &mut self.scripts,
                commands: &mut commands,
                inputs: &normalized_inputs,
                events: &mut events,
                presentation_cues: &mut presentation_cues,
                violations: &mut violations,
                next_event_seq: &mut self.next_event_seq,
            };
            self.hooks.on_hash_and_checkpoint(&mut ctx, hash);
        }

        if let Some(snapshot) = snap
            && self.ring_buffer.should_checkpoint(next_tick)
        {
            self.ring_buffer.push(snapshot);
        }

        StepReport {
            tick: next_tick,
            hash,
            events,
            presentation_cues,
            violations,
            entity_count: self.world.entity_count(),
        }
    }

    fn snapshot_for_diff(&self, tick: Tick) -> Result<SimSnapshot, SimError> {
        if let Some(snap) = self.ring_buffer.get(tick) {
            return Ok(snap.clone());
        }
        if tick == self.world.tick() {
            return self.capture_snapshot();
        }
        if let Some(oldest) = self.ring_buffer.oldest_tick()
            && tick < oldest
        {
            return Err(SimError::CheckpointEvicted {
                target: tick,
                oldest: Some(oldest),
            });
        }
        Err(SimError::CheckpointNotFound(tick))
    }
}

impl SimRunner for SimWorld {
    #[inline]
    fn tick(&self) -> Tick {
        self.world.tick()
    }

    fn state_hash(&self) -> Result<StateHash, SimError> {
        Ok(self.capture_snapshot()?.hash)
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        self.execute_step(inputs, true)
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        if let Some(stride) = req.checkpoint_every {
            self.ring_buffer.set_checkpoint_every(stride);
        }
        self.input_script = req.inputs.clone();

        let start_tick = self.world.tick();
        let mut tick_hashes = Vec::new();
        let mut all_events = Vec::new();
        let mut all_cues = Vec::new();
        let mut all_violations = Vec::new();

        for _ in 0..req.ticks {
            let cur = self.world.tick();
            let frames = req.inputs.frames_at(cur);
            let report = self.execute_step(&frames, true);
            if self.ring_buffer.should_checkpoint(report.tick) {
                tick_hashes.push((report.tick, report.hash));
            }
            all_events.extend(report.events);
            all_cues.extend(report.presentation_cues);
            all_violations.extend(report.violations);
        }

        let end_tick = self.world.tick();
        let final_hash = self.last_hash;
        if tick_hashes.last().map(|(t, _)| *t) != Some(end_tick) {
            tick_hashes.push((end_tick, final_hash));
        }

        // Ensure endpoint snapshot is retained in ring buffer.
        if let Ok(snap) = self.capture_snapshot() {
            self.ring_buffer.push(snap);
        }

        RunReport {
            start_tick,
            end_tick,
            final_hash,
            tick_hashes,
            events: all_events,
            presentation_cues: all_cues,
            violations: all_violations,
            entity_count: self.world.entity_count(),
        }
    }

    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError> {
        let current = self.world.tick();
        if target_tick > current {
            return Err(SimError::CannotRewindForward {
                current,
                target: target_tick,
            });
        }
        let checkpoint = self.ring_buffer.nearest_at_or_before(target_tick)?.clone();
        let restored_from_checkpoint = checkpoint.tick;
        self.restore_snapshot(&checkpoint)?;

        let mut replayed_ticks = 0u64;
        while self.world.tick() < target_tick {
            let t = self.world.tick();
            let frames = self
                .recorded_inputs
                .get(&t)
                .cloned()
                .unwrap_or_else(|| self.input_script.frames_at(t));
            self.execute_step(&frames, false);
            replayed_ticks += 1;
        }

        // Drop stale future checkpoints so subsequent runs branch cleanly from target_tick.
        self.ring_buffer.truncate_after(target_tick);
        self.recorded_inputs.retain(|&t, _| t < target_tick);

        Ok(RewindReport {
            tick: self.world.tick(),
            hash: self.last_hash,
            restored_from_checkpoint,
            replayed_ticks,
        })
    }

    fn diff(
        &self,
        tick_a: Tick,
        tick_b: Tick,
        mode: DiffMode,
        max_entries: usize,
    ) -> Result<WorldDiff, SimError> {
        let snap_a = self.snapshot_for_diff(tick_a)?;
        let snap_b = self.snapshot_for_diff(tick_b)?;
        let ecs_a = snap_a.decode_ecs_snapshot()?;
        let ecs_b = snap_b.decode_ecs_snapshot()?;
        diff_snapshots(
            self.world.registry(),
            &ecs_a,
            &ecs_b,
            mode,
            Some(max_entries),
        )
        .map_err(SimError::from)
    }
}
