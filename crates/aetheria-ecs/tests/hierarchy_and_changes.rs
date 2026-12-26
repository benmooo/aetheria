//! Integration tests for deterministic 2D scene hierarchy, transform propagation,
//! and tick-indexed component change tracking.

use aetheria_ecs::{
    CommandBuffer, Component, EcsError, GlobalTransform2D, HierarchyError, LocalTransform2D,
    SceneHierarchy, TRANSFORM_SCALE_BP, World,
};
use aetheria_math::Tick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp: i64,
    max_hp: i64,
}

impl Component for Health {
    const NAME: &'static str = "test.health";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Marker {
    tag: u32,
}

impl Component for Marker {
    const NAME: &'static str = "test.marker";
}

fn new_transform_world() -> World {
    let mut world = World::new();
    world.register::<LocalTransform2D>();
    world.register::<GlobalTransform2D>();
    world
}

#[test]
fn self_parent_and_cycle_rejection_preserve_existing_links() {
    let mut world = new_transform_world();
    let a = world.spawn().unwrap();
    let b = world.spawn().unwrap();
    let c = world.spawn().unwrap();
    let d = world.spawn().unwrap();

    let mut tree = SceneHierarchy::new();
    assert_eq!(tree.attach(a, a), Err(HierarchyError::SelfParent(a)));

    tree.attach(b, a).unwrap();
    tree.attach(c, b).unwrap();
    tree.attach(d, c).unwrap();

    // Direct 2-node cycle and deep 4-node cycle must both fail without mutating state.
    assert_eq!(
        tree.attach(a, b),
        Err(HierarchyError::CycleDetected {
            child: a,
            parent: b
        })
    );
    assert_eq!(
        tree.attach(a, d),
        Err(HierarchyError::CycleDetected {
            child: a,
            parent: d
        })
    );
    assert_eq!(
        tree.attach(b, d),
        Err(HierarchyError::CycleDetected {
            child: b,
            parent: d
        })
    );

    assert_eq!(tree.parent(a), None);
    assert_eq!(tree.parent(b), Some(a));
    assert_eq!(tree.ancestors(d), vec![c, b, a]);
}

#[test]
fn reparenting_detaches_old_parent_and_orders_traversals_deterministically() {
    let mut world = new_transform_world();
    let root_a = world.spawn().unwrap();
    let root_b = world.spawn().unwrap();
    let child_0 = world.spawn().unwrap();
    let child_1 = world.spawn().unwrap();
    let grandchild = world.spawn().unwrap();

    let mut tree = SceneHierarchy::new();
    // Insert children in reverse order to confirm ascending EntityId sort.
    tree.attach(child_1, root_a).unwrap();
    tree.attach(child_0, root_a).unwrap();
    tree.attach(grandchild, child_0).unwrap();

    assert_eq!(tree.children(root_a), vec![child_0, child_1]);
    assert_eq!(
        tree.descendants_preorder(root_a),
        vec![child_0, grandchild, child_1]
    );

    // Reparent child_0 under root_b; grandchild moves along with it.
    tree.attach(child_0, root_b).unwrap();
    assert_eq!(tree.parent(child_0), Some(root_b));
    assert_eq!(tree.children(root_a), vec![child_1]);
    assert_eq!(tree.children(root_b), vec![child_0]);
    assert_eq!(tree.ancestors(grandchild), vec![child_0, root_b]);

    // Detach remaining child of root_a.
    assert_eq!(tree.detach(child_1), Some(root_a));
    assert!(tree.children(root_a).is_empty());
    assert_eq!(tree.detach(child_1), None);

    // Round-trip through postcard to confirm deterministic serialization.
    let bytes = postcard::to_allocvec(&tree).unwrap();
    let decoded: SceneHierarchy = postcard::from_bytes(&bytes).unwrap();
    assert_eq!(decoded, tree);
}

