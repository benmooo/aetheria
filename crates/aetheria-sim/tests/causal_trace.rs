use std::collections::BTreeMap;

use aetheria_ecs::{Component, EntityId, World};
use aetheria_math::{Tick, Vec2, canonicalize_f32};
use aetheria_physics::{BodyDesc, ColliderDesc, EntityKey, PhysicsBackend, Rapier2dBackend};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    CausalTrace, CausalTraceConfig, InputFrame, InvariantViolation, PhaseContext, RunRequest,
    Severity, SimError, SimHooks, SimRunner, SimWorld, TickPhase, TickTraceReport,
};
use aetheria_spec::{CompiledProject, compile_project};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp: i32,
    max_hp: i32,
}

impl Component for Health {
    const NAME: &'static str = "trace_test.health";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Position {
    x: f32,
    y: f32,
}

impl Component for Position {
    const NAME: &'static str = "trace_test.position";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
    }
}

fn test_project() -> CompiledProject {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "trace-test"
name = "Trace Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 256
tick_budget_us = 2000
checkpoint_every = 2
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
    compile_project(&files, None).expect("test project compiles")
}

struct TraceTestHooks {
    actor: EntityId,
    target: EntityId,
    spawn_on_first_tick: bool,
    emit_violation: bool,
}

impl SimHooks for TraceTestHooks {
    fn on_gameplay_intent(&mut self, ctx: &mut PhaseContext<'_>) {
        let dx = ctx.inputs.first().map_or(1, |f| i32::from(f.move_x) + 1);
        if let Some(pos) = ctx.world.get_mut::<Position>(self.actor) {
            pos.x += dx as f32 * 2.0;
        }
        if let Some(hp) = ctx.world.get_mut::<Health>(self.actor) {
            hp.hp -= 5;
        }
        ctx.emit_event(
            TickPhase::GameplayIntent,
            Some(self.actor),
            Some(self.target),
            "actor_moved_and_struck",
            format!("{{\"dx\":{dx}}}"),
        );
    }

    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        if let Some(hp) = ctx.world.get_mut::<Health>(self.target) {
            hp.hp -= 10;
        }
        ctx.emit_event(
            TickPhase::CombatAndState,
            Some(self.actor),
            Some(self.target),
            "damage_dealt",
            "{\"amount\":10}".to_string(),
        );
        if self.spawn_on_first_tick
            && ctx.tick == Tick::new(0)
            && let Ok(spawned) = ctx.world.spawn()
        {
            let _ = ctx.world.insert(spawned, Position { x: 42.0, y: 8.0 });
            ctx.emit_event(
                TickPhase::CombatAndState,
                Some(spawned),
                None,
                "loot_spawned",
                "{}".to_string(),
            );
        }
    }

    fn on_invariant_check(&mut self, ctx: &mut PhaseContext<'_>) {
        if self.emit_violation {
            ctx.violations.push(InvariantViolation {
                rule_id: "test_rule".to_string(),
                severity: Severity::Warn,
                tick: ctx.tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![self.actor],
                detail: "synthetic invariant note".to_string(),
            });
        }
    }
}

