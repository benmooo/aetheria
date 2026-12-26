use std::collections::BTreeMap;

use aetheria_blueprint::{Health, register_blueprint_components};
use aetheria_ecs::World;
use aetheria_math::{StateHash, Tick};
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    InputFrame, InputScript, InvariantViolation, PhaseContext, Severity, SimHooks, SimRunner,
    SimWorld, StepReport, TickPhase,
};
use aetheria_spec::compile_project;
use aetheria_verify::{
    BisectReport, BisectResultKind, VerifyError, bisect_first_hash_divergence,
    bisect_first_violation,
};

struct PoisonDamageHooks {
    extra_damage_from_tick: Option<Tick>,
    extra_damage_bp: i64,
}

impl SimHooks for PoisonDamageHooks {
    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        let mut delta = 1i64;
        if let Some(start) = self.extra_damage_from_tick
            && ctx.tick >= start
        {
            delta += self.extra_damage_bp;
        }
        let entities = ctx.world.alive_entities();
        for eid in entities {
            if let Some(hp) = ctx.world.get_mut::<Health>(eid) {
                hp.hp_bp -= delta;
            }
        }
    }
}

fn minimal_project() -> aetheria_spec::CompiledProject {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "bisect-test"
name = "Bisect Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 128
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
    compile_project(&files, None).expect("minimal project compiles")
}

fn build_test_sim(
    project: &aetheria_spec::CompiledProject,
    initial_hp_bp: i64,
    extra_damage_from_tick: Option<Tick>,
    extra_damage_bp: i64,
) -> Result<SimWorld, VerifyError> {
    let mut world = World::new();
    register_blueprint_components(&mut world);
    let entity = world
        .spawn()
        .map_err(|e| VerifyError::PlaytestFailed(e.to_string()))?;
    world
        .insert(entity, Health::full(initial_hp_bp))
        .map_err(|e| VerifyError::PlaytestFailed(e.to_string()))?;

    let physics = Rapier2dBackend::new();
    let scripts = ScriptRegistry::new();
    let sim = SimWorld::new(project.clone(), world, physics, scripts, 10, 16).with_hooks(Box::new(
        PoisonDamageHooks {
            extra_damage_from_tick,
            extra_damage_bp,
        },
    ));
    Ok(sim)
}

fn check_non_negative_hp(sim: &SimWorld, step: &StepReport) -> Vec<InvariantViolation> {
    let mut out = Vec::new();
    for eid in sim.world().alive_entities() {
        if let Some(hp) = sim.world().get::<Health>(eid)
            && hp.hp_bp < 0
        {
            out.push(InvariantViolation {
                rule_id: "non_negative_hp".to_string(),
                severity: Severity::Error,
                tick: step.tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![eid],
                detail: format!("hp_bp dropped below zero: {}", hp.hp_bp),
            });
        }
    }
    out
}

#[test]
fn bisect_first_violation_pinpoints_tick_37_logarithmically() {
    let project = minimal_project();
    let mut inputs = InputScript::new();
    inputs.set_frame(Tick::ZERO, InputFrame::new(0, 1, 0, 0, 0, 0));

    // Initial HP = 36, -1 per tick -> tick 36 has hp_bp = 0 (good), tick 37 has hp_bp = -1 (bad).
    let report = bisect_first_violation(
        || build_test_sim(&project, 36, None, 0),
        &inputs,
        Tick::ZERO,
        Tick::new(100),
        check_non_negative_hp,
    )
    .expect("bisect succeeds");

    assert_eq!(report.kind, BisectResultKind::FoundViolation);
    assert_eq!(report.first_bad_tick, Some(Tick::new(37)));
    assert_eq!(report.last_good_tick, Some(Tick::new(36)));
    assert!(
        report.probes_executed <= 10,
        "expected <= 10 probes for 100 ticks, got {}",
        report.probes_executed
    );
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].rule_id, "non_negative_hp");
    assert_eq!(report.violations[0].tick, Tick::new(37));
    assert_eq!(report.expected_hash, None);
    assert_eq!(report.actual_hash, None);

    // Verify JSON round-trip of BisectReport.
    let json = serde_json::to_string(&report).expect("serialize BisectReport");
    let decoded: BisectReport = serde_json::from_str(&json).expect("deserialize BisectReport");
    assert_eq!(decoded, report);
}

