use core::f32::consts::FRAC_PI_4;

use aetheria_math::{Vec2, cos_f32};
use aetheria_physics::{
    BodyDesc, ColliderDesc, ColliderShape, CollisionFilter, EntityKey, JointDesc, JointId,
    PhysicsBackend, PhysicsError, Rapier2dBackend, ShapeCastHit,
};

const LAYER_PLAYER: u32 = 1 << 0;
const LAYER_WALL: u32 = 1 << 1;
const LAYER_SENSOR: u32 = 1 << 2;

fn ent(index: u32) -> EntityKey {
    EntityKey::from_parts(index, 1)
}

#[test]
fn cast_shape_hits_misses_and_canonicalizes() {
    let mut backend = Rapier2dBackend::new();
    let wall = ent(1);
    backend
        .add_body(
            wall,
            BodyDesc::fixed().with_position(Vec2::new(40.0, 0.0)),
            ColliderDesc::cuboid(5.0, 20.0)
                .with_filter(CollisionFilter::new(LAYER_WALL, LAYER_PLAYER)),
        )
        .unwrap();
    backend.step();

    // Sweeping a circle of radius 5 from x = 0 along +X should hit left face at x = 35 when center is at x = 30 -> distance = 30.
    let hit = backend
        .cast_shape(
            Vec2::new(-0.0, -0.0),
            -0.0,
            Vec2::new(2.0, -0.0),
            &ColliderShape::Circle { radius: 5.0 },
            100.0,
            CollisionFilter::new(LAYER_PLAYER, LAYER_WALL),
            false,
        )
        .expect("expected shape cast hit");

    assert_eq!(hit.entity, wall);
    assert!((hit.distance - 30.0).abs() < 1e-3, "dist={}", hit.distance);
    assert!((hit.point.x - 35.0).abs() < 1e-3, "point={:?}", hit.point);
    assert!(hit.normal.x < -0.9, "normal={:?}", hit.normal);
    assert_eq!(hit.normal.y.to_bits(), 0.0_f32.to_bits());
    assert!(!hit.is_sensor);

    // Miss when max_distance is too short.
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::X,
                &ColliderShape::Circle { radius: 5.0 },
                20.0,
                CollisionFilter::new(LAYER_PLAYER, LAYER_WALL),
                false,
            )
            .is_none()
    );

    // Miss when casting in opposite direction.
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::new(-1.0, 0.0),
                &ColliderShape::Circle { radius: 5.0 },
                100.0,
                CollisionFilter::new(LAYER_PLAYER, LAYER_WALL),
                false,
            )
            .is_none()
    );

    // Miss when collision filter doesn't match.
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::X,
                &ColliderShape::Circle { radius: 5.0 },
                100.0,
                CollisionFilter::new(LAYER_PLAYER, LAYER_SENSOR),
                false,
            )
            .is_none()
    );
}

#[test]
fn cast_shape_sensor_filtering_and_rotation() {
    let mut backend = Rapier2dBackend::new();
    let sensor = ent(1);
    let wall = ent(2);

    backend
        .add_body(
            sensor,
            BodyDesc::fixed().with_position(Vec2::new(20.0, 0.0)),
            ColliderDesc::cuboid(2.0, 20.0)
                .sensor(true)
                .with_filter(CollisionFilter::new(LAYER_SENSOR, LAYER_PLAYER)),
        )
        .unwrap();
    backend
        .add_body(
            wall,
            BodyDesc::fixed().with_position(Vec2::new(50.0, 0.0)),
            ColliderDesc::cuboid(4.0, 20.0)
                .with_filter(CollisionFilter::new(LAYER_WALL, LAYER_PLAYER)),
        )
        .unwrap();
    backend.step();

    let query_filter = CollisionFilter::new(LAYER_PLAYER, LAYER_WALL | LAYER_SENSOR);

    // Excluding sensors passes through sensor and hits wall.
    // Rotated cuboid (half_width=4, half_height=1) by PI/4 has x-extent ~ 5/sqrt(2) ~= 3.5355.
    let solid_hit = backend
        .cast_shape(
            Vec2::ZERO,
            FRAC_PI_4,
            Vec2::X,
            &ColliderShape::Cuboid {
                half_width: 4.0,
                half_height: 1.0,
            },
            100.0,
            query_filter,
            false,
        )
        .expect("expected solid wall hit");
    assert_eq!(solid_hit.entity, wall);
    assert!(!solid_hit.is_sensor);
    let expected_extent = (4.0 + 1.0) * cos_f32(FRAC_PI_4);
    let expected_dist = 46.0 - expected_extent;
    assert!(
        (solid_hit.distance - expected_dist).abs() < 1e-2,
        "dist={} expected={expected_dist}",
        solid_hit.distance
    );

    // Including sensors hits the closer sensor first.
    let sensor_hit = backend
        .cast_shape(
            Vec2::ZERO,
            FRAC_PI_4,
            Vec2::X,
            &ColliderShape::Cuboid {
                half_width: 4.0,
                half_height: 1.0,
            },
            100.0,
            query_filter,
            true,
        )
        .expect("expected sensor hit");
    assert_eq!(sensor_hit.entity, sensor);
    assert!(sensor_hit.is_sensor);
}

