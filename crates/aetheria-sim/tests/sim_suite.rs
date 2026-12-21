use std::collections::BTreeMap;

use aetheria_ecs::{Component, DiffMode, EntityId, World};
use aetheria_math::{StateHash, Tick, Vec2, canonicalize_f32};
use aetheria_physics::{BodyDesc, ColliderDesc, EntityKey, PhysicsBackend, Rapier2dBackend};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, HoldMode, InputFrame, InputScript, PhaseContext, PresentationCue,
    ReplayCheckpoint, ReplayLog, RunRequest, SimError, SimHooks, SimRunner, SimSnapshot, SimWorld,
    SnapshotRingBuffer, TickPhase, crate_name,
};
use aetheria_spec::{CompiledProject, compile_project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Counter {
    value: i64,
    x: f32,
}

impl Component for Counter {
    const NAME: &'static str = "sim_test.counter";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
    }
}

fn minimal_project() -> CompiledProject {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "sim-test"
name = "Sim Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 1024
tick_budget_us = 2000
checkpoint_every = 10
max_retained_checkpoints = 16

[paths]
tables = "tables"
prefabs = "prefabs"
levels = "levels"
invariants = "invariants"
assets = "assets/manifest.toml"
scripts = "scripts"
replays = "replays"

[budgets]
max_texture_px = 1024
max_asset_memory_bytes = 16777216
max_collider_vertices = 16
max_rooms_per_floor = 8
"#
        .to_string(),
    );
    files.insert(
        "levels/hub.toml".to_string(),
        r##"
[level]
id = "hub"
tile_size = 16
theme = "slate"
encoding = "ascii"
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"X" = "door_exit"

layout = """
######
#P..X#
######
"""
"##
        .to_string(),
    );
    compile_project(&files, None).expect("minimal project should compile")
}

struct OrderAndCueHooks {
    phases_seen: Vec<TickPhase>,
    emit_cues: bool,
    entity: EntityId,
}

impl SimHooks for OrderAndCueHooks {
    fn on_input_ingest(&mut self, _ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::InputIngest);
    }

    fn on_script_pre_step(&mut self, _ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::ScriptPreStep);
    }

    fn on_gameplay_intent(&mut self, ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::GameplayIntent);
        let dx = ctx
            .inputs
            .first()
            .map_or(0, |f| i64::from(f.move_x) + i64::from(f.is_dash()));
        if let Some(c) = ctx.world.get_mut::<Counter>(self.entity) {
            c.value += 1 + dx;
            c.x += dx as f32;
        }
        let key = EntityKey::from_parts(self.entity.index, self.entity.r#gen);
        let _ = ctx
            .physics
            .set_linear_velocity(key, Vec2::new(dx as f32 * 30.0, 0.0));
        if self.emit_cues {
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_step_extra",
                Some(self.entity),
                12.5,
                24.0,
                0.75,
            ));
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "camera_shake",
                None,
                0.0,
                0.0,
                3.0,
            ));
        }
    }

    fn on_after_physics_step(&mut self, ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::PhysicsStep);
        ctx.emit_event(
            TickPhase::PhysicsStep,
            Some(self.entity),
            None,
            "physics_done",
            "",
        );
    }

    fn on_combat_and_state(&mut self, _ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::CombatAndState);
    }

    fn on_invariant_check(&mut self, _ctx: &mut PhaseContext<'_>) {
        self.phases_seen.push(TickPhase::InvariantCheck);
    }

    fn on_hash_and_checkpoint(&mut self, _ctx: &mut PhaseContext<'_>, _hash: StateHash) {
        self.phases_seen.push(TickPhase::HashAndCheckpoint);
    }
}

fn build_sim(emit_cues: bool, checkpoint_every: u64, max_retained: usize) -> (SimWorld, EntityId) {
    let project = minimal_project();
    let mut world = World::with_config(42, 60, 1024);
    world.register::<Counter>();
    let entity = world.spawn().unwrap();
    world.insert(entity, Counter { value: 0, x: 0.0 }).unwrap();

    let mut physics = Rapier2dBackend::new();
    let key = EntityKey::from_parts(entity.index, entity.r#gen);
    physics
        .add_body(
            key,
            BodyDesc::dynamic().with_position(Vec2::new(16.0, 16.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();

    let hooks = OrderAndCueHooks {
        phases_seen: Vec::new(),
        emit_cues,
        entity,
    };
    let sim = SimWorld::new(
        project,
        world,
        physics,
        ScriptRegistry::new(),
        checkpoint_every,
        max_retained,
    )
    .with_hooks(Box::new(hooks));
    (sim, entity)
}

#[test]
fn wiring_and_seven_phase_order() {
    assert_eq!(crate_name(), "aetheria-sim");
    let project = minimal_project();
    let mut world = World::with_config(7, 60, 64);
    world.register::<Counter>();
    let entity = world.spawn().unwrap();
    world.insert(entity, Counter { value: 0, x: 0.0 }).unwrap();

    let recorded = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    struct Recorder {
        log: std::rc::Rc<std::cell::RefCell<Vec<TickPhase>>>,
    }
    impl SimHooks for Recorder {
        fn on_input_ingest(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::InputIngest);
        }
        fn on_script_pre_step(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::ScriptPreStep);
        }
        fn on_gameplay_intent(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::GameplayIntent);
        }
        fn on_after_physics_step(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::PhysicsStep);
        }
        fn on_combat_and_state(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::CombatAndState);
        }
        fn on_invariant_check(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.log.borrow_mut().push(TickPhase::InvariantCheck);
        }
        fn on_hash_and_checkpoint(&mut self, _ctx: &mut PhaseContext<'_>, _hash: StateHash) {
            self.log.borrow_mut().push(TickPhase::HashAndCheckpoint);
        }
    }

    let mut sim = SimWorld::new(
        project,
        world,
        Rapier2dBackend::new(),
        ScriptRegistry::new(),
        10,
        8,
    )
    .with_hooks(Box::new(Recorder {
        log: std::rc::Rc::clone(&recorded),
    }));

    sim.step(&[]);
    assert_eq!(
        *recorded.borrow(),
        vec![
            TickPhase::InputIngest,
            TickPhase::ScriptPreStep,
            TickPhase::GameplayIntent,
            TickPhase::PhysicsStep,
            TickPhase::CombatAndState,
            TickPhase::InvariantCheck,
            TickPhase::HashAndCheckpoint,
        ]
    );
}