#[test]
fn bisect_first_violation_clean_and_boundary_cases() {
    let project = minimal_project();
    let inputs = InputScript::new();

    // Clean run over 100 ticks (HP starts at 200, ends at 100).
    let clean = bisect_first_violation(
        || build_test_sim(&project, 200, None, 0),
        &inputs,
        Tick::ZERO,
        Tick::new(100),
        check_non_negative_hp,
    )
    .expect("clean bisect succeeds");

    assert_eq!(clean.kind, BisectResultKind::Clean);
    assert_eq!(clean.first_bad_tick, None);
    assert_eq!(clean.probes_executed, 1);
    assert!(clean.violations.is_empty());

    // Empty interval returns Clean immediately with 0 probes.
    let empty = bisect_first_violation(
        || build_test_sim(&project, 10, None, 0),
        &inputs,
        Tick::new(50),
        Tick::new(50),
        check_non_negative_hp,
    )
    .expect("empty interval succeeds");
    assert_eq!(empty.kind, BisectResultKind::Clean);
    assert_eq!(empty.first_bad_tick, None);
    assert_eq!(empty.probes_executed, 0);
    assert_eq!(empty.ticks_replayed, 0);

    // Earliest possible violation at start_tick + 1 (tick 1).
    let tick_one = bisect_first_violation(
        || build_test_sim(&project, 0, None, 0),
        &inputs,
        Tick::ZERO,
        Tick::new(64),
        check_non_negative_hp,
    )
    .expect("tick 1 bisect succeeds");
    assert_eq!(tick_one.kind, BisectResultKind::FoundViolation);
    assert_eq!(tick_one.first_bad_tick, Some(Tick::new(1)));
    assert_eq!(tick_one.last_good_tick, Some(Tick::ZERO));
}

#[test]
fn bisect_first_hash_divergence_pinpoints_checkpoint_index_6_tick_70() {
    let project = minimal_project();
    let mut inputs = InputScript::new();
    inputs.set_frame(Tick::ZERO, InputFrame::new(0, 1, 0, 32767, 0, 0));

    // Record 10 baseline checkpoint hashes at ticks 10, 20, ..., 100.
    let mut baseline = build_test_sim(&project, 1000, None, 0).expect("baseline sim");
    let mut checkpoints: Vec<(Tick, StateHash)> = Vec::new();
    for cp in 1..=10u64 {
        let target = Tick::new(cp * 10);
        while baseline.tick() < target {
            let cur = baseline.tick();
            let frames = inputs.frames_at(cur);
            baseline.step(&frames);
        }
        checkpoints.push((target, baseline.last_hash()));
    }
    assert_eq!(checkpoints.len(), 10);
    assert_eq!(checkpoints[5].0, Tick::new(60));
    assert_eq!(checkpoints[6].0, Tick::new(70));

    // Clean check against matching simulation.
    let clean = bisect_first_hash_divergence(
        || build_test_sim(&project, 1000, None, 0),
        &inputs,
        &checkpoints,
    )
    .expect("matching checkpoints succeed");
    assert_eq!(clean.kind, BisectResultKind::Clean);
    assert_eq!(clean.first_bad_tick, None);
    assert_eq!(clean.probes_executed, 1);

    // Inject state divergence starting at tick 65 -> checkpoints 10..=60 match,
    // checkpoint index 6 (tick 70) is the earliest divergent checkpoint.
    let diverged = bisect_first_hash_divergence(
        || build_test_sim(&project, 1000, Some(Tick::new(65)), 5),
        &inputs,
        &checkpoints,
    )
    .expect("divergent bisect succeeds");

    assert_eq!(diverged.kind, BisectResultKind::FoundHashDivergence);
    assert_eq!(diverged.first_bad_tick, Some(Tick::new(70)));
    assert_eq!(diverged.last_good_tick, Some(Tick::new(60)));
    assert!(
        diverged.probes_executed <= 6,
        "expected <= 6 probes for 10 checkpoints, got {}",
        diverged.probes_executed
    );
    assert_eq!(diverged.expected_hash, Some(checkpoints[6].1.to_hex()));
    assert!(diverged.actual_hash.is_some());
    assert_ne!(diverged.actual_hash, diverged.expected_hash);

    // Empty checkpoint slice -> Clean with 0 probes.
    let empty_cp =
        bisect_first_hash_divergence(|| build_test_sim(&project, 1000, None, 0), &inputs, &[])
            .expect("empty checkpoints succeed");
    assert_eq!(empty_cp.kind, BisectResultKind::Clean);
    assert_eq!(empty_cp.probes_executed, 0);

    // Unsorted checkpoints -> Err(VerifyError::InvalidArgs).
    let unsorted = vec![checkpoints[1], checkpoints[0]];
    let err = bisect_first_hash_divergence(
        || build_test_sim(&project, 1000, None, 0),
        &inputs,
        &unsorted,
    )
    .expect_err("unsorted checkpoints must fail");
    assert_eq!(err.code(), "ERR_INVALID_ARGS");
}
