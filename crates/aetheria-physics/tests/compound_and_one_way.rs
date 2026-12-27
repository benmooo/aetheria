use core::f32::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6};

use aetheria_math::Vec2;
use aetheria_physics::{
    BodyDesc, ColliderDesc, ColliderShape, CollisionFilter, CompoundPart, CompoundPrimitive,
    EntityKey, KinematicCharacterController2D, MAX_COMPOUND_PARTS, MoveAndSlideConfig,
    PhysicsBackend, PhysicsError, Rapier2dBackend, SNAPSHOT_VERSION,
};

fn ent(index: u32) -> EntityKey {
    EntityKey::from_parts(index, 1)
}

fn l_shape() -> ColliderShape {
    ColliderShape::compound(vec![
        CompoundPart::cuboid(3.0, 1.0, Vec2::ZERO),
        CompoundPart::cuboid(1.0, 3.0, Vec2::new(2.0, 0.0)),
        CompoundPart::cuboid(2.0, 1.0, Vec2::new(-8.0, 0.0)).with_rotation(FRAC_PI_2),
    ])
}

#[test]
fn compound_shape_validation_and_canonicalization() {
    let valid = l_shape();
    valid.validate().unwrap();

    // Empty compound rejected.
    let empty = ColliderShape::Compound { parts: Vec::new() };
    assert!(matches!(
        empty.validate(),
        Err(PhysicsError::InvalidDimension { .. })
    ));

    // Part count cap enforced.
    let too_many = ColliderShape::compound(vec![
        CompoundPart::circle(1.0, Vec2::ZERO);
        MAX_COMPOUND_PARTS + 1
    ]);
    assert!(matches!(
        too_many.validate(),
        Err(PhysicsError::InvalidDimension { .. })
    ));

    // Non-finite local pose / child geometry rejected.
    let non_finite_cases = [
        ColliderShape::compound(vec![CompoundPart::circle(1.0, Vec2::new(f32::NAN, 0.0))]),
        ColliderShape::compound(vec![
            CompoundPart::circle(1.0, Vec2::ZERO).with_rotation(f32::INFINITY),
        ]),
        ColliderShape::compound(vec![CompoundPart::circle(f32::NAN, Vec2::ZERO)]),
        ColliderShape::compound(vec![CompoundPart::cuboid(1.0, f32::NAN, Vec2::ZERO)]),
    ];
    for shape in non_finite_cases {
        assert!(
            matches!(shape.validate(), Err(PhysicsError::NonFiniteInput { .. })),
            "expected NonFiniteInput for {shape:?}"
        );
    }

    // Invalid dimensions rejected.
    let invalid_dim_cases = [
        ColliderShape::compound(vec![CompoundPart::circle(0.0, Vec2::ZERO)]),
        ColliderShape::compound(vec![CompoundPart::cuboid(-1.0, 2.0, Vec2::ZERO)]),
        ColliderShape::compound(vec![CompoundPart::cuboid(1.0, 0.0, Vec2::ZERO)]),
    ];
    for shape in invalid_dim_cases {
        assert!(
            matches!(shape.validate(), Err(PhysicsError::InvalidDimension { .. })),
            "expected InvalidDimension for {shape:?}"
        );
    }

    // Constructor helpers produce equivalent primitives.
    assert_eq!(
        CompoundPrimitive::circle(2.0),
        CompoundPrimitive::Circle { radius: 2.0 }
    );
    assert_eq!(
        CompoundPrimitive::cuboid(2.0, 3.0),
        CompoundPrimitive::Cuboid {
            half_width: 2.0,
            half_height: 3.0
        }
    );

    // Signed-zero canonicalization across part offsets, rotations, and child data.
    let uncanonical = ColliderShape::compound(vec![
        CompoundPart::circle(1.0, Vec2::new(-0.0, -0.0)).with_rotation(-0.0),
        CompoundPart::new(CompoundPrimitive::cuboid(2.0, 1.0), Vec2::new(0.0, -0.0))
            .with_rotation(FRAC_PI_2),
    ]);
    let canon = uncanonical.canonicalized();
    canon.validate().unwrap();
    match &canon {
        ColliderShape::Compound { parts } => {
            assert_eq!(parts[0].offset.x.to_bits(), 0.0_f32.to_bits());
            assert_eq!(parts[0].offset.y.to_bits(), 0.0_f32.to_bits());
            assert_eq!(parts[0].rotation.to_bits(), 0.0_f32.to_bits());
            assert_eq!(parts[1].offset.y.to_bits(), 0.0_f32.to_bits());
            assert_eq!(parts[1].rotation, FRAC_PI_2);
        }
        other => panic!("expected compound shape, got {other:?}"),
    }
    assert_eq!(canon.canonicalized(), canon);
}