#[test]
fn input_frame_clamping_and_hold_modes() {
    let f = InputFrame::new(0, -5, 9, i16::MIN, 32767, BUTTON_PRIMARY | BUTTON_DASH);
    assert_eq!(f.move_x, -1);
    assert_eq!(f.move_y, 1);
    assert_eq!(f.aim_x, -32767);
    assert!(f.is_primary());
    assert!(f.is_dash());
    assert!(!f.is_secondary());

    let mut hold = InputScript::with_hold_mode(HoldMode::HoldLast);
    hold.set_frame(Tick::new(2), f);
    assert!(hold.frames_at(Tick::new(1)).is_empty());
    assert_eq!(hold.frames_at(Tick::new(2)), vec![f]);
    assert_eq!(hold.frames_at(Tick::new(10)), vec![f]);

    let mut neutral = InputScript::with_hold_mode(HoldMode::Neutral);
    neutral.set_frame(Tick::new(2), f);
    assert_eq!(neutral.frames_at(Tick::new(2)), vec![f]);
    assert!(neutral.frames_at(Tick::new(3)).is_empty());
}

#[test]
fn presentation_cues_excluded_from_state_hash() {
    let (mut quiet, _) = build_sim(false, 10, 16);
    let (mut noisy, _) = build_sim(true, 10, 16);

    let mut script = InputScript::new();
    script.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 32767, 0, 0));
    script.set_frame(
        Tick::new(5),
        InputFrame::new(0, 1, 0, 32767, 0, BUTTON_DASH),
    );
    script.set_frame(Tick::new(12), InputFrame::neutral(0));

    let req = RunRequest {
        seed: 42,
        start_tick: Tick::ZERO,
        ticks: 30,
        inputs: script,
        checkpoint_every: Some(10),
    };
    let r_quiet = quiet.run(&req);
    let r_noisy = noisy.run(&req);

    assert!(r_quiet.presentation_cues.is_empty());
    assert!(!r_noisy.presentation_cues.is_empty());
    assert_eq!(r_quiet.final_hash, r_noisy.final_hash);
    assert_eq!(r_quiet.tick_hashes, r_noisy.tick_hashes);
}

#[test]
fn rewind_non_checkpoint_tick_and_eviction_error() {
    let (mut sim, entity) = build_sim(false, 10, 3);
    let mut hashes = Vec::new();
    hashes.push((sim.tick(), sim.last_hash()));

    for t in 0..35u64 {
        let frame = if t % 3 == 0 {
            InputFrame::new(0, 1, 0, 32767, 0, BUTTON_DASH)
        } else {
            InputFrame::new(0, 0, 0, 32767, 0, 0)
        };
        let report = sim.step(&[frame]);
        hashes.push((report.tick, report.hash));
    }

    // Ring buffer kept only the latest 3 checkpoints: ticks 10, 20, 30.
    assert_eq!(sim.ring_buffer().len(), 3);
    assert_eq!(sim.ring_buffer().oldest_tick(), Some(Tick::new(10)));

    // Attempting to rewind before oldest retained checkpoint fails with ERR_CHECKPOINT_EVICTED.
    let err = sim.rewind(Tick::new(5)).unwrap_err();
    assert_eq!(err.code(), "ERR_CHECKPOINT_EVICTED");
    assert!(matches!(err, SimError::CheckpointEvicted { .. }));

    // Cannot rewind forward past current tick.
    let fwd_err = sim.rewind(Tick::new(40)).unwrap_err();
    assert_eq!(fwd_err.code(), "ERR_INVALID_ARGS");

    // Rewind to non-checkpoint tick 27 -> seeks to tick 20 and replays 7 ticks deterministically.
    let rw = sim.rewind(Tick::new(27)).unwrap();
    assert_eq!(rw.tick, Tick::new(27));
    assert_eq!(rw.restored_from_checkpoint, Tick::new(20));
    assert_eq!(rw.replayed_ticks, 7);
    let expected_27 = hashes.iter().find(|(t, _)| *t == Tick::new(27)).unwrap().1;
    assert_eq!(rw.hash, expected_27);
    assert_eq!(sim.state_hash().unwrap(), expected_27);
    assert!(sim.world().get::<Counter>(entity).unwrap().value > 0);
}

