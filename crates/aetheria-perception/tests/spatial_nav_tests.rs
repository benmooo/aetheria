//! Integration tests for Tier-0 `spatial_nav` perception (`M7c-2`).

use std::collections::BTreeSet;

use aetheria_ecs::{Component, EntityId, World};
use aetheria_perception::{
    SpatialNavConfig, SpatialNavRelation, SpatialNavSummary, compute_spatial_nav_hints,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Transform2d {
    x: f32,
    y: f32,
    rot: f32,
}
impl Component for Transform2d {
    const NAME: &'static str = "core.transform2d";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Collider2d {
    shape: String,
    radius: f32,
    half_width: f32,
    half_height: f32,
    is_sensor: bool,
}
impl Component for Collider2d {
    const NAME: &'static str = "core.collider2d";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct LegacyCollider {
    half_w: f32,
    half_h: f32,
    is_sensor: bool,
}
impl Component for LegacyCollider {
    const NAME: &'static str = "core.collider";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Tags(BTreeSet<String>);
impl Component for Tags {
    const NAME: &'static str = "core.tags";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct AiBrain {
    state: String,
}
impl Component for AiBrain {
    const NAME: &'static str = "ai.brain";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Projectile {
    damage_bp: i64,
}
impl Component for Projectile {
    const NAME: &'static str = "combat.projectile";
}

fn spawn_tagged(world: &mut World, x: f32, y: f32, tags: &[&str]) -> EntityId {
    let id = world.spawn().expect("spawn");
    world
        .insert(id, Transform2d { x, y, rot: 0.0 })
        .expect("insert transform");
    let set = tags.iter().map(|s| (*s).to_string()).collect();
    world.insert(id, Tags(set)).expect("insert tags");
    id
}

#[test]
fn clear_and_occluded_goals_plus_hazard_summary() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Collider2d>();
    world.register::<Tags>();
    world.register::<AiBrain>();
    world.register::<Projectile>();

    let player = spawn_tagged(&mut world, 0.0, 0.0, &["player"]);
    world
        .insert(
            player,
            Collider2d {
                shape: "circle".to_string(),
                radius: 6.0,
                half_width: 0.0,
                half_height: 0.0,
                is_sensor: false,
            },
        )
        .expect("player collider");

    // Clear goal to the east at (60, 0).
    let clear_goal = spawn_tagged(&mut world, 60.0, 0.0, &["goal"]);

    // Solid wall to the north at (0, 50) blocking an occluded goal at (0, 100).
    let wall = spawn_tagged(&mut world, 0.0, 50.0, &["wall"]);
    world
        .insert(
            wall,
            Collider2d {
                shape: "cuboid".to_string(),
                radius: 0.0,
                half_width: 12.0,
                half_height: 8.0,
                is_sensor: false,
            },
        )
        .expect("wall collider");

    let occluded_goal = spawn_tagged(&mut world, 0.0, 100.0, &["exit"]);

    // Hazard to the west at (-30, 0).
    let hazard = spawn_tagged(&mut world, -30.0, 0.0, &["spike"]);

    let cfg = SpatialNavConfig {
        exclude_entity: Some(player),
        ..SpatialNavConfig::default()
    };

    let summary_a = compute_spatial_nav_hints(&world, 0.0, 0.0, &cfg);
    let summary_b = compute_spatial_nav_hints(&world, 0.0, 0.0, &cfg);
    assert_eq!(summary_a, summary_b);

    // Player is excluded.
    assert!(summary_a.hints.iter().all(|h| h.entity != player));

    assert_eq!(summary_a.nearest_hazard_dist, Some(30.0));
    assert_eq!(summary_a.nearest_goal_dist, Some(60.0));
    assert_eq!(summary_a.omitted_count, 0);

    let clear_hint = summary_a
        .hints
        .iter()
        .find(|h| h.entity == clear_goal)
        .expect("clear goal hint");
    assert_eq!(clear_hint.relation, SpatialNavRelation::Goal);
    assert!(clear_hint.line_of_sight);
    assert_eq!(clear_hint.blocked_by, None);
    assert!((clear_hint.distance - 60.0).abs() < 1e-4);
    assert!(clear_hint.bearing_rad.abs() < 1e-4);
    assert!(clear_hint.clearance > 0.0);

    let occluded_hint = summary_a
        .hints
        .iter()
        .find(|h| h.entity == occluded_goal)
        .expect("occluded goal hint");
    assert_eq!(occluded_hint.relation, SpatialNavRelation::Goal);
    assert!(!occluded_hint.line_of_sight);
    assert_eq!(occluded_hint.blocked_by, Some(wall.short_label()));
    assert!((occluded_hint.distance - 100.0).abs() < 1e-4);
    assert!((occluded_hint.bearing_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert_eq!(occluded_hint.clearance, 0.0);

    let hazard_hint = summary_a
        .hints
        .iter()
        .find(|h| h.entity == hazard)
        .expect("hazard hint");
    assert_eq!(hazard_hint.relation, SpatialNavRelation::Hazard);
    assert!(hazard_hint.line_of_sight);
    assert!((hazard_hint.distance - 30.0).abs() < 1e-4);
}

#[test]
fn sensor_obstacles_do_not_block_and_closest_blocker_wins() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<LegacyCollider>();
    world.register::<Tags>();

    // Sensor wall should not block LOS.
    let sensor_wall = spawn_tagged(&mut world, 20.0, 0.0, &["wall"]);
    world
        .insert(
            sensor_wall,
            LegacyCollider {
                half_w: 4.0,
                half_h: 4.0,
                is_sensor: true,
            },
        )
        .expect("sensor collider");

    // Two solid walls in a line along +X: near_wall at x=40, far_wall at x=70.
    let far_wall = spawn_tagged(&mut world, 70.0, 0.0, &["solid"]);
    world
        .insert(
            far_wall,
            LegacyCollider {
                half_w: 6.0,
                half_h: 6.0,
                is_sensor: false,
            },
        )
        .expect("far collider");

    let near_wall = spawn_tagged(&mut world, 40.0, 0.0, &["obstacle"]);
    world
        .insert(
            near_wall,
            LegacyCollider {
                half_w: 6.0,
                half_h: 6.0,
                is_sensor: false,
            },
        )
        .expect("near collider");

    let goal = spawn_tagged(&mut world, 100.0, 0.0, &["portal"]);

    let summary = compute_spatial_nav_hints(&world, 0.0, 0.0, &SpatialNavConfig::default());
    let goal_hint = summary
        .hints
        .iter()
        .find(|h| h.entity == goal)
        .expect("goal hint");
    assert!(!goal_hint.line_of_sight);
    assert_eq!(goal_hint.blocked_by, Some(near_wall.short_label()));

    // Near wall itself has clear LOS (self-excluded, only sensor_wall in front).
    let near_hint = summary
        .hints
        .iter()
        .find(|h| h.entity == near_wall)
        .expect("near wall hint");
    assert!(near_hint.line_of_sight);
    assert_eq!(near_hint.blocked_by, None);
}

#[test]
fn handles_non_finite_origin_classification_truncation_and_json_roundtrip() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Tags>();
    world.register::<AiBrain>();
    world.register::<Projectile>();

    let nan_summary =
        compute_spatial_nav_hints(&world, f32::NAN, 10.0, &SpatialNavConfig::default());
    assert_eq!(nan_summary.origin_x, 0.0);
    assert_eq!(nan_summary.origin_y, 0.0);
    assert!(nan_summary.hints.is_empty());
    assert_eq!(nan_summary.omitted_count, 0);

    let chest = spawn_tagged(&mut world, 10.0, 0.0, &["chest"]);
    let ally = spawn_tagged(&mut world, 20.0, 0.0, &["npc"]);
    let other = spawn_tagged(&mut world, 30.0, 0.0, &["deco"]);

    let enemy = world.spawn().expect("enemy");
    world
        .insert(
            enemy,
            Transform2d {
                x: 40.0,
                y: 0.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(
            enemy,
            AiBrain {
                state: "Patrol".to_string(),
            },
        )
        .expect("brain");

    let proj = world.spawn().expect("proj");
    world
        .insert(
            proj,
            Transform2d {
                x: 50.0,
                y: 0.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(proj, Projectile { damage_bp: 500 })
        .expect("proj");

    let out_of_range = spawn_tagged(&mut world, 300.0, 0.0, &["goal"]);

    let cfg = SpatialNavConfig {
        max_range: 100.0,
        max_hints: 3,
        ..SpatialNavConfig::default()
    };
    let summary = compute_spatial_nav_hints(&world, -0.0, -0.0, &cfg);
    assert_eq!(summary.origin_x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(summary.origin_y.to_bits(), 0.0_f32.to_bits());
    assert_eq!(summary.hints.len(), 3);
    // 2 truncated in-range (enemy, proj) + 1 out-of-range (out_of_range) = 3 omitted.
    assert_eq!(summary.omitted_count, 3);
    // Nearest hazard dist is computed across all in-range hazards (proj at 50.0) even if truncated.
    assert_eq!(summary.nearest_hazard_dist, Some(50.0));
    assert_eq!(summary.nearest_goal_dist, None);
    assert!(summary.hints.iter().all(|h| h.entity != out_of_range));

    assert_eq!(summary.hints[0].entity, chest);
    assert_eq!(summary.hints[0].relation, SpatialNavRelation::Interactable);
    assert_eq!(summary.hints[1].entity, ally);
    assert_eq!(summary.hints[1].relation, SpatialNavRelation::Ally);
    assert_eq!(summary.hints[2].entity, other);
    assert_eq!(summary.hints[2].relation, SpatialNavRelation::Other);

    let json = serde_json::to_string(&summary).expect("serialize");
    let decoded: SpatialNavSummary = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(summary, decoded);
}