#[test]
fn compound_collider_queries_hit_all_parts_and_miss_gap() {
    let mut backend = Rapier2dBackend::new();
    let compound = ent(1);
    let wall = ent(2);
    let mut collider = ColliderDesc::circle(1.0);
    collider.shape = l_shape();
    backend
        .add_body(compound, BodyDesc::fixed(), collider)
        .unwrap();
    backend
        .add_body(
            wall,
            BodyDesc::fixed().with_position(Vec2::new(20.0, 0.0)),
            ColliderDesc::cuboid(1.0, 10.0),
        )
        .unwrap();
    backend.step();

    // Raycasts hit horizontal bar A (x=0), vertical bar B (x=2), rotated bar C
    // (x=-8), and miss the gap at x=-5.
    let ray_a = backend
        .raycast_first(
            Vec2::new(0.0, -10.0),
            Vec2::Y,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected ray hit on part A");
    assert_eq!(ray_a.entity, compound);
    assert!(
        (ray_a.distance - 9.0).abs() < 1e-3,
        "dist={}",
        ray_a.distance
    );

    let ray_b = backend
        .raycast_first(
            Vec2::new(2.0, -10.0),
            Vec2::Y,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected ray hit on part B");
    assert_eq!(ray_b.entity, compound);
    assert!(
        (ray_b.distance - 7.0).abs() < 1e-3,
        "dist={}",
        ray_b.distance
    );

    let ray_c = backend
        .raycast_first(
            Vec2::new(-8.0, -10.0),
            Vec2::Y,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected ray hit on rotated part C");
    assert_eq!(ray_c.entity, compound);
    assert!(
        (ray_c.distance - 8.0).abs() < 1e-3,
        "dist={}",
        ray_c.distance
    );

    assert!(
        backend
            .raycast(
                Vec2::new(-5.0, -10.0),
                Vec2::Y,
                20.0,
                CollisionFilter::ALL,
                false,
            )
            .is_empty(),
        "gap between compound parts must not block rays"
    );

    // Shape casts sweep a circle of radius 1 and hit each part's outer face.
    let probe = ColliderShape::Circle { radius: 1.0 };
    let cast_a = backend
        .cast_shape(
            Vec2::new(-1.0, -10.0),
            0.0,
            Vec2::Y,
            &probe,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected shape cast hit on part A");
    assert_eq!(cast_a.entity, compound);
    assert!(
        (cast_a.distance - 8.0).abs() < 1e-3,
        "dist={}",
        cast_a.distance
    );
    assert!(cast_a.normal.y < -0.9, "normal={:?}", cast_a.normal);

    let cast_b = backend
        .cast_shape(
            Vec2::new(2.0, -10.0),
            0.0,
            Vec2::Y,
            &probe,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected shape cast hit on part B");
    assert_eq!(cast_b.entity, compound);
    assert!(
        (cast_b.distance - 6.0).abs() < 1e-3,
        "dist={}",
        cast_b.distance
    );

    let cast_c = backend
        .cast_shape(
            Vec2::new(-8.0, -10.0),
            0.0,
            Vec2::Y,
            &probe,
            20.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected shape cast hit on rotated part C");
    assert_eq!(cast_c.entity, compound);
    assert!(
        (cast_c.distance - 7.0).abs() < 1e-2,
        "dist={}",
        cast_c.distance
    );

    assert!(
        backend
            .cast_shape(
                Vec2::new(-5.0, -10.0),
                0.0,
                Vec2::Y,
                &probe,
                20.0,
                CollisionFilter::ALL,
                false,
            )
            .is_none(),
        "gap between compound parts must not block shape casts"
    );

    // Overlap queries see the compound union and miss outside all parts.
    let hits = backend.overlap_shape(
        Vec2::new(2.0, 2.5),
        0.0,
        &ColliderShape::Circle { radius: 0.5 },
        CollisionFilter::ALL,
        false,
    );
    assert!(hits.iter().any(|hit| hit.entity == compound));
    let misses = backend.overlap_shape(
        Vec2::new(-5.0, 0.0),
        0.0,
        &ColliderShape::Circle { radius: 1.0 },
        CollisionFilter::ALL,
        false,
    );
    assert!(misses.is_empty());

    // Compound shapes also work as the swept query shape.
    let query = ColliderShape::compound(vec![CompoundPart::cuboid(2.0, 1.0, Vec2::ZERO)]);
    let cast_compound = backend
        .cast_shape(
            Vec2::new(10.0, 0.0),
            0.0,
            Vec2::X,
            &query,
            30.0,
            CollisionFilter::ALL,
            false,
        )
        .expect("expected compound query shape to hit wall");
    assert_eq!(cast_compound.entity, wall);
    assert!(
        (cast_compound.distance - 7.0).abs() < 1e-2,
        "dist={}",
        cast_compound.distance
    );

    // Dynamic body collides with the compound collider instead of tunneling.
    let mover = ent(3);
    backend
        .add_body(
            mover,
            BodyDesc::dynamic()
                .with_position(Vec2::new(0.0, -5.0))
                .with_velocity(Vec2::new(0.0, 60.0)),
            ColliderDesc::circle(1.0),
        )
        .unwrap();
    for _ in 0..60 {
        backend.step();
    }
    let mover_pos = backend.body_state(mover).unwrap().position;
    assert!(
        (-2.1..=-1.5).contains(&mover_pos.y),
        "dynamic body should rest on compound part A, got {mover_pos:?}"
    );
}

#[test]
fn max_slope_blocks_steep_slopes_and_allows_walkable_ones() {
    let mut backend = Rapier2dBackend::new();
    // 30-degree walkable ramp on the right.
    backend
        .add_body(
            ent(1),
            BodyDesc::fixed()
                .with_position(Vec2::new(20.0, 10.0))
                .with_rotation(-FRAC_PI_6),
            ColliderDesc::cuboid(20.0, 2.0),
        )
        .unwrap();
    // 60-degree steep slope on the left.
    backend
        .add_body(
            ent(2),
            BodyDesc::fixed()
                .with_position(Vec2::new(-20.0, 10.0))
                .with_rotation(FRAC_PI_3),
            ColliderDesc::cuboid(20.0, 2.0),
        )
        .unwrap();
    backend.step();

    assert_eq!(MoveAndSlideConfig::default().max_slope, FRAC_PI_4);
    let cfg = MoveAndSlideConfig::default().with_max_slope(FRAC_PI_4);
    let ctrl = KinematicCharacterController2D::new(ColliderShape::Circle { radius: 2.0 }, cfg);

    let walkable = ctrl
        .move_and_slide(&backend, Vec2::new(15.0, 2.0), 0.0, Vec2::new(4.0, 4.0))
        .unwrap();
    assert!(walkable.grounded);
    assert!(!walkable.hit_wall);

    // Walking horizontally into the steep 60-degree slope must not climb it.
    let start = Vec2::new(-18.0, 4.0);
    let steep = ctrl
        .move_and_slide(&backend, start, 0.0, Vec2::new(-4.0, 0.0))
        .unwrap();
    assert!(steep.hit_wall);
    assert!(!steep.grounded);
    assert!(
        steep.position.y >= start.y - 0.05,
        "horizontal walk into steep slope climbed: start={start:?}, end={:?}",
        steep.position
    );

    let bad = KinematicCharacterController2D::new(
        ColliderShape::Circle { radius: 2.0 },
        MoveAndSlideConfig::default().with_max_slope(4.0),
    );
    assert!(matches!(
        bad.move_and_slide(&backend, Vec2::ZERO, 0.0, Vec2::X),
        Err(PhysicsError::InvalidDimension { .. })
    ));
}

#[test]
fn one_way_platform_passes_upward_and_blocks_landing_from_above() {
    let mut backend = Rapier2dBackend::new();
    let platform = ent(1);
    backend
        .add_one_way_body(platform, BodyDesc::fixed(), ColliderDesc::cuboid(10.0, 0.5))
        .unwrap();
    assert!(backend.is_one_way_platform(platform));
    assert!(!backend.is_one_way_platform(ent(99)));
    assert!(matches!(
        backend.set_one_way_platform(ent(99), true),
        Err(PhysicsError::UnknownEntity(k)) if k == ent(99)
    ));
    backend.step();

    let ctrl = KinematicCharacterController2D::new(
        ColliderShape::Circle { radius: 1.0 },
        MoveAndSlideConfig::default(),
    );

    // Jumping upward from below passes through the platform (bottom at y=0.5,
    // top at y=-0.5 for the fixed body centered at the origin).
    let jump = ctrl
        .move_and_slide(&backend, Vec2::new(0.0, 4.0), 0.0, Vec2::new(0.0, -6.0))
        .unwrap();
    assert!(
        (jump.position.y + 2.0).abs() < 1e-3,
        "upward motion should pass through one-way platform: {:?}",
        jump.position
    );
    assert!(!jump.grounded);
    assert!(!jump.hit_wall);
    assert!(!jump.hit_ceiling);

    // Falling from above lands on the top surface (y=-0.5) minus radius and skin.
    let landing = ctrl
        .move_and_slide(&backend, Vec2::new(0.0, -4.0), 0.0, Vec2::new(0.0, 6.0))
        .unwrap();
    assert!(landing.grounded, "expected landing on one-way top surface");
    assert!(!landing.hit_wall);
    assert!(!landing.hit_ceiling);
    assert!(
        landing.position.y <= -1.5 && landing.position.y >= -1.6,
        "landing should stop just above top face: {:?}",
        landing.position
    );
    assert_eq!(landing.hits.len(), 1);
    assert_eq!(landing.hits[0].entity, platform);
    assert!(landing.hits[0].normal.y < -0.9);

    // Standing/sliding horizontally on top stays grounded and moves freely.
    let slide = ctrl
        .move_and_slide(
            &backend,
            Vec2::new(0.0, landing.position.y),
            0.0,
            Vec2::new(3.0, 0.0),
        )
        .unwrap();
    assert!((slide.position.x - 3.0).abs() < 1e-3);
    assert!(
        (slide.position.y - landing.position.y).abs() < 1e-3,
        "sliding along one-way top must not sink: {:?}",
        slide.position
    );

    // Sweeping sideways below the platform does not block.
    let under = ctrl
        .move_and_slide(&backend, Vec2::new(-6.0, 2.5), 0.0, Vec2::new(12.0, 0.0))
        .unwrap();
    assert!((under.position.x - 6.0).abs() < 1e-3);
    assert!((under.position.y - 2.5).abs() < 1e-3);
    assert!(!under.hit_wall && !under.grounded);

    // Sweeping sideways through the platform's side also passes through.
    let through_side = ctrl
        .move_and_slide(&backend, Vec2::new(-12.0, 0.0), 0.0, Vec2::new(24.0, 0.0))
        .unwrap();
    assert!(
        (through_side.position.x - 12.0).abs() < 1e-3,
        "side approach should pass through one-way platform: {:?}",
        through_side.position
    );
    assert!(!through_side.hit_wall);

    // Starting embedded in a one-way platform does not depenetrate it away.
    let embedded = ctrl
        .move_and_slide(&backend, Vec2::ZERO, 0.0, Vec2::ZERO)
        .unwrap();
    assert_eq!(embedded.depenetration_iters, 0);
    assert_eq!(embedded.position, Vec2::ZERO);

    // Clearing the one-way flag restores ordinary solid blocking.
    backend.set_one_way_platform(platform, false).unwrap();
    assert!(!backend.is_one_way_platform(platform));
    let blocked = ctrl
        .move_and_slide(&backend, Vec2::new(0.0, 4.0), 0.0, Vec2::new(0.0, -6.0))
        .unwrap();
    assert!(blocked.hit_ceiling);
    assert!(
        blocked.position.y > 1.5,
        "solid platform should block from below: {:?}",
        blocked.position
    );
}

#[test]
fn one_way_metadata_survives_snapshot_and_remove_cleanup() {
    let platform = ent(1);
    let mut world = Rapier2dBackend::new();
    world
        .add_one_way_body(platform, BodyDesc::fixed(), ColliderDesc::cuboid(5.0, 0.5))
        .unwrap();
    world.step();

    // Worlds without one-way metadata keep the original v1 snapshot format.
    let plain = Rapier2dBackend::new();
    let plain_snap = plain.snapshot_bytes().unwrap();
    assert_eq!(
        u16::from_le_bytes([plain_snap[4], plain_snap[5]]),
        SNAPSHOT_VERSION
    );

    let snap = world.snapshot_bytes().unwrap();
    assert_eq!(u16::from_le_bytes([snap[4], snap[5]]), SNAPSHOT_VERSION + 1);
    let mut restored = Rapier2dBackend::new();
    restored.restore_bytes(&snap).unwrap();
    assert!(restored.is_one_way_platform(platform));
    assert_eq!(restored.state_hash().unwrap(), world.state_hash().unwrap());

    // Removing the body clears one-way metadata.
    world.remove_body(platform).unwrap();
    assert!(!world.is_one_way_platform(platform));
}