#[test]
fn multi_level_transform_propagation_translate_rotate_scale() {
    let mut world = new_transform_world();
    let root = world.spawn().unwrap();
    let child = world.spawn().unwrap();
    let grandchild = world.spawn().unwrap();

    // Root: pos=(10.0, 5.0), rot=90°, scale=(2.0, 3.0)
    world
        .insert(
            root,
            LocalTransform2D::new(
                10 * TRANSFORM_SCALE_BP,
                5 * TRANSFORM_SCALE_BP,
                90_000,
                2 * TRANSFORM_SCALE_BP,
                3 * TRANSFORM_SCALE_BP,
            ),
        )
        .unwrap();

    // Child: local=(4.0, 2.0), rot=90°, scale=(0.5, 2.0)
    // Scaled by root scale => (8.0, 6.0)
    // Rotated by +90° CCW  => (-6.0, 8.0)
    // Translated by root   => (4.0, 13.0)
    // World rot            => 180° (180_000 mdeg)
    // World scale          => (1.0, 6.0)
    world
        .insert(
            child,
            LocalTransform2D::new(
                4 * TRANSFORM_SCALE_BP,
                2 * TRANSFORM_SCALE_BP,
                90_000,
                5_000,
                2 * TRANSFORM_SCALE_BP,
            ),
        )
        .unwrap();

    // Grandchild: local=(3.0, -1.0), rot=-270° (canonicalized to 90°), scale=(2.0, 0.5)
    // Scaled by child world scale (1.0, 6.0) => (3.0, -6.0)
    // Rotated by 180° CCW                    => (-3.0, 6.0)
    // Translated by child world (4.0, 13.0)  => (1.0, 19.0)
    // World rot                              => (180_000 + 90_000) % 360_000 = 270_000
    // World scale                            => (2.0, 3.0)
    world
        .insert(
            grandchild,
            LocalTransform2D::new(
                3 * TRANSFORM_SCALE_BP,
                -TRANSFORM_SCALE_BP,
                -270_000,
                2 * TRANSFORM_SCALE_BP,
                5_000,
            ),
        )
        .unwrap();

    let mut tree = SceneHierarchy::new();
    tree.attach(child, root).unwrap();
    tree.attach(grandchild, child).unwrap();

    let propagated = tree.propagate_transforms(&mut world);
    assert_eq!(propagated, 3);

    assert_eq!(
        world.get::<GlobalTransform2D>(root).copied(),
        Some(GlobalTransform2D {
            world_x_bp: 10 * TRANSFORM_SCALE_BP,
            world_y_bp: 5 * TRANSFORM_SCALE_BP,
            world_rot_mdeg: 90_000,
            world_scale_x_bp: 2 * TRANSFORM_SCALE_BP,
            world_scale_y_bp: 3 * TRANSFORM_SCALE_BP,
        })
    );
    assert_eq!(
        world.get::<GlobalTransform2D>(child).copied(),
        Some(GlobalTransform2D {
            world_x_bp: 4 * TRANSFORM_SCALE_BP,
            world_y_bp: 13 * TRANSFORM_SCALE_BP,
            world_rot_mdeg: 180_000,
            world_scale_x_bp: TRANSFORM_SCALE_BP,
            world_scale_y_bp: 6 * TRANSFORM_SCALE_BP,
        })
    );
    assert_eq!(
        world.get::<GlobalTransform2D>(grandchild).copied(),
        Some(GlobalTransform2D {
            world_x_bp: TRANSFORM_SCALE_BP,
            world_y_bp: 19 * TRANSFORM_SCALE_BP,
            world_rot_mdeg: 270_000,
            world_scale_x_bp: 2 * TRANSFORM_SCALE_BP,
            world_scale_y_bp: 3 * TRANSFORM_SCALE_BP,
        })
    );
}

#[test]
fn non_quadrant_rotation_uses_libm_and_unregistered_world_is_untouched() {
    let mut bare = World::new();
    let original_hash = bare.schema_hash();
    let tree = SceneHierarchy::new();
    assert_eq!(tree.propagate_transforms(&mut bare), 0);
    assert_eq!(bare.schema_hash(), original_hash);

    let mut world = new_transform_world();
    let parent = world.spawn().unwrap();
    let child = world.spawn().unwrap();

    world
        .insert(parent, LocalTransform2D::new(0, 0, 45_000, 10_000, 10_000))
        .unwrap();
    world
        .insert(child, LocalTransform2D::from_position(10_000, 0))
        .unwrap();

    let mut tree = SceneHierarchy::new();
    tree.attach(child, parent).unwrap();
    assert_eq!(tree.propagate_transforms(&mut world), 2);

    // cos(45°) * 10_000 = sin(45°) * 10_000 ≈ 7071.0678 -> 7071 bp
    let g = world.get::<GlobalTransform2D>(child).copied().unwrap();
    assert_eq!(g.world_x_bp, 7_071);
    assert_eq!(g.world_y_bp, 7_071);
    assert_eq!(g.world_rot_mdeg, 45_000);
}

