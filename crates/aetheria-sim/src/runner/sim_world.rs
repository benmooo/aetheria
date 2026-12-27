use std::collections::BTreeMap;

use aetheria_ecs::World;
use aetheria_math::{StateHash, Tick};
use aetheria_physics::{PhysicsBackend, Rapier2dBackend};
use aetheria_script::ScriptRegistry;
use aetheria_spec::CompiledProject;

use crate::error::SimError;
use crate::input::{HoldMode, InputFrame, InputScript, ReplayLog};
use crate::profiler::Profiler;
use crate::snapshot::{SimHashHeader, SimSnapshot, SnapshotRingBuffer, compute_sim_hash};

use super::traits::{NoopHooks, ReplayVerifyReport, SimHooks, SimRunner};

/// Full session-level backup of [`SimWorld`] including checkpoints and recorded input buffers.
#[derive(Clone, Debug)]
pub struct SimWorldBackup {
    snapshot: SimSnapshot,
    ring_buffer: SnapshotRingBuffer,
    recorded_inputs: BTreeMap<Tick, Vec<InputFrame>>,
    input_script: InputScript,
}

/// Authoritative deterministic simulation container.
pub struct SimWorld {
    pub(super) world: World,
    pub(super) physics: Rapier2dBackend,
    pub(super) project: CompiledProject,
    pub(super) scripts: ScriptRegistry,
    pub(super) ring_buffer: SnapshotRingBuffer,
    pub(super) input_script: InputScript,
    pub(super) recorded_inputs: BTreeMap<Tick, Vec<InputFrame>>,
    pub(super) hooks: Box<dyn SimHooks>,
    pub(super) last_inputs: Vec<InputFrame>,
    pub(super) next_event_seq: u64,
    pub(super) last_hash: StateHash,
    pub(super) profiler: Option<Profiler>,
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
            profiler: None,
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

    /// Replaces the active [`CompiledProject`] (invoked only on explicit `spec.reload`).
    pub fn set_project(&mut self, project: CompiledProject) {
        self.project = project;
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

    /// Installs an opt-in [`Profiler`] (excluded from snapshots and `BLAKE3` state hashes).
    #[must_use]
    pub fn with_profiler(mut self, profiler: Profiler) -> Self {
        self.profiler = Some(profiler);
        self
    }

    /// Attaches or replaces the opt-in [`Profiler`].
    pub fn enable_profiler(&mut self, profiler: Profiler) {
        self.profiler = Some(profiler);
    }

    /// Detaches and returns the active [`Profiler`], restoring zero-overhead disabled mode.
    pub fn disable_profiler(&mut self) -> Option<Profiler> {
        self.profiler.take()
    }

    /// Returns a shared reference to the attached [`Profiler`], if any.
    #[inline]
    #[must_use]
    pub const fn profiler(&self) -> Option<&Profiler> {
        self.profiler.as_ref()
    }

    /// Returns a mutable reference to the attached [`Profiler`], if any.
    #[inline]
    pub fn profiler_mut(&mut self) -> Option<&mut Profiler> {
        self.profiler.as_mut()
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

    /// Captures a full session-level backup of the simulation world, checkpoints, and input buffers.
    pub fn capture_backup(&self) -> Result<SimWorldBackup, SimError> {
        Ok(SimWorldBackup {
            snapshot: self.capture_snapshot()?,
            ring_buffer: self.ring_buffer.clone(),
            recorded_inputs: self.recorded_inputs.clone(),
            input_script: self.input_script.clone(),
        })
    }

    /// Restores the simulation world, checkpoints, and input buffers from a [`SimWorldBackup`].
    pub fn restore_backup(&mut self, backup: &SimWorldBackup) -> Result<(), SimError> {
        self.restore_snapshot(&backup.snapshot)?;
        self.ring_buffer = backup.ring_buffer.clone();
        self.recorded_inputs = backup.recorded_inputs.clone();
        self.input_script = backup.input_script.clone();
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
}
