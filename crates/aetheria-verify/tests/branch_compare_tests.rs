use std::collections::BTreeMap;

use aetheria_blueprint::build_blueprint_sim;
use aetheria_ecs::World;
use aetheria_math::Tick;
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_sim::{BUTTON_PRIMARY, InputFrame, PhaseContext, SimHooks, SimWorld, TickPhase};
use aetheria_spec::compile_project;
use aetheria_verify::{ReplayBranchReport, VerifyError, compare_replay_branches};

struct SpawnOnButtonHooks;

impl SimHooks for SpawnOnButtonHooks {
    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        if ctx.inputs.iter().any(|f| f.buttons & BUTTON_PRIMARY != 0) {
            let _ = ctx.world.spawn().expect("spawn test entity");
            ctx.emit_event(TickPhase::CombatAndState, None, None, "branch.spawn", "{}");
        }
    }
}

fn minimal_project() -> aetheria_spec::CompiledProject {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "branch-compare-test"
name = "Branch Compare Test"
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
    compile_project(&files, None).expect("compile minimal project")
}

fn make_test_sim() -> Result<SimWorld, VerifyError> {
    let project = minimal_project();
    let world = World::with_config(0xB2A4_C400, 60, 128);
    let physics = Rapier2dBackend::new();
    let sim = SimWorld::new(project, world, physics, ScriptRegistry::new(), 10, 16)
        .with_hooks(Box::new(SpawnOnButtonHooks));
    Ok(sim)
}

#[test]
fn identical_branches_report_zero_divergence() {
    let inputs = vec![InputFrame::new(0, 0, 0, 0, 0, BUTTON_PRIMARY); 8];
    let report =
        compare_replay_branches(make_test_sim, 5, &inputs, &inputs, 8).expect("compare identical");

    assert_eq!(report.fork_tick, 5);
    assert_eq!(report.end_tick, 13);
    assert_eq!(report.ticks_compared, 8);
    assert!(!report.diverged);
    assert_eq!(report.first_divergence_tick, None);
    assert_eq!(report.baseline_final_hash, report.branch_final_hash);
    assert_eq!(report.baseline_entity_count, 8);
    assert_eq!(report.branch_entity_count, 8);
    assert_eq!(report.entity_count_delta, 0);
    assert_eq!(report.baseline_event_count, 8);
    assert_eq!(report.branch_event_count, 8);
    assert_eq!(report.event_count_delta, 0);
    assert_eq!(report.metric_deltas.get("entity_count_delta"), Some(&0.0));
    assert_eq!(report.metric_deltas.get("event_count_delta"), Some(&0.0));

    let json = serde_json::to_string(&report).expect("serialize report");
    let decoded: ReplayBranchReport = serde_json::from_str(&json).expect("deserialize report");
    assert_eq!(report, decoded);
}

#[test]
fn detects_first_divergence_and_entity_event_deltas() {
    let baseline = vec![InputFrame::new(0, 0, 0, 0, 0, 0); 10];
    let mut branch = baseline.clone();
    // Diverge on offset 3 (tick 7 -> 8).
    branch[3] = InputFrame::new(0, 0, 0, 0, 0, BUTTON_PRIMARY);
    branch[6] = InputFrame::new(0, 0, 0, 0, 0, BUTTON_PRIMARY);
    branch[7] = InputFrame::new(0, 0, 0, 0, 0, BUTTON_PRIMARY);

    let report = compare_replay_branches(make_test_sim, 4, &baseline, &branch, 10)
        .expect("compare divergent");

    assert!(report.diverged);
    assert_eq!(report.fork_tick, 4);
    assert_eq!(report.end_tick, 14);
    assert_eq!(report.ticks_compared, 10);
    assert_eq!(report.first_divergence_tick, Some(8));
    assert_ne!(report.baseline_final_hash, report.branch_final_hash);
    assert_eq!(report.baseline_entity_count, 0);
    assert_eq!(report.branch_entity_count, 3);
    assert_eq!(report.entity_count_delta, 3);
    assert_eq!(report.baseline_event_count, 0);
    assert_eq!(report.branch_event_count, 3);
    assert_eq!(report.event_count_delta, 3);
    assert_eq!(report.metric_deltas.get("entity_count_delta"), Some(&3.0));
    assert_eq!(report.metric_deltas.get("event_count_delta"), Some(&3.0));
}

#[test]
fn works_with_real_blueprint_sim_and_validates_fork_tick() {
    let make_bp = || {
        build_blueprint_sim("floor_01_benchmark", 0xAE74_E21A_0000_0001, 20, 8)
            .map_err(|e| VerifyError::PlaytestFailed(e.to_string()))
    };
    let baseline = vec![InputFrame::new(0, 1, 0, 32767, 0, 0); 15];
    let branch = vec![InputFrame::new(0, -1, 0, -32767, 0, BUTTON_PRIMARY); 15];

    let report = compare_replay_branches(make_bp, 2, &baseline, &branch, 15).expect("blueprint");
    assert!(report.diverged);
    assert_eq!(report.first_divergence_tick, Some(3));
    assert_eq!(report.ticks_compared, 15);
    assert!(report.end_tick == Tick::new(17).as_u64());

    // Fork tick before initial tick must return Err.
    let err = compare_replay_branches(
        || {
            let mut s = make_test_sim()?;
            for _ in 0..5 {
                let _ = aetheria_sim::SimRunner::step(&mut s, &[]);
            }
            Ok(s)
        },
        2,
        &[],
        &[],
        4,
    )
    .expect_err("fork before initial tick");
    assert_eq!(err.code(), "ERR_INVALID_ARGS");
}