#[test]
fn despawn_recursive_postorder_and_dead_link_cleanup() {
    let mut world = new_transform_world();
    let root = world.spawn().unwrap();
    let c0 = world.spawn().unwrap();
    let c1 = world.spawn().unwrap();
    let g0 = world.spawn().unwrap();
    let g1 = world.spawn().unwrap();
    let unrelated = world.spawn().unwrap();

    let mut tree = SceneHierarchy::new();
    tree.attach(c1, root).unwrap();
    tree.attach(c0, root).unwrap();
    tree.attach(g1, c0).unwrap();
    tree.attach(g0, c0).unwrap();
    tree.attach(unrelated, world.spawn().unwrap()).unwrap();

    let despawned = tree.despawn_recursive(&mut world, root).unwrap();
    assert_eq!(despawned, vec![g0, g1, c0, c1, root]);

    for entity in [root, c0, c1, g0, g1] {
        assert!(!world.is_alive(entity));
        assert_eq!(tree.parent(entity), None);
        assert!(tree.children(entity).is_empty());
    }
    assert!(world.is_alive(unrelated));
    assert!(tree.parent(unrelated).is_some());

    // Attempting to despawn an already-dead root fails cleanly.
    assert_eq!(
        tree.despawn_recursive(&mut world, root),
        Err(EcsError::EntityNotAlive(root))
    );
}

#[test]
fn prune_dead_removes_dangling_parent_and_child_links() {
    let mut world = new_transform_world();
    let dead_parent = world.spawn().unwrap();
    let surviving_child = world.spawn().unwrap();
    let alive_parent = world.spawn().unwrap();
    let dead_child = world.spawn().unwrap();
    let alive_child = world.spawn().unwrap();

    let mut tree = SceneHierarchy::new();
    tree.attach(surviving_child, dead_parent).unwrap();
    tree.attach(dead_child, alive_parent).unwrap();
    tree.attach(alive_child, alive_parent).unwrap();

    world.despawn(dead_parent).unwrap();
    world.despawn(dead_child).unwrap();

    tree.prune_dead(&world);

    assert_eq!(tree.parent(surviving_child), None);
    assert!(tree.children(dead_parent).is_empty());
    assert_eq!(tree.parent(dead_child), None);
    assert_eq!(tree.children(alive_parent), vec![alive_child]);
    assert_eq!(tree.parent(alive_child), Some(alive_parent));
}

