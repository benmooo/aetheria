use aetheria_blueprint::{
    BENCHMARK_LEVEL_ID, BENCHMARK_SEED, BlueprintHierarchy, GlobalTransform2D, HierarchyError,
    LocalTransform2D, SceneHierarchy, Transform2D, blueprint_schema_registry, build_blueprint_sim,
    entity_key, propagate_scene_hierarchy, register_blueprint_hierarchy_components,
};
use aetheria_ecs::TRANSFORM_SCALE_BP;
use aetheria_math::Vec2;
use aetheria_physics::{BodyDesc, ColliderDesc, PhysicsBackend};

#[test]
fn blueprint_schema_registry_keeps_exact_16_components() {
    let reg = blueprint_schema_registry();
    assert_eq!(reg.len(), 16);
    assert!(reg.get_by_name("core.local_transform2d").is_none());
    assert!(reg.get_by_name("core.global_transform2d").is_none());
}

#[test]
fn opt_in_hierarchy_attaches_propagates_and_syncs_blueprint_transforms_and_physics() {
    let mut sim_a = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 100, 8)
        .expect("build blueprint sim");
    let mut sim_b = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 100, 8)
        .expect("build blueprint sim");

    let run_scenario = |sim: &mut aetheria_sim::SimWorld| {
        register_blueprint_hierarchy_components(sim.world_mut());

        let parent = sim.world_mut().spawn().expect("spawn parent");
        let child = sim.world_mut().spawn().expect("spawn child");
        let grandchild = sim.world_mut().spawn().expect("spawn grandchild");

        sim.world_mut()
            .insert(parent, Transform2D::new(100.0, 50.0, 0.0))
            .expect("insert parent tf");
        sim.physics_mut()
            .add_body(
                entity_key(parent),
                BodyDesc::kinematic().with_position(Vec2::new(100.0, 50.0)),
                ColliderDesc::circle(4.0).sensor(true),
            )
            .expect("add parent physics");
        sim.physics_mut()
            .add_body(
                entity_key(child),
                BodyDesc::kinematic().with_position(Vec2::ZERO),
                ColliderDesc::circle(2.0).sensor(true),
            )
            .expect("add child physics");

        let mut tree = BlueprintHierarchy::new();
        // Parent rotated 90 degrees CCW (90_000 mdeg), scale (2.0, 1.0) at (100, 50).
        sim.world_mut()
            .insert(
                parent,
                LocalTransform2D::new(
                    100 * TRANSFORM_SCALE_BP,
                    50 * TRANSFORM_SCALE_BP,
                    90_000,
                    2 * TRANSFORM_SCALE_BP,
                    TRANSFORM_SCALE_BP,
                ),
            )
            .expect("insert parent local");

        // Child at local (5.0, 2.0), rot 90 deg -> scaled (10, 2), rotated 90 deg CCW -> (-2, 10)
        // World pos => (98.0, 60.0), rot => 180 deg.
        tree.attach_child(
            sim.world_mut(),
            child,
            parent,
            LocalTransform2D::new(
                5 * TRANSFORM_SCALE_BP,
                2 * TRANSFORM_SCALE_BP,
                90_000,
                TRANSFORM_SCALE_BP,
                TRANSFORM_SCALE_BP,
            ),
        )
        .expect("attach child");

        // Grandchild at local (3.0, 0.0) -> scaled by child world scale (2.0, 1.0) => (6.0, 0.0)
        // -> rotated 180 deg => (-6.0, 0.0), world pos => (92.0, 60.0), rot => 180 deg.
        tree.attach_child(
            sim.world_mut(),
            grandchild,
            child,
            LocalTransform2D::from_position(3 * TRANSFORM_SCALE_BP, 0),
        )
        .expect("attach grandchild");

        assert_eq!(
            tree.attach_child(
                sim.world_mut(),
                parent,
                grandchild,
                LocalTransform2D::IDENTITY
            ),
            Err(HierarchyError::CycleDetected {
                child: parent,
                parent: grandchild,
            })
        );

        let propagated = propagate_scene_hierarchy(sim, &mut tree.hierarchy);
        assert_eq!(propagated, 3);

        let child_global = sim
            .world()
            .get::<GlobalTransform2D>(child)
            .copied()
            .expect("child global");
        assert_eq!(child_global.world_x_bp, 98 * TRANSFORM_SCALE_BP);
        assert_eq!(child_global.world_y_bp, 60 * TRANSFORM_SCALE_BP);
        assert_eq!(child_global.world_rot_mdeg, 180_000);

        let child_tf = sim
            .world()
            .get::<Transform2D>(child)
            .copied()
            .expect("child Transform2D synced");
        assert!((child_tf.x - 98.0).abs() < 1e-4);
        assert!((child_tf.y - 60.0).abs() < 1e-4);

        let grandchild_tf = sim
            .world()
            .get::<Transform2D>(grandchild)
            .copied()
            .expect("grandchild Transform2D synced");
        assert!((grandchild_tf.x - 92.0).abs() < 1e-4);
        assert!((grandchild_tf.y - 60.0).abs() < 1e-4);

        let child_body = sim
            .physics()
            .body_state(entity_key(child))
            .expect("child physics synced");
        assert!((child_body.position.x - 98.0).abs() < 1e-4);
        assert!((child_body.position.y - 60.0).abs() < 1e-4);

        // Despawn child and ensure dead link is pruned deterministically.
        sim.world_mut().despawn(child).expect("despawn child");
        let after_prune = propagate_scene_hierarchy(sim, &mut tree.hierarchy);
        assert_eq!(after_prune, 2);
        assert_eq!(tree.hierarchy.parent(grandchild), None);
        assert!(tree.hierarchy.children(parent).is_empty());
    };

    run_scenario(&mut sim_a);
    run_scenario(&mut sim_b);

    assert_eq!(
        sim_a.world().state_hash().expect("hash a"),
        sim_b.world().state_hash().expect("hash b")
    );
    assert_eq!(
        sim_a.physics().state_hash().expect("phys hash a"),
        sim_b.physics().state_hash().expect("phys hash b")
    );
}

#[test]
fn propagate_without_opt_in_registration_is_noop_and_preserves_schema() {
    let mut sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 100, 8)
        .expect("build blueprint sim");
    let before_schema = sim.world().schema_hash();
    let before_hash = sim.world().state_hash().expect("initial hash");
    let mut tree = SceneHierarchy::new();
    let written = propagate_scene_hierarchy(&mut sim, &mut tree);
    assert_eq!(written, 0);
    assert_eq!(sim.world().schema_hash(), before_schema);
    assert_eq!(sim.world().state_hash().expect("after hash"), before_hash);
}