#[test]
fn cast_shape_initial_penetration_and_invalid_inputs() {
    let mut backend = Rapier2dBackend::new();
    let block = ent(1);
    backend
        .add_body(
            block,
            BodyDesc::fixed().with_position(Vec2::new(10.0, 0.0)),
            ColliderDesc::cuboid(10.0, 10.0),
        )
        .unwrap();
    backend.step();

    // Initial overlap: exact same center -> time_of_impact == 0.0, normal/point must be finite and non-zero.
    let overlap_hit = backend
        .cast_shape(
            Vec2::new(10.0, 0.0),
            0.0,
            Vec2::new(1.0, -0.0),
            &ColliderShape::Circle { radius: 4.0 },
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected initial overlap hit");
    assert_eq!(overlap_hit.entity, block);
    assert_eq!(overlap_hit.distance.to_bits(), 0.0_f32.to_bits());
    assert!(overlap_hit.point.is_finite());
    assert!(overlap_hit.normal.is_finite());
    assert!(overlap_hit.normal.length_sq() > 1e-6);
    assert_ne!(overlap_hit.normal.x.to_bits(), (-0.0_f32).to_bits());
    assert_ne!(overlap_hit.normal.y.to_bits(), (-0.0_f32).to_bits());

    // Concentric circle-on-circle penetration at exact center tests degenerate normal fallback (-norm_dir).
    let ball = ent(2);
    backend
        .add_body(
            ball,
            BodyDesc::fixed().with_position(Vec2::new(100.0, 0.0)),
            ColliderDesc::circle(5.0),
        )
        .unwrap();
    backend.step();
    let concentric_hit = backend
        .cast_shape(
            Vec2::new(100.0, 0.0),
            0.0,
            Vec2::new(1.0, -0.0),
            &ColliderShape::Circle { radius: 5.0 },
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected concentric penetration hit");
    assert_eq!(concentric_hit.entity, ball);
    assert_eq!(concentric_hit.distance.to_bits(), 0.0_f32.to_bits());
    assert!(concentric_hit.point.is_finite());
    assert!(concentric_hit.normal.is_finite());
    assert!(concentric_hit.normal.length_sq() > 0.5);
    assert_ne!(concentric_hit.normal.x.to_bits(), (-0.0_f32).to_bits());
    assert_ne!(concentric_hit.normal.y.to_bits(), (-0.0_f32).to_bits());

    // Invalid inputs all return None.
    let valid_shape = ColliderShape::Circle { radius: 2.0 };
    assert!(
        backend
            .cast_shape(
                Vec2::new(f32::NAN, 0.0),
                0.0,
                Vec2::X,
                &valid_shape,
                10.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                f32::INFINITY,
                Vec2::X,
                &valid_shape,
                10.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::ZERO,
                &valid_shape,
                10.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::new(0.0, f32::NEG_INFINITY),
                &valid_shape,
                10.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::X,
                &valid_shape,
                -1.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::X,
                &valid_shape,
                f32::NAN,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
    assert!(
        backend
            .cast_shape(
                Vec2::ZERO,
                0.0,
                Vec2::X,
                &ColliderShape::Circle { radius: 0.0 },
                10.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none()
    );
}

#[test]
fn all_five_joint_variants_behave_physically_and_remove_cleanly() {
    // 1. Fixed joint: locks relative translation.
    let mut fixed_world = Rapier2dBackend::new();
    let a = ent(1);
    let b = ent(2);
    fixed_world
        .add_body(
            a,
            BodyDesc::fixed().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    fixed_world
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::new(10.0, 0.0)),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    let j_fixed = fixed_world
        .add_joint(
            a,
            b,
            JointDesc::Fixed {
                local_anchor_a: Vec2::new(5.0, 0.0),
                local_anchor_b: Vec2::new(-5.0, 0.0),
            },
        )
        .unwrap();
    assert_eq!(fixed_world.joint_count(), 1);
    fixed_world.apply_impulse(b, Vec2::new(0.0, 200.0)).unwrap();
    for _ in 0..20 {
        fixed_world.step();
    }
    let b_pos = fixed_world.body_state(b).unwrap().position;
    assert!((b_pos.x - 10.0).abs() < 0.5 && b_pos.y.abs() < 0.5);
    fixed_world.remove_joint(j_fixed).unwrap();
    assert_eq!(fixed_world.joint_count(), 0);
    assert!(matches!(
        fixed_world.remove_joint(j_fixed),
        Err(PhysicsError::JointError(_))
    ));

    // 2. Revolute joint with angular limits.
    let mut rev_world = Rapier2dBackend::new();
    rev_world
        .add_body(
            a,
            BodyDesc::fixed().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    rev_world
        .add_body(
            b,
            BodyDesc::dynamic()
                .with_position(Vec2::new(10.0, 0.0))
                .with_lock_rotation(false),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    let j_rev = rev_world
        .add_joint(
            a,
            b,
            JointDesc::Revolute {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::new(-10.0, 0.0),
                limits: Some([-0.25, 0.25]),
            },
        )
        .unwrap();
    assert_eq!(rev_world.joint_count(), 1);
    rev_world.apply_impulse(b, Vec2::new(0.0, 500.0)).unwrap();
    for _ in 0..30 {
        rev_world.step();
    }
    let b_rot = rev_world.body_state(b).unwrap().rotation;
    assert!(b_rot.abs() <= 0.35, "revolute limit violated: rot={b_rot}");
    rev_world.remove_joint(j_rev).unwrap();

    // 3. Prismatic joint with non-unit axis and signed zero + limits.
    let mut pris_world = Rapier2dBackend::new();
    pris_world
        .add_body(
            a,
            BodyDesc::fixed().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    pris_world
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    let _j_pris = pris_world
        .add_joint(
            a,
            b,
            JointDesc::Prismatic {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
                axis: Vec2::new(3.0, -0.0),
                limits: Some([-5.0, 12.0]),
            },
        )
        .unwrap();
    pris_world
        .apply_impulse(b, Vec2::new(400.0, 200.0))
        .unwrap();
    for _ in 0..30 {
        pris_world.step();
    }
    let b_pris = pris_world.body_state(b).unwrap().position;
    assert!(
        b_pris.y.abs() < 0.5,
        "prismatic drifted off axis: {b_pris:?}"
    );
    assert!(
        b_pris.x <= 12.5 && b_pris.x >= -5.5,
        "prismatic exceeded limits: {b_pris:?}"
    );

    // 4. Rope joint: constrains max separation.
    let mut rope_world = Rapier2dBackend::new();
    rope_world
        .add_body(
            a,
            BodyDesc::fixed().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    rope_world
        .add_body(
            b,
            BodyDesc::dynamic()
                .with_position(Vec2::new(5.0, 0.0))
                .with_velocity(Vec2::new(100.0, 0.0)),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    rope_world
        .add_joint(
            a,
            b,
            JointDesc::Rope {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
                max_distance: 15.0,
            },
        )
        .unwrap();
    for _ in 0..30 {
        rope_world.step();
    }
    let b_rope = rope_world.body_state(b).unwrap().position;
    assert!(
        b_rope.length() <= 16.0,
        "rope max_distance violated: {:?}",
        b_rope
    );

    // 5. Spring joint: pulls stretched body back toward rest length.
    let mut spring_world = Rapier2dBackend::new();
    spring_world
        .add_body(
            a,
            BodyDesc::fixed().with_position(Vec2::ZERO),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    spring_world
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::new(40.0, 0.0)),
            ColliderDesc::circle(2.0),
        )
        .unwrap();
    spring_world
        .add_joint(
            a,
            b,
            JointDesc::Spring {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
                rest_length: 10.0,
                stiffness: 50.0,
                damping: 2.0,
            },
        )
        .unwrap();
    for _ in 0..30 {
        spring_world.step();
    }
    let b_spring = spring_world.body_state(b).unwrap().position;
    assert!(
        b_spring.x < 35.0,
        "spring did not pull body inward: {b_spring:?}"
    );
}

#[test]
fn joint_validation_and_error_cases() {
    let mut backend = Rapier2dBackend::new();
    let a = ent(1);
    let b = ent(2);
    let unknown = ent(99);
    backend
        .add_body(a, BodyDesc::dynamic(), ColliderDesc::circle(3.0))
        .unwrap();
    backend
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::new(10.0, 0.0)),
            ColliderDesc::circle(3.0),
        )
        .unwrap();

    // Self-joint and unknown entities rejected.
    assert!(matches!(
        backend.add_joint(
            a,
            a,
            JointDesc::Fixed {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
            }
        ),
        Err(PhysicsError::JointError(_))
    ));
    assert!(matches!(
        backend.add_joint(
            unknown,
            b,
            JointDesc::Fixed {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
            }
        ),
        Err(PhysicsError::UnknownEntity(k)) if k == unknown
    ));
    assert!(matches!(
        backend.add_joint(
            a,
            unknown,
            JointDesc::Fixed {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
            }
        ),
        Err(PhysicsError::UnknownEntity(k)) if k == unknown
    ));

    // Invalid JointDesc variants rejected.
    let non_finite_cases = [
        JointDesc::Fixed {
            local_anchor_a: Vec2::new(f32::NAN, 0.0),
            local_anchor_b: Vec2::ZERO,
        },
        JointDesc::Fixed {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::new(0.0, f32::INFINITY),
        },
        JointDesc::Revolute {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            limits: Some([f32::NAN, 1.0]),
        },
        JointDesc::Prismatic {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            axis: Vec2::new(f32::INFINITY, 0.0),
            limits: None,
        },
        JointDesc::Rope {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            max_distance: f32::NAN,
        },
        JointDesc::Spring {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            rest_length: f32::INFINITY,
            stiffness: 1.0,
            damping: 1.0,
        },
    ];
    for case in non_finite_cases {
        assert!(
            matches!(
                backend.add_joint(a, b, case),
                Err(PhysicsError::NonFiniteInput { .. })
            ),
            "expected NonFiniteInput for {case:?}"
        );
    }

    let joint_err_cases = [
        JointDesc::Revolute {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            limits: Some([1.0, -1.0]),
        },
        JointDesc::Prismatic {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            axis: Vec2::ZERO,
            limits: None,
        },
        JointDesc::Prismatic {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            axis: Vec2::X,
            limits: Some([2.0, 1.0]),
        },
        JointDesc::Rope {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            max_distance: -0.1,
        },
        JointDesc::Spring {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            rest_length: -1.0,
            stiffness: 1.0,
            damping: 1.0,
        },
        JointDesc::Spring {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            rest_length: 1.0,
            stiffness: -1.0,
            damping: 1.0,
        },
        JointDesc::Spring {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            rest_length: 1.0,
            stiffness: 1.0,
            damping: -0.5,
        },
    ];
    for case in joint_err_cases {
        assert!(
            matches!(
                backend.add_joint(a, b, case),
                Err(PhysicsError::JointError(_))
            ),
            "expected JointError for {case:?}"
        );
    }

    // Fabricated / unknown JointId rejected.
    let fake = JointId::from_parts(999, 7);
    assert_eq!(fake.index(), 999);
    assert_eq!(fake.generation(), 7);
    assert_eq!(format!("{fake}"), "j999@7");
    assert!(matches!(
        backend.remove_joint(fake),
        Err(PhysicsError::JointError(_))
    ));
    assert_eq!(backend.joint_count(), 0);
}

#[test]
fn joints_and_shapecast_survive_snapshot_restore_deterministically() {
    fn build_jointed_world() -> (Rapier2dBackend, Vec<JointId>) {
        let mut world = Rapier2dBackend::new();
        let anchor = ent(1);
        let b1 = ent(2);
        let b2 = ent(3);
        let b3 = ent(4);
        let b4 = ent(5);
        let b5 = ent(6);

        world
            .add_body(
                anchor,
                BodyDesc::fixed().with_position(Vec2::ZERO),
                ColliderDesc::circle(4.0),
            )
            .unwrap();
        for (idx, entity) in [b1, b2, b3, b4, b5].into_iter().enumerate() {
            let x = (idx as f32 + 1.0) * 15.0;
            world
                .add_body(
                    entity,
                    BodyDesc::dynamic()
                        .with_position(Vec2::new(x, 0.0))
                        .with_velocity(Vec2::new(0.0, 20.0))
                        .with_lock_rotation(false),
                    ColliderDesc::circle(4.0),
                )
                .unwrap();
        }

        let j1 = world
            .add_joint(
                anchor,
                b1,
                JointDesc::Fixed {
                    local_anchor_a: Vec2::new(7.5, 0.0),
                    local_anchor_b: Vec2::new(-7.5, 0.0),
                },
            )
            .unwrap();
        let j2 = world
            .add_joint(
                anchor,
                b2,
                JointDesc::Revolute {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::new(-30.0, 0.0),
                    limits: Some([-0.5, 0.5]),
                },
            )
            .unwrap();
        let j3 = world
            .add_joint(
                anchor,
                b3,
                JointDesc::Prismatic {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::ZERO,
                    axis: Vec2::new(0.0, 2.0),
                    limits: Some([-10.0, 10.0]),
                },
            )
            .unwrap();
        let j4 = world
            .add_joint(
                anchor,
                b4,
                JointDesc::Rope {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::ZERO,
                    max_distance: 65.0,
                },
            )
            .unwrap();
        let j5 = world
            .add_joint(
                anchor,
                b5,
                JointDesc::Spring {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::ZERO,
                    rest_length: 50.0,
                    stiffness: 40.0,
                    damping: 3.0,
                },
            )
            .unwrap();

        (world, vec![j1, j2, j3, j4, j5])
    }

    let (mut world_a, joints_a) = build_jointed_world();
    let (mut world_b, joints_b) = build_jointed_world();
    assert_eq!(joints_a, joints_b);
    assert_eq!(world_a.joint_count(), 5);
    assert_eq!(world_a.impulse_joint_count(), 5);

    for _ in 0..20 {
        world_a.step();
        world_b.step();
    }

    let snap = world_a.snapshot_bytes().unwrap();
    let hash_before = world_a.state_hash().unwrap();

    let mut restored = Rapier2dBackend::new();
    restored.restore_bytes(&snap).unwrap();
    assert_eq!(restored.joint_count(), 5);
    assert_eq!(restored.state_hash().unwrap(), hash_before);

    // Shape cast results must be identical across original, independent, and restored worlds.
    let cast_a: Option<ShapeCastHit> = world_a.cast_shape(
        Vec2::new(15.0, -30.0),
        0.0,
        Vec2::Y,
        &ColliderShape::Circle { radius: 3.0 },
        80.0,
        CollisionFilter::ALL,
        false,
    );
    let cast_b = world_b.cast_shape(
        Vec2::new(15.0, -30.0),
        0.0,
        Vec2::Y,
        &ColliderShape::Circle { radius: 3.0 },
        80.0,
        CollisionFilter::ALL,
        false,
    );
    let cast_restored = restored.cast_shape(
        Vec2::new(15.0, -30.0),
        0.0,
        Vec2::Y,
        &ColliderShape::Circle { radius: 3.0 },
        80.0,
        CollisionFilter::ALL,
        false,
    );
    assert_eq!(cast_a, cast_b);
    assert_eq!(cast_a, cast_restored);
    assert!(cast_a.is_some());

    // Step 60 more ticks and verify bit-exact determinism.
    for _ in 0..60 {
        world_a.step();
        restored.step();
    }
    assert_eq!(
        world_a.state_hash().unwrap(),
        restored.state_hash().unwrap()
    );

    // Verify original JointIds remain valid after snapshot/restore and can be removed cleanly.
    for jid in joints_a {
        restored.remove_joint(jid).unwrap();
    }
    assert_eq!(restored.joint_count(), 0);
}

#[test]
fn joint_desc_postcard_round_trip() {
    let descs = [
        JointDesc::Fixed {
            local_anchor_a: Vec2::new(1.0, -2.0),
            local_anchor_b: Vec2::new(3.0, 4.0),
        },
        JointDesc::Revolute {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::X,
            limits: Some([-1.0, 1.0]),
        },
        JointDesc::Prismatic {
            local_anchor_a: Vec2::Y,
            local_anchor_b: Vec2::ZERO,
            axis: Vec2::new(1.0, 1.0),
            limits: None,
        },
        JointDesc::Rope {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            max_distance: 25.0,
        },
        JointDesc::Spring {
            local_anchor_a: Vec2::ZERO,
            local_anchor_b: Vec2::ZERO,
            rest_length: 12.0,
            stiffness: 30.0,
            damping: 4.5,
        },
    ];
    for desc in descs {
        desc.validate().unwrap();
        let bytes = postcard::to_allocvec(&desc).unwrap();
        let decoded: JointDesc = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, desc);
    }
}