#[test]
fn change_tracking_insert_patch_remove_despawn_clear_and_restore() {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Marker>();

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();

    // Tick 1: insert Health on e2 then e0 (reversed to verify ascending output).
    world.set_tick(Tick::new(1));
    world.insert(e2, Health { hp: 50, max_hp: 50 }).unwrap();
    world
        .insert(
            e0,
            Health {
                hp: 100,
                max_hp: 100,
            },
        )
        .unwrap();
    world.insert(e1, Marker { tag: 7 }).unwrap();

    assert_eq!(
        world.changed_entities_since::<Health>(Tick::new(1)),
        vec![e0, e2]
    );
    assert_eq!(
        world.component_changed_tick::<Health>(e0),
        Some(Tick::new(1))
    );
    assert_eq!(world.component_changed_tick::<Health>(e1), None);

    // Tick 3: patch Health on e2; invalid patch must not bump tick.
    world.set_tick(Tick::new(3));
    world
        .patch_component(e2, Health::NAME, &json!({ "hp": 25 }))
        .unwrap();
    assert!(
        world
            .patch_component(e0, Health::NAME, &json!({ "unknown_field": 1 }))
            .is_err()
    );
    assert_eq!(
        world.component_changed_tick::<Health>(e2),
        Some(Tick::new(3))
    );
    assert_eq!(
        world.component_changed_tick::<Health>(e0),
        Some(Tick::new(1))
    );
    assert_eq!(
        world.changed_entities_since::<Health>(Tick::new(2)),
        vec![e2]
    );

    // Tick 4: remove Marker from e1 (present -> recorded) and Health from e1 (absent -> not recorded).
    world.set_tick(Tick::new(4));
    assert!(world.remove::<Marker>(e1).unwrap().is_some());
    assert!(world.remove::<Health>(e1).unwrap().is_none());
    assert_eq!(
        world.removed_entities_since::<Marker>(Tick::new(4)),
        vec![e1]
    );
    assert!(
        world
            .removed_entities_since::<Health>(Tick::new(4))
            .is_empty()
    );

    // Tick 5: despawn e0 (had Health, did NOT have Marker).
    world.set_tick(Tick::new(5));
    world.despawn(e0).unwrap();
    assert_eq!(
        world.removed_entities_since::<Health>(Tick::new(5)),
        vec![e0]
    );
    assert!(
        world
            .removed_entities_since::<Marker>(Tick::new(5))
            .is_empty()
    );

    // Tick 6: deferred command buffer insert and remove.
    world.set_tick(Tick::new(6));
    let mut cmd = CommandBuffer::new();
    let e3 = world.spawn_deferred(&mut cmd).unwrap();
    cmd.insert(e3, Marker { tag: 99 }).unwrap();
    cmd.remove::<Health>(e2);
    world.flush_commands(&mut cmd).unwrap();
    assert_eq!(
        world.changed_entities_since::<Marker>(Tick::new(6)),
        vec![e3]
    );
    assert_eq!(
        world.removed_entities_since::<Health>(Tick::new(6)),
        vec![e2]
    );

    // Clear history strictly before tick 5.
    world.clear_change_history_before(Tick::new(5));
    assert_eq!(world.component_changed_tick::<Health>(e0), None);
    assert_eq!(world.component_changed_tick::<Health>(e2), None);
    assert!(
        world
            .removed_entities_since::<Marker>(Tick::new(0))
            .is_empty()
    );
    assert_eq!(
        world.removed_entities_since::<Health>(Tick::new(0)),
        vec![e0, e2]
    );
    assert_eq!(
        world.changed_entities_since::<Marker>(Tick::new(0)),
        vec![e3]
    );

    // Snapshot restore clears change history so stale prior-timeline entries never leak.
    let snap_bytes = world.snapshot_bytes().unwrap();
    world.restore_bytes(&snap_bytes).unwrap();
    assert!(
        world
            .changed_entities_since::<Marker>(Tick::new(0))
            .is_empty()
    );
    assert!(
        world
            .removed_entities_since::<Health>(Tick::new(0))
            .is_empty()
    );
    assert_eq!(world.component_changed_tick::<Marker>(e3), None);
}

#[test]
fn change_tracker_does_not_affect_snapshot_bytes_or_state_hash() {
    let mut world_a = World::new();
    world_a.register::<Health>();
    let mut world_b = World::new();
    world_b.register::<Health>();

    // World A reaches final state in a single insert at tick 0.
    let a0 = world_a.spawn().unwrap();
    world_a.set_tick(Tick::new(10));
    world_a
        .insert(
            a0,
            Health {
                hp: 80,
                max_hp: 100,
            },
        )
        .unwrap();

    // World B reaches the exact same final state after multiple edits across ticks.
    let b0 = world_b.spawn().unwrap();
    world_b.set_tick(Tick::new(1));
    world_b
        .insert(
            b0,
            Health {
                hp: 10,
                max_hp: 100,
            },
        )
        .unwrap();
    world_b.set_tick(Tick::new(4));
    world_b
        .patch_component(b0, Health::NAME, &json!({ "hp": 50 }))
        .unwrap();
    world_b.set_tick(Tick::new(7));
    world_b.remove::<Health>(b0).unwrap();
    world_b.set_tick(Tick::new(10));
    world_b
        .insert(
            b0,
            Health {
                hp: 80,
                max_hp: 100,
            },
        )
        .unwrap();

    // Change histories differ...
    assert!(
        world_a
            .removed_entities_since::<Health>(Tick::new(0))
            .is_empty()
    );
    assert_eq!(
        world_b.removed_entities_since::<Health>(Tick::new(0)),
        vec![b0]
    );

    // ...but schema_hash, state_hash, and canonical v1 snapshot bytes are 100% identical.
    assert_eq!(world_a.schema_hash(), world_b.schema_hash());
    assert_eq!(world_a.state_hash().unwrap(), world_b.state_hash().unwrap());
    assert_eq!(
        world_a.snapshot_bytes().unwrap(),
        world_b.snapshot_bytes().unwrap()
    );
}
