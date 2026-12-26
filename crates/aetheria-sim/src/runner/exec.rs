use aetheria_ecs::{CommandBuffer, DiffMode, WorldDiff, diff_snapshots};
use aetheria_math::{StateHash, Tick};
use aetheria_physics::PhysicsBackend;

use crate::error::SimError;
use crate::events::{InvariantViolation, TickPhase};
use crate::input::InputFrame;
use crate::profiler::Profiler;
use crate::snapshot::SimSnapshot;

use super::sim_world::SimWorld;
use super::traits::{PhaseContext, RewindReport, RunReport, RunRequest, SimRunner, StepReport};

impl SimWorld {
    pub(super) fn execute_step(&mut self, inputs: &[InputFrame], record_input: bool) -> StepReport {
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

        let mut prof_opt = if self.profiler.as_ref().is_some_and(Profiler::is_enabled) {
            self.profiler.take()
        } else {
            None
        };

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
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
            self.hooks.on_input_ingest(&mut ctx);
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::InputIngest, step_tick, start, end);
            }
            // Phase 2: ScriptPreStep
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
            self.hooks.on_script_pre_step(&mut ctx);
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::ScriptPreStep, step_tick, start, end);
            }
            // Phase 3: GameplayIntent
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
            self.hooks.on_gameplay_intent(&mut ctx);
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::GameplayIntent, step_tick, start, end);
            }
            // Phase 4: PhysicsStep
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
            ctx.physics.step();
            self.hooks.on_after_physics_step(&mut ctx);
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::PhysicsStep, step_tick, start, end);
            }
            // Phase 5: CombatAndState
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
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
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::CombatAndState, step_tick, start, end);
            }
            // Phase 6: InvariantCheck
            let t0 = prof_opt.as_mut().map(Profiler::now_us);
            self.hooks.on_invariant_check(&mut ctx);
            if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
                let end = p.now_us();
                p.record_sim_phase(TickPhase::InvariantCheck, step_tick, start, end);
            }
        }

        // Canonical event sorting before finalizing the tick report.
        events.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

        // Phase 7: HashAndCheckpoint
        let t0 = prof_opt.as_mut().map(Profiler::now_us);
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
        if let (Some(p), Some(start)) = (prof_opt.as_mut(), t0) {
            let end = p.now_us();
            p.record_sim_phase(TickPhase::HashAndCheckpoint, step_tick, start, end);
        }
        if let Some(p) = prof_opt {
            self.profiler = Some(p);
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

    pub(crate) fn snapshot_for_diff(&self, tick: Tick) -> Result<SimSnapshot, SimError> {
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
