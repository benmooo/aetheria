use core::f32::consts::{FRAC_PI_4, FRAC_PI_6};

use aetheria_math::Vec2;
use aetheria_physics::{
    BodyDesc, ColliderDesc, ColliderShape, CollisionFilter, EntityKey, JointDesc, JointId,
    JointMotorDesc, KinematicCharacterController2D, MoveAndSlideConfig, PhysicsBackend,
    PhysicsError, Rapier2dBackend,
};

fn ent(index: u32) -> EntityKey {
    EntityKey::from_parts(index, 1)
}

#[test]
fn char_controller_floor_wall_ceiling_and_corner_slide() {
    let mut backend = Rapier2dBackend::new();
    // Y-down world: floor at y = 20 (top face at y = 15), ceiling at y = -20 (bottom at y = -15), right wall at x = 20 (left face at x = 15).
    backend
        .add_body(
            ent(1),
            BodyDesc::fixed().with_position(Vec2::new(0.0, 20.0)),
            ColliderDesc::cuboid(50.0, 5.0),
        )
        .unwrap();
    backend
        .add_body(
            ent(2),
            BodyDesc::fixed().with_position(Vec2::new(0.0, -20.0)),
            ColliderDesc::cuboid(50.0, 5.0),
        )
        .unwrap();
    backend
        .add_body(
            ent(3),
            BodyDesc::fixed().with_position(Vec2::new(20.0, 0.0)),
            ColliderDesc::cuboid(5.0, 50.0),
        )
        .unwrap();
    backend.step();

    let ctrl = KinematicCharacterController2D::with_shape(ColliderShape::Circle { radius: 2.0 });

    // Free move in open space with -0.0 inputs produces canonical +0.0 zeros.
    let free = ctrl
        .move_and_slide(&backend, Vec2::new(-0.0, -0.0), -0.0, Vec2::new(-5.0, -0.0))
        .unwrap();
    assert_eq!(free.position, Vec2::new(-5.0, 0.0));
    assert_eq!(free.position.y.to_bits(), 0.0_f32.to_bits());
    assert_eq!(free.remaining_motion.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(free.remaining_motion.y.to_bits(), 0.0_f32.to_bits());
    assert!(!free.grounded && !free.hit_wall && !free.hit_ceiling);

    // Move down-right onto floor: lands near y = 13 - skin_width and slides horizontally along +X.
    let floor_slide = ctrl
        .move_and_slide(&backend, Vec2::new(0.0, 10.0), 0.0, Vec2::new(6.0, 5.0))
        .unwrap();
    assert!(floor_slide.grounded);
    assert!(!floor_slide.hit_ceiling);
    assert!(!floor_slide.hit_wall);
    assert!(
        (floor_slide.position.x - 6.0).abs() < 0.1,
        "pos={:?}",
        floor_slide.position
    );
    assert!(
        floor_slide.position.y <= 13.0 && floor_slide.position.y >= 12.9,
        "pos={:?}",
        floor_slide.position
    );

    // Move up-right into ceiling: sets hit_ceiling and slides along +X.
    let ceil_slide = ctrl
        .move_and_slide(&backend, Vec2::new(0.0, -10.0), 0.0, Vec2::new(4.0, -5.0))
        .unwrap();
    assert!(ceil_slide.hit_ceiling);
    assert!(!ceil_slide.grounded);
    assert!(
        (ceil_slide.position.x - 4.0).abs() < 0.1,
        "pos={:?}",
        ceil_slide.position
    );
    assert!(
        ceil_slide.position.y >= -13.0 && ceil_slide.position.y <= -12.9,
        "pos={:?}",
        ceil_slide.position
    );

    // Move diagonally into floor+wall corner: hits both floor and right wall cleanly.
    let corner = ctrl
        .move_and_slide(&backend, Vec2::new(10.0, 10.0), 0.0, Vec2::new(8.0, 8.0))
        .unwrap();
    assert!(corner.grounded);
    assert!(corner.hit_wall);
    assert!(corner.slides_used >= 2);
    assert!(corner.position.x <= 13.0 && corner.position.y <= 13.0);
}

#[test]
fn char_controller_slope_limit_depenetration_and_sensors() {
    let mut backend = Rapier2dBackend::new();
    // 30-degree walkable ramp (normal tilts 30 deg from -Y -> dot(up) = cos(30 deg) > cos(45 deg)).
    backend
        .add_body(
            ent(1),
            BodyDesc::fixed()
                .with_position(Vec2::new(20.0, 10.0))
                .with_rotation(-FRAC_PI_6),
            ColliderDesc::cuboid(20.0, 2.0),
        )
        .unwrap();
    // 60-degree steep wall/ramp at x = -20 (rotation = 60 deg = PI/3).
    backend
        .add_body(
            ent(2),
            BodyDesc::fixed()
                .with_position(Vec2::new(-20.0, 10.0))
                .with_rotation(core::f32::consts::FRAC_PI_3),
            ColliderDesc::cuboid(20.0, 2.0),
        )
        .unwrap();
    // Sensor block near origin.
    backend
        .add_body(
            ent(3),
            BodyDesc::fixed().with_position(Vec2::new(0.0, -30.0)),
            ColliderDesc::cuboid(3.0, 3.0).sensor(true),
        )
        .unwrap();
    // Solid block at (50, 0) for depenetration test.
    backend
        .add_body(
            ent(4),
            BodyDesc::fixed().with_position(Vec2::new(50.0, 0.0)),
            ColliderDesc::cuboid(5.0, 5.0),
        )
        .unwrap();
    backend.step();

    let ctrl = KinematicCharacterController2D::new(
        ColliderShape::Circle { radius: 2.0 },
        MoveAndSlideConfig {
            max_slope_angle: FRAC_PI_4,
            ..MoveAndSlideConfig::default()
        },
    );

    // Walking right and slightly down onto the 30 deg ramp registers grounded and climbs.
    let walkable = ctrl
        .move_and_slide(&backend, Vec2::new(15.0, 2.0), 0.0, Vec2::new(4.0, 4.0))
        .unwrap();
    assert!(walkable.grounded, "expected grounded on 30-deg slope");
    assert!(!walkable.hit_wall);

    // Walking left and slightly down into the 60 deg steep slope registers hit_wall (not grounded) and blocks upward climb.
    let start_steep = Vec2::new(-18.0, 4.0);
    let steep = ctrl
        .move_and_slide(&backend, start_steep, 0.0, Vec2::new(-4.0, 0.5))
        .unwrap();
    assert!(steep.hit_wall, "expected hit_wall on 60-deg slope");
    assert!(!steep.grounded, "60-deg slope must exceed 45-deg limit");
    assert!(
        steep.position.y >= start_steep.y - 0.05,
        "must not climb unwalkable steep slope: start={start_steep:?}, end={:?}",
        steep.position
    );

    // Depenetration: start embedded near left edge of block at x = 50 (left face at 45, circle radius 2 -> overlap at x = 43.2).
    let depen = ctrl
        .move_and_slide(&backend, Vec2::new(43.2, 0.0), 0.0, Vec2::ZERO)
        .unwrap();
    assert!(depen.depenetration_iters >= 1);
    assert!(
        depen.position.x <= 43.05,
        "expected push-out from block, got {:?}",
        depen.position
    );

    // Sensor filtering: ignored by default, blocking when include_sensors = true.
    let pass_sensor = ctrl
        .move_and_slide(&backend, Vec2::new(-8.0, -30.0), 0.0, Vec2::new(16.0, 0.0))
        .unwrap();
    assert!((pass_sensor.position.x - 8.0).abs() < 1e-4);

    let mut sensor_ctrl = ctrl;
    sensor_ctrl.config.include_sensors = true;
    let hit_sensor = sensor_ctrl
        .move_and_slide(&backend, Vec2::new(-8.0, -30.0), 0.0, Vec2::new(16.0, 0.0))
        .unwrap();
    assert!(hit_sensor.hit_wall);
    assert!(hit_sensor.position.x < -4.5);
}

#[test]
fn char_controller_validation_rejects_invalid_inputs_and_configs() {
    let backend = Rapier2dBackend::new();
    let ctrl = KinematicCharacterController2D::with_shape(ColliderShape::Circle { radius: 2.0 });

    assert!(matches!(
        ctrl.move_and_slide(&backend, Vec2::new(f32::NAN, 0.0), 0.0, Vec2::X),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        ctrl.move_and_slide(&backend, Vec2::ZERO, f32::INFINITY, Vec2::X),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        ctrl.move_and_slide(&backend, Vec2::ZERO, 0.0, Vec2::new(0.0, f32::NEG_INFINITY)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));

    let bad_configs = [
        MoveAndSlideConfig {
            up_direction: Vec2::ZERO,
            ..MoveAndSlideConfig::default()
        },
        MoveAndSlideConfig {
            max_slides: 0,
            ..MoveAndSlideConfig::default()
        },
        MoveAndSlideConfig {
            skin_width: -0.1,
            ..MoveAndSlideConfig::default()
        },
        MoveAndSlideConfig {
            max_slope_angle: 4.0,
            ..MoveAndSlideConfig::default()
        },
    ];
    for cfg in bad_configs {
        let bad_ctrl =
            KinematicCharacterController2D::new(ColliderShape::Circle { radius: 2.0 }, cfg);
        assert!(matches!(
            bad_ctrl.move_and_slide(&backend, Vec2::ZERO, 0.0, Vec2::X),
            Err(PhysicsError::InvalidDimension { .. })
        ));
    }

    let _ = CollisionFilter::ALL;
}

#[test]
fn joint_motors_drive_revolute_and_prismatic_and_preserve_snapshot_determinism() {
    fn build_motor_world() -> (Rapier2dBackend, JointId, JointId) {
        let mut world = Rapier2dBackend::new();
        let anchor_rev = ent(1);
        let arm = ent(2);
        let anchor_pris = ent(3);
        let slider = ent(4);

        world
            .add_body(
                anchor_rev,
                BodyDesc::fixed().with_position(Vec2::ZERO),
                ColliderDesc::circle(1.0).with_filter(CollisionFilter::NONE),
            )
            .unwrap();
        world
            .add_body(
                arm,
                BodyDesc::dynamic()
                    .with_position(Vec2::new(5.0, 0.0))
                    .with_lock_rotation(false),
                ColliderDesc::circle(1.0).with_filter(CollisionFilter::NONE),
            )
            .unwrap();
        let rev = world
            .add_joint(
                anchor_rev,
                arm,
                JointDesc::Revolute {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::new(-5.0, 0.0),
                    limits: None,
                },
            )
            .unwrap();

        world
            .add_body(
                anchor_pris,
                BodyDesc::fixed().with_position(Vec2::new(0.0, 30.0)),
                ColliderDesc::circle(1.0).with_filter(CollisionFilter::NONE),
            )
            .unwrap();
        world
            .add_body(
                slider,
                BodyDesc::dynamic().with_position(Vec2::new(0.0, 30.0)),
                ColliderDesc::circle(1.0).with_filter(CollisionFilter::NONE),
            )
            .unwrap();
        let pris = world
            .add_joint(
                anchor_pris,
                slider,
                JointDesc::Prismatic {
                    local_anchor_a: Vec2::ZERO,
                    local_anchor_b: Vec2::ZERO,
                    axis: Vec2::X,
                    limits: Some([-20.0, 20.0]),
                },
            )
            .unwrap();

        world
            .set_joint_motor(rev, JointMotorDesc::velocity(4.0, 25.0, 500.0))
            .unwrap();
        world
            .set_joint_motor(
                pris,
                JointMotorDesc::position(10.0, 80.0, 12.0, 1000.0).canonicalized(),
            )
            .unwrap();

        (world, rev, pris)
    }

    let (mut world_a, _rev_a, _pris_a) = build_motor_world();
    let (mut world_b, _rev_b, _pris_b) = build_motor_world();

    for _ in 0..60 {
        world_a.step();
        world_b.step();
    }

    let arm_state = world_a.body_state(ent(2)).unwrap();
    assert!(
        arm_state.angular_velocity > 1.0 && arm_state.rotation.abs() > 0.2,
        "revolute motor should spin arm: {:?}",
        arm_state
    );
    let slider_state = world_a.body_state(ent(4)).unwrap();
    assert!(
        slider_state.position.x > 2.0,
        "prismatic motor should pull slider toward target_pos=10: {:?}",
        slider_state
    );
    assert_eq!(world_a.state_hash().unwrap(), world_b.state_hash().unwrap());

    // Snapshot & restore keeps motor state identically deterministic.
    let snap = world_a.snapshot_bytes().unwrap();
    let mut restored = Rapier2dBackend::new();
    restored.restore_bytes(&snap).unwrap();
    assert_eq!(
        restored.state_hash().unwrap(),
        world_a.state_hash().unwrap()
    );
    for _ in 0..20 {
        world_a.step();
        restored.step();
    }
    assert_eq!(
        restored.state_hash().unwrap(),
        world_a.state_hash().unwrap()
    );
}

#[test]
fn joint_motor_validation_and_unsupported_joint_errors() {
    let mut world = Rapier2dBackend::new();
    let a = ent(1);
    let b = ent(2);
    world
        .add_body(a, BodyDesc::fixed(), ColliderDesc::circle(1.0))
        .unwrap();
    world
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::new(5.0, 0.0)),
            ColliderDesc::circle(1.0),
        )
        .unwrap();

    let fixed = world
        .add_joint(
            a,
            b,
            JointDesc::Fixed {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::new(-5.0, 0.0),
            },
        )
        .unwrap();
    let rope = world
        .add_joint(
            a,
            b,
            JointDesc::Rope {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
                max_distance: 10.0,
            },
        )
        .unwrap();
    let spring = world
        .add_joint(
            a,
            b,
            JointDesc::Spring {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::ZERO,
                rest_length: 5.0,
                stiffness: 10.0,
                damping: 1.0,
            },
        )
        .unwrap();

    let valid_motor = JointMotorDesc::new(-0.0, -0.0, 10.0, 2.0, 100.0);
    assert_eq!(
        valid_motor.canonicalized().target_pos.to_bits(),
        0.0_f32.to_bits()
    );
    assert_eq!(
        valid_motor.canonicalized().target_vel.to_bits(),
        0.0_f32.to_bits()
    );

    for unsupported in [fixed, rope, spring] {
        assert!(matches!(
            world.set_joint_motor(unsupported, valid_motor),
            Err(PhysicsError::JointError(_))
        ));
    }

    let unknown = JointId::from_parts(999, 1);
    assert!(matches!(
        world.set_joint_motor(unknown, valid_motor),
        Err(PhysicsError::JointError(_))
    ));

    let rev = world
        .add_joint(
            a,
            b,
            JointDesc::Revolute {
                local_anchor_a: Vec2::ZERO,
                local_anchor_b: Vec2::new(-5.0, 0.0),
                limits: None,
            },
        )
        .unwrap();

    assert!(matches!(
        world.set_joint_motor(rev, JointMotorDesc::new(f32::NAN, 0.0, 0.0, 1.0, 10.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        world.set_joint_motor(rev, JointMotorDesc::new(0.0, f32::INFINITY, 0.0, 1.0, 10.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        world.set_joint_motor(rev, JointMotorDesc::new(0.0, 0.0, -1.0, 1.0, 10.0)),
        Err(PhysicsError::JointError(_))
    ));
    assert!(matches!(
        world.set_joint_motor(rev, JointMotorDesc::new(0.0, 0.0, 0.0, -1.0, 10.0)),
        Err(PhysicsError::JointError(_))
    ));
    assert!(matches!(
        world.set_joint_motor(rev, JointMotorDesc::new(0.0, 0.0, 0.0, 1.0, -5.0)),
        Err(PhysicsError::JointError(_))
    ));
}