fn setup_sim(
    spawn_on_first_tick: bool,
    emit_violation: bool,
    with_collision: bool,
) -> (SimWorld, EntityId, EntityId) {
    let project = test_project();
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Position>();

    let actor = world.spawn().expect("spawn actor");
    world
        .insert(
            actor,
            Health {
                hp: 100,
                max_hp: 100,
            },
        )
        .expect("insert actor health");
    world
        .insert(actor, Position { x: 0.0, y: 0.0 })
        .expect("insert actor pos");

    let target = world.spawn().expect("spawn target");
    world
        .insert(target, Health { hp: 80, max_hp: 80 })
        .expect("insert target health");
    world
        .insert(target, Position { x: 10.0, y: 0.0 })
        .expect("insert target pos");

    let mut physics = Rapier2dBackend::new();
    if with_collision {
        let k_actor = EntityKey::from_parts(actor.index, actor.r#gen);
        let k_target = EntityKey::from_parts(target.index, target.r#gen);
        physics
            .add_body(
                k_actor,
                BodyDesc::dynamic().with_position(Vec2::new(0.0, 0.0)),
                ColliderDesc::circle(8.0),
            )
            .expect("add actor body");
        physics
            .add_body(
                k_target,
                BodyDesc::dynamic().with_position(Vec2::new(10.0, 0.0)),
                ColliderDesc::circle(8.0),
            )
            .expect("add target body");
    }

    let hooks = Box::new(TraceTestHooks {
        actor,
        target,
        spawn_on_first_tick,
        emit_violation,
    });

    let sim =
        SimWorld::new(project, world, physics, ScriptRegistry::new(), 2, 16).with_hooks(hooks);
    (sim, actor, target)
}

#[test]
fn capture_step_links_entity_deltas_events_and_physics() {
    let (mut sim, actor, target) = setup_sim(true, true, true);
    let inputs = [InputFrame::new(0, 1, 0, 0, 0, 0)];
    let config = CausalTraceConfig::default();

    let report =
        CausalTrace::capture_step(&mut sim, &inputs, &config).expect("capture_step succeeds");

    assert_eq!(report.from_tick, Tick::new(0));
    assert_eq!(report.to_tick, Tick::new(1));
    assert_ne!(report.hash_before, report.hash_after);
    assert_eq!(report.omitted_deltas, 0);
    assert_eq!(report.violations.len(), 1);
    assert!(
        !report.physics_events.is_empty(),
        "expected physics collision events"
    );

    // All 3 events should be attributed to tick 1
    assert_eq!(report.events.len(), 3);
    assert!(report.events.iter().all(|e| e.tick == Tick::new(1)));

    // Actor delta should show modified Health and Position, plus linked event seqs
    let actor_delta = report
        .entity_deltas
        .iter()
        .find(|d| d.entity_id == actor)
        .expect("actor delta present");
    assert_eq!(actor_delta.change_kind, "modified");
    assert_eq!(
        actor_delta.changed_components,
        vec![
            "trace_test.health".to_string(),
            "trace_test.position".to_string()
        ]
    );
    // Events 0 (GameplayIntent), 1 (CombatAndState), and physics event seqs should be linked
    assert!(actor_delta.linked_event_seqs.contains(&0));
    assert!(actor_delta.linked_event_seqs.contains(&1));
    for pe in &report.physics_events {
        assert!(actor_delta.linked_event_seqs.contains(&pe.seq));
    }
    // Verify sorted and deduplicated
    let mut deduped = actor_delta.linked_event_seqs.clone();
    deduped.sort_unstable();
    deduped.dedup();
    assert_eq!(actor_delta.linked_event_seqs, deduped);

    // Target delta should show modified Health and linked events via target_entity
    let target_delta = report
        .entity_deltas
        .iter()
        .find(|d| d.entity_id == target)
        .expect("target delta present");
    assert_eq!(target_delta.change_kind, "modified");
    assert_eq!(
        target_delta.changed_components,
        vec!["trace_test.health".to_string()]
    );
    assert!(target_delta.linked_event_seqs.contains(&0));
    assert!(target_delta.linked_event_seqs.contains(&1));

    // Spawned loot entity delta
    let spawned_delta = report
        .entity_deltas
        .iter()
        .find(|d| d.change_kind == "spawned")
        .expect("spawned delta present");
    assert!(spawned_delta.changed_components.is_empty());
    assert_eq!(spawned_delta.linked_event_seqs, vec![2]);

    assert!(report.summary.starts_with("tick 0->1: 3 events, "));
    assert!(report.summary.ends_with("3 entity deltas, 1 violations"));

    // Respect include_physics_events = false
    let mut sim_no_phys = setup_sim(false, false, true).0;
    let no_phys_cfg = CausalTraceConfig {
        max_entries: 256,
        include_physics_events: false,
    };
    let no_phys_report = CausalTrace::capture_step(&mut sim_no_phys, &inputs, &no_phys_cfg)
        .expect("no_phys capture");
    assert!(no_phys_report.physics_events.is_empty());

    // Verify JSON schema generation and serde round-trip
    let _schema = schema_for!(TickTraceReport);
    let json = serde_json::to_string(&report).expect("serialize TickTraceReport");
    let decoded: TickTraceReport =
        serde_json::from_str(&json).expect("deserialize TickTraceReport");
    assert_eq!(report, decoded);
}

#[test]
fn trace_window_across_checkpoints_is_deterministic_and_respects_budget() {
    let run_once = || {
        let (mut sim, actor, target) = setup_sim(false, false, false);
        let req = RunRequest {
            seed: 7,
            start_tick: Tick::ZERO,
            ticks: 4,
            inputs: Default::default(),
            checkpoint_every: Some(2),
        };
        let run = sim.run(&req);
        let report = CausalTrace::trace_window(
            &sim,
            Tick::new(0),
            Tick::new(4),
            &run.events,
            &run.violations,
            &CausalTraceConfig::default(),
        )
        .expect("trace_window succeeds");
        (sim, actor, target, run, report)
    };

    let (sim_a, actor, target, run_a, report_a) = run_once();
    let (_, _, _, _, report_b) = run_once();

    // Deterministic repeatability across identical runs
    assert_eq!(report_a, report_b);
    assert_eq!(report_a.from_tick, Tick::new(0));
    assert_eq!(report_a.to_tick, Tick::new(4));
    assert_ne!(report_a.hash_before, report_a.hash_after);
    assert_eq!(report_a.events.len(), 8);
    assert!(report_a.events.iter().all(|e| e.tick == Tick::new(4)));
    assert_eq!(report_a.omitted_deltas, 0);

    let actor_delta = report_a
        .entity_deltas
        .iter()
        .find(|d| d.entity_id == actor)
        .expect("actor delta");
    assert_eq!(actor_delta.linked_event_seqs.len(), 8);

    let target_delta = report_a
        .entity_deltas
        .iter()
        .find(|d| d.entity_id == target)
        .expect("target delta");
    assert_eq!(target_delta.linked_event_seqs.len(), 8);

    // Budget truncation test
    let tight_cfg = CausalTraceConfig {
        max_entries: 1,
        include_physics_events: false,
    };
    let tight_report = CausalTrace::trace_window(
        &sim_a,
        Tick::new(0),
        Tick::new(4),
        &run_a.events,
        &run_a.violations,
        &tight_cfg,
    )
    .expect("tight budget succeeds");
    assert!(tight_report.omitted_deltas > 0);
    assert!(tight_report.entity_deltas.len() <= 1);

    // Missing non-checkpoint tick returns CheckpointNotFound
    let err = CausalTrace::trace_window(
        &sim_a,
        Tick::new(1),
        Tick::new(4),
        &[],
        &[],
        &CausalTraceConfig::default(),
    )
    .expect_err("non-checkpoint tick should error");
    assert_eq!(err, SimError::CheckpointNotFound(Tick::new(1)));
}
