use super::{spawn_level, spawn_pickup};
use crate::components::{Tags, register_blueprint_components};
use crate::embedded::compile_default_project;
use aetheria_ecs::World;
use aetheria_physics::Rapier2dBackend;

#[test]
fn spawn_level_populates_player_and_rooms() {
    let project = compile_default_project().expect("compile default project");
    let (world, _physics, state) = spawn_level(&project, "floor_01_benchmark", 123).expect("spawn");
    assert!(state.player_entity.is_some());
    assert!(world.entity_count() > 0);
}

#[test]
fn spawn_pickup_attaches_expected_tags() {
    let mut world = World::new();
    register_blueprint_components(&mut world);
    let mut physics = Rapier2dBackend::new();
    let id = spawn_pickup(&mut world, &mut physics, "coin_bronze", 16.0, 24.0).expect("pickup");
    let tags = world.get::<Tags>(id).expect("tags");
    assert!(tags.0.contains("coin"));
}