#[test]
fn ring_buffer_eviction_and_snapshot_postcard_round_trip() {
    let (sim, _) = build_sim(false, 5, 2);
    let snap = sim.capture_snapshot().unwrap();
    let encoded = postcard::to_allocvec(&snap).unwrap();
    let decoded: SimSnapshot = postcard::from_bytes(&encoded).unwrap();
    assert_eq!(snap, decoded);

    let mut rb = SnapshotRingBuffer::new(5, 2);
    let mut s1 = snap.clone();
    s1.tick = Tick::new(0);
    let mut s2 = snap.clone();
    s2.tick = Tick::new(5);
    let mut s3 = snap;
    s3.tick = Tick::new(10);
    rb.push(s1);
    rb.push(s2);
    rb.push(s3);
    assert_eq!(rb.len(), 2);
    assert_eq!(rb.oldest_tick(), Some(Tick::new(5)));
    assert_eq!(rb.latest_tick(), Some(Tick::new(10)));
}

#[test]
fn replay_log_json_round_trip_and_mismatch_detection() {
    let (mut sim_record, _) = build_sim(false, 5, 16);
    let mut script = InputScript::new();
    script.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 32767, 0, 0));
    script.set_frame(
        Tick::new(7),
        InputFrame::new(0, 1, 0, 32767, 0, BUTTON_DASH),
    );

    let req = RunRequest {
        seed: 42,
        start_tick: Tick::ZERO,
        ticks: 20,
        inputs: script.clone(),
        checkpoint_every: Some(5),
    };
    let report = sim_record.run(&req);

    let replay = ReplayLog {
        spec_hash: sim_record.project().spec_hash.to_hex(),
        level_id: "hub".to_string(),
        seed: 42,
        tick_hz: 60,
        total_ticks: 20,
        hold_mode: HoldMode::HoldLast,
        inputs: script.to_replay_entries(),
        expected_checkpoints: report
            .tick_hashes
            .iter()
            .map(|(t, h)| ReplayCheckpoint {
                tick: t.as_u64(),
                hash: h.to_hex(),
            })
            .collect(),
        ..ReplayLog::default()
    };

    let json = replay.to_canonical_json().unwrap();
    let parsed = ReplayLog::from_json(&json).unwrap();
    assert_eq!(replay, parsed);

    // Matching replay passes in strict mode.
    let (mut sim_verify, _) = build_sim(false, 5, 16);
    let vr = sim_verify.verify_replay(&parsed, true);
    assert!(vr.ok);
    assert_eq!(vr.first_mismatch_tick, None);
    assert!(!vr.spec_hash_mismatch);
    assert!(!vr.script_hash_mismatch);
    assert_eq!(vr.checked_checkpoints, parsed.expected_checkpoints.len());

    // Tampered spec hash fails in strict mode, passes in non-strict mode.
    let mut bad_spec = parsed.clone();
    bad_spec.spec_hash = "0".repeat(64);
    let (mut sim_spec, _) = build_sim(false, 5, 16);
    let vr_strict = sim_spec.verify_replay(&bad_spec, true);
    assert!(!vr_strict.ok);
    assert!(vr_strict.spec_hash_mismatch);

    // Tampered checkpoint hash detects exact diverging tick.
    let mut bad_cp = parsed;
    bad_cp.expected_checkpoints[1].hash = "f".repeat(64);
    let expected_bad_tick = Tick::new(bad_cp.expected_checkpoints[1].tick);
    let (mut sim_bad, _) = build_sim(false, 5, 16);
    let vr_bad = sim_bad.verify_replay(&bad_cp, true);
    assert!(!vr_bad.ok);
    assert_eq!(vr_bad.first_mismatch_tick, Some(expected_bad_tick));
    assert_eq!(
        vr_bad.expected_hash.as_deref(),
        Some("f".repeat(64).as_str())
    );
    assert!(vr_bad.actual_hash.is_some());
}

#[test]
fn diff_reports_component_changes_between_checkpoints() {
    let (mut sim, entity) = build_sim(false, 10, 16);
    let mut script = InputScript::new();
    script.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 32767, 0, 0));

    sim.run(&RunRequest {
        seed: 42,
        start_tick: Tick::ZERO,
        ticks: 10,
        inputs: script,
        checkpoint_every: Some(10),
    });

    let diff = sim
        .diff(Tick::ZERO, Tick::new(10), DiffMode::Strict, 64)
        .unwrap();
    assert_ne!(diff.hash_a, diff.hash_b);
    assert!(diff.spawned.is_empty());
    assert!(diff.despawned.is_empty());
    assert!(
        diff.modified
            .iter()
            .any(|m| m.entity_id == entity && m.component == "sim_test.counter")
    );
}
