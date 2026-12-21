use aetheria_math::{DT_SECS, Vec2};
use aetheria_physics::{
    BodyDesc, BodyKind, ColliderDesc, ColliderShape, CollisionEventKind, CollisionFilter,
    EntityKey, PhysicsBackend, PhysicsError, Rapier2dBackend, SNAPSHOT_MAGIC, crate_name,
};

const LAYER_WALL: u32 = 1 << 0;
const LAYER_PLAYER: u32 = 1 << 1;
const LAYER_ENEMY: u32 = 1 << 2;
const LAYER_PROJECTILE: u32 = 1 << 3;
const LAYER_SENSOR: u32 = 1 << 4;

fn ent(index: u32) -> EntityKey {
    EntityKey::from_parts(index, 1)
}

#[test]
fn wiring_and_world_defaults() {
    assert_eq!(crate_name(), "aetheria-physics");
    let backend = Rapier2dBackend::new();
    assert_eq!(backend.dt(), DT_SECS);
    assert_eq!(backend.tick(), 0);
    assert_eq!(backend.gravity(), Vec2::ZERO);
    assert_eq!(backend.body_count(), 0);
}

#[test]
fn entity_key_ordering_matches_index_then_gen() {
    let a = EntityKey::from_parts(1, 1);
    let b = EntityKey::from_parts(1, 2);
    let c = EntityKey::from_parts(2, 1);
    assert!(a < b);
    assert!(b < c);
    assert_eq!(b.index(), 1);
    assert_eq!(b.generation(), 2);
    assert_eq!(format!("{b}"), "e1@2");
}

#[test]
fn validates_non_finite_and_invalid_dimensions() {
    let mut backend = Rapier2dBackend::new();
    let e = ent(1);

    assert!(matches!(
        backend.add_body(
            e,
            BodyDesc::dynamic().with_position(Vec2::new(f32::NAN, 0.0)),
            ColliderDesc::circle(4.0),
        ),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        backend.add_body(
            e,
            BodyDesc::dynamic().with_velocity(Vec2::new(0.0, f32::INFINITY)),
            ColliderDesc::circle(4.0),
        ),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        backend.add_body(e, BodyDesc::dynamic(), ColliderDesc::circle(0.0)),
        Err(PhysicsError::InvalidDimension { .. })
    ));
    assert!(matches!(
        backend.add_body(e, BodyDesc::dynamic(), ColliderDesc::cuboid(4.0, -1.0)),
        Err(PhysicsError::InvalidDimension { .. })
    ));

    backend
        .add_body(e, BodyDesc::dynamic(), ColliderDesc::circle(4.0))
        .unwrap();
    assert!(matches!(
        backend.add_body(e, BodyDesc::dynamic(), ColliderDesc::circle(4.0)),
        Err(PhysicsError::DuplicateEntity(k)) if k == e
    ));
    assert!(matches!(
        backend.set_linear_velocity(e, Vec2::new(f32::NEG_INFINITY, 0.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        backend.apply_impulse(e, Vec2::new(0.0, f32::NAN)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        backend.set_position(e, Vec2::new(f32::NAN, 0.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        backend.set_kinematic_next_position(e, Vec2::new(f32::INFINITY, 0.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
}

#[test]
fn signed_zero_inputs_are_normalized() {
    let mut backend = Rapier2dBackend::new();
    let e = ent(1);
    backend
        .add_body(
            e,
            BodyDesc::dynamic()
                .with_position(Vec2::new(-0.0, -0.0))
                .with_velocity(Vec2::new(-0.0, -0.0)),
            ColliderDesc::circle(5.0),
        )
        .unwrap();
    let state = backend.body_state(e).unwrap();
    assert_eq!(state.position.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(state.position.y.to_bits(), 0.0_f32.to_bits());
    assert_eq!(state.linear_velocity.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(state.linear_velocity.y.to_bits(), 0.0_f32.to_bits());
    assert_eq!(state.rotation.to_bits(), 0.0_f32.to_bits());
}

#[test]
fn y_down_zero_gravity_motion_and_kinematic_body() {
    let mut backend = Rapier2dBackend::new();
    let player = ent(1);
    let platform = ent(2);

    backend
        .add_body(
            player,
            BodyDesc::dynamic()
                .with_position(Vec2::new(16.0, 16.0))
                .with_velocity(Vec2::new(60.0, 120.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();
    backend
        .add_body(
            platform,
            BodyDesc::kinematic().with_position(Vec2::new(100.0, 100.0)),
            ColliderDesc::cuboid(8.0, 8.0),
        )
        .unwrap();

    backend
        .set_kinematic_next_position(platform, Vec2::new(102.0, 104.0))
        .unwrap();

    for _ in 0..60 {
        backend.step();
    }

    let p = backend.body_state(player).unwrap();
    // +X East, +Y South, zero gravity drift
    assert!((p.position.x - 76.0).abs() < 0.05, "x={}", p.position.x);
    assert!((p.position.y - 136.0).abs() < 0.05, "y={}", p.position.y);

    let k = backend.body_state(platform).unwrap();
    assert!((k.position.x - 102.0).abs() < 0.01);
    assert!((k.position.y - 104.0).abs() < 0.01);
}

#[test]
fn collision_and_sensor_events_are_sorted_canonically_with_depth_and_normal() {
    let mut backend = Rapier2dBackend::new();
    // Insert wall with larger EntityKey than player to verify canonical entity_a <= entity_b ordering.
    let player = ent(2);
    let wall = ent(10);
    let sensor = ent(5);

    backend
        .add_body(
            wall,
            BodyDesc::fixed().with_position(Vec2::new(64.0, 32.0)),
            ColliderDesc::cuboid(8.0, 32.0).with_filter(CollisionFilter::new(
                LAYER_WALL,
                LAYER_PLAYER | LAYER_ENEMY | LAYER_PROJECTILE,
            )),
        )
        .unwrap();
    backend
        .add_body(
            sensor,
            BodyDesc::fixed().with_position(Vec2::new(34.0, 32.0)),
            ColliderDesc::cuboid(4.0, 16.0)
                .sensor(true)
                .with_filter(CollisionFilter::new(LAYER_SENSOR, LAYER_PLAYER)),
        )
        .unwrap();
    backend
        .add_body(
            player,
            BodyDesc::dynamic()
                .with_position(Vec2::new(20.0, 32.0))
                .with_velocity(Vec2::new(180.0, 0.0))
                .with_ccd(true),
            ColliderDesc::circle(6.0).with_filter(CollisionFilter::new(
                LAYER_PLAYER,
                LAYER_WALL | LAYER_SENSOR,
            )),
        )
        .unwrap();

    let mut saw_sensor_enter = false;
    let mut saw_sensor_exit = false;
    let mut saw_contact_start = false;
    let mut saw_contact_active = false;

    for _ in 0..45 {
        let events = backend.step();
        // Verify strict canonical sorting on every single tick.
        for pair in events.windows(2) {
            assert!(
                pair[0].sort_key() < pair[1].sort_key(),
                "events out of canonical order: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
        for ev in events {
            assert!(ev.entity_a <= ev.entity_b);
            match ev.kind {
                CollisionEventKind::SensorEntered => {
                    saw_sensor_enter = true;
                    assert_eq!((ev.entity_a, ev.entity_b), (player, sensor));
                }
                CollisionEventKind::SensorExited => {
                    saw_sensor_exit = true;
                    assert_eq!((ev.entity_a, ev.entity_b), (player, sensor));
                }
                CollisionEventKind::ContactStarted => {
                    saw_contact_start = true;
                    assert_eq!((ev.entity_a, ev.entity_b), (player, wall));
                }
                CollisionEventKind::ContactActive => {
                    saw_contact_active = true;
                    assert_eq!((ev.entity_a, ev.entity_b), (player, wall));
                    assert!(ev.penetration_depth >= 0.0);
                    assert!(ev.penetration_depth <= 1.0, "no_wall_tunneling violated");
                    assert!(ev.normal.length() > 0.5, "expected unit contact normal");
                }
                CollisionEventKind::ContactStopped => {}
            }
        }
    }

    assert!(saw_sensor_enter, "expected SensorEntered event");
    assert!(saw_sensor_exit, "expected SensorExited event");
    assert!(saw_contact_start, "expected ContactStarted event");
    assert!(saw_contact_active, "expected ContactActive event");
}

#[test]
fn raycast_and_overlap_sorted_canonically_and_respect_filters() {
    let mut backend = Rapier2dBackend::new();
    let e_far = ent(1);
    let e_mid_a = ent(5);
    let e_mid_b = ent(3);
    let e_sensor = ent(2);

    // Two colliders at the exact same distance from (0, 0) along +X/+Y?
    // For raycast along +X, place two identical enemies overlapping at x = 40 to test tie-breaking by entity_id.
    backend
        .add_body(
            e_mid_a,
            BodyDesc::fixed().with_position(Vec2::new(40.0, 0.0)),
            ColliderDesc::cuboid(4.0, 10.0)
                .with_filter(CollisionFilter::new(LAYER_ENEMY, LAYER_PLAYER)),
        )
        .unwrap();
    backend
        .add_body(
            e_mid_b,
            BodyDesc::fixed().with_position(Vec2::new(40.0, 0.0)),
            ColliderDesc::cuboid(4.0, 10.0)
                .with_filter(CollisionFilter::new(LAYER_ENEMY, LAYER_PLAYER)),
        )
        .unwrap();
    backend
        .add_body(
            e_sensor,
            BodyDesc::fixed().with_position(Vec2::new(20.0, 0.0)),
            ColliderDesc::cuboid(4.0, 10.0)
                .sensor(true)
                .with_filter(CollisionFilter::new(LAYER_SENSOR, LAYER_PLAYER)),
        )
        .unwrap();
    backend
        .add_body(
            e_far,
            BodyDesc::fixed().with_position(Vec2::new(80.0, 0.0)),
            ColliderDesc::cuboid(4.0, 10.0)
                .with_filter(CollisionFilter::new(LAYER_WALL, LAYER_PLAYER)),
        )
        .unwrap();

    // Step once to populate broad-phase BVH.
    backend.step();

    // Exclude sensors.
    let all_solid = backend.raycast(
        Vec2::ZERO,
        Vec2::X,
        120.0,
        CollisionFilter::new(LAYER_PLAYER, LAYER_ENEMY | LAYER_WALL | LAYER_SENSOR),
        false,
    );
    let ids: Vec<EntityKey> = all_solid.iter().map(|h| h.entity).collect();
    assert_eq!(ids, vec![e_mid_b, e_mid_a, e_far]);

    // Include sensors.
    let with_sensor = backend.raycast(
        Vec2::ZERO,
        Vec2::X,
        120.0,
        CollisionFilter::new(LAYER_PLAYER, LAYER_ENEMY | LAYER_WALL | LAYER_SENSOR),
        true,
    );
    assert_eq!(with_sensor.first().unwrap().entity, e_sensor);
    assert!(with_sensor.first().unwrap().is_sensor);

    // Filter only wall.
    let wall_only = backend.raycast_first(
        Vec2::ZERO,
        Vec2::X,
        120.0,
        CollisionFilter::new(LAYER_PLAYER, LAYER_WALL),
        false,
    );
    assert_eq!(wall_only.unwrap().entity, e_far);

    // Overlap query tie-breaking by (distance_bits, entity_id).
    let overlaps = backend.overlap_shape(
        Vec2::new(40.0, 0.0),
        0.0,
        &ColliderShape::Circle { radius: 8.0 },
        CollisionFilter::new(LAYER_PLAYER, LAYER_ENEMY),
        false,
    );
    let overlap_ids: Vec<EntityKey> = overlaps.iter().map(|h| h.entity).collect();
    assert_eq!(overlap_ids, vec![e_mid_b, e_mid_a]);
}

#[test]
fn ccd_projectile_does_not_tunnel_thin_wall() {
    let mut backend = Rapier2dBackend::new();
    let wall = ent(1);
    let projectile = ent(2);

    // Thin vertical wall at x = 60, half-width = 1.0 (2 units thick).
    backend
        .add_body(
            wall,
            BodyDesc::fixed().with_position(Vec2::new(60.0, 0.0)),
            ColliderDesc::cuboid(1.0, 40.0),
        )
        .unwrap();
    // Very fast projectile: 2400 units/sec = 40 units per tick (20x wall thickness!).
    backend
        .add_body(
            projectile,
            BodyDesc::dynamic()
                .with_position(Vec2::new(10.0, 0.0))
                .with_velocity(Vec2::new(2400.0, 0.0))
                .with_ccd(true),
            ColliderDesc::circle(2.0).with_restitution(0.2),
        )
        .unwrap();

    for _ in 0..10 {
        backend.step();
    }

    let proj_state = backend.body_state(projectile).unwrap();
    assert!(
        proj_state.position.x < 60.0,
        "CCD projectile tunneled through thin wall: x={}",
        proj_state.position.x
    );
}

#[test]
fn remove_body_cleans_up_maps_and_joints() {
    let mut backend = Rapier2dBackend::new();
    let a = ent(1);
    let b = ent(2);
    backend
        .add_body(
            a,
            BodyDesc::dynamic().with_position(Vec2::new(0.0, 0.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();
    backend
        .add_body(
            b,
            BodyDesc::dynamic().with_position(Vec2::new(10.0, 0.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();
    backend
        .add_revolute_joint(a, b, Vec2::new(5.0, 0.0), Vec2::new(-5.0, 0.0))
        .unwrap();
    assert_eq!(backend.impulse_joint_count(), 1);
    assert_eq!(backend.body_count(), 2);

    backend.remove_body(a).unwrap();
    assert!(!backend.contains_entity(a));
    assert_eq!(backend.body_count(), 1);
    assert_eq!(backend.impulse_joint_count(), 0);
    assert!(matches!(
        backend.remove_body(a),
        Err(PhysicsError::UnknownEntity(k)) if k == a
    ));
}

#[test]
fn snapshot_corruption_and_magic_checks() {
    let mut backend = Rapier2dBackend::new();
    backend
        .add_body(
            ent(1),
            BodyDesc::dynamic().with_position(Vec2::new(12.0, 34.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();
    backend.step();

    let mut snap = backend.snapshot_bytes().unwrap();
    assert_eq!(&snap[..4], &SNAPSHOT_MAGIC);

    // Flip 1 byte in the payload.
    let mid = snap.len() / 2;
    snap[mid] ^= 0x5A;
    assert!(matches!(
        backend.restore_bytes(&snap),
        Err(PhysicsError::SnapshotCorrupt(_))
    ));

    // Wrong magic.
    let mut bad_magic = backend.snapshot_bytes().unwrap();
    bad_magic[0] = b'X';
    assert!(matches!(
        backend.restore_bytes(&bad_magic),
        Err(PhysicsError::SnapshotCorrupt(_))
    ));

    // Truncated envelope.
    assert!(matches!(
        backend.restore_bytes(&[0u8; 8]),
        Err(PhysicsError::SnapshotCorrupt(_))
    ));

    // Unsupported version.
    let mut bad_ver = backend.snapshot_bytes().unwrap();
    bad_ver[4] = 99;
    bad_ver[5] = 0;
    assert!(matches!(
        backend.restore_bytes(&bad_ver),
        Err(PhysicsError::UnsupportedSnapshotVersion(99))
    ));
}

/// Builds a rich mid-collision scenario matching ADR-0002 §4.2 / §8:
/// - Room box walls (`Fixed`)
/// - Wall-sliding dynamic actor (`Dynamic` pressing diagonally into a wall)
/// - Active contact crate stack (`Dynamic` bodies actively colliding with warm-start impulses)
/// - Sleeping island pair (idle bodies allowed to sleep)
/// - Jointed pendulum/rig (`ImpulseJointSet` fixed + revolute joints)
/// - High-speed CCD projectile bouncing off thin walls (`CCDSolver`)
/// - Sensor trigger zone
fn build_mid_collision_world() -> Rapier2dBackend {
    let mut world = Rapier2dBackend::new();

    // Arena walls (Y-down room: [0, 256] x [0, 192]).
    let walls = [
        (ent(1), Vec2::new(128.0, 0.0), 128.0, 8.0),   // top
        (ent(2), Vec2::new(128.0, 192.0), 128.0, 8.0), // bottom
        (ent(3), Vec2::new(0.0, 96.0), 8.0, 96.0),     // left
        (ent(4), Vec2::new(256.0, 96.0), 8.0, 96.0),   // right
        (ent(5), Vec2::new(128.0, 96.0), 4.0, 40.0),   // thin interior divider
    ];
    for (id, pos, hw, hh) in walls {
        world
            .add_body(
                id,
                BodyDesc::fixed().with_position(pos),
                ColliderDesc::cuboid(hw, hh)
                    .with_friction(0.1)
                    .with_restitution(0.2),
            )
            .unwrap();
    }

    // Wall-sliding actor pressing diagonally into the right wall.
    world
        .add_body(
            ent(10),
            BodyDesc::dynamic()
                .with_position(Vec2::new(230.0, 40.0))
                .with_velocity(Vec2::new(140.0, 90.0))
                .with_ccd(true),
            ColliderDesc::circle(8.0)
                .with_friction(0.05)
                .with_restitution(0.0),
        )
        .unwrap();

    // Two dynamic crates actively colliding head-on (persistent contact manifold & warm-start).
    world
        .add_body(
            ent(11),
            BodyDesc::dynamic()
                .with_position(Vec2::new(48.0, 60.0))
                .with_velocity(Vec2::new(50.0, 0.0))
                .with_linear_damping(0.3),
            ColliderDesc::cuboid(10.0, 10.0)
                .with_friction(0.2)
                .with_restitution(0.1),
        )
        .unwrap();
    world
        .add_body(
            ent(12),
            BodyDesc::dynamic()
                .with_position(Vec2::new(82.0, 60.0))
                .with_velocity(Vec2::new(-50.0, 0.0))
                .with_linear_damping(0.3),
            ColliderDesc::cuboid(10.0, 10.0)
                .with_friction(0.2)
                .with_restitution(0.1),
        )
        .unwrap();

    // High-speed CCD projectile aimed across the thin interior divider.
    world
        .add_body(
            ent(13),
            BodyDesc::dynamic()
                .with_position(Vec2::new(24.0, 96.0))
                .with_velocity(Vec2::new(1500.0, 180.0))
                .with_ccd(true),
            ColliderDesc::circle(3.0)
                .with_friction(0.0)
                .with_restitution(0.95),
        )
        .unwrap();

    // Sleeping candidate body well away from collisions.
    world
        .add_body(
            ent(14),
            BodyDesc::dynamic()
                .with_position(Vec2::new(40.0, 160.0))
                .with_can_sleep(true),
            ColliderDesc::circle(6.0),
        )
        .unwrap();

    // Jointed two-body rig (revolute hinge).
    world
        .add_body(
            ent(15),
            BodyDesc::dynamic()
                .with_position(Vec2::new(180.0, 140.0))
                .with_velocity(Vec2::new(0.0, 45.0))
                .with_lock_rotation(false),
            ColliderDesc::circle(6.0),
        )
        .unwrap();
    world
        .add_body(
            ent(16),
            BodyDesc::dynamic()
                .with_position(Vec2::new(204.0, 140.0))
                .with_velocity(Vec2::new(-25.0, -40.0))
                .with_lock_rotation(false),
            ColliderDesc::circle(6.0),
        )
        .unwrap();
    world
        .add_revolute_joint(
            ent(15),
            ent(16),
            Vec2::new(12.0, 0.0),
            Vec2::new(-12.0, 0.0),
        )
        .unwrap();

    // Sensor zone covering the center corridor.
    world
        .add_body(
            ent(20),
            BodyDesc::fixed().with_position(Vec2::new(128.0, 96.0)),
            ColliderDesc::cuboid(24.0, 24.0).sensor(true),
        )
        .unwrap();

    world
}

#[test]
fn mid_collision_postcard_round_trip_matches_1000_ticks() {
    let mut reference = build_mid_collision_world();

    // Advance until we have active contacts, a live CCD projectile, and a sleeping island.
    let mut snapshot_tick = None;
    for t in 1..=120 {
        reference.step();
        if t >= 15 && reference.active_contact_pair_count() > 0 {
            // Re-push wall slider slightly if it stopped bouncing.
            let _ = reference.apply_impulse(ent(10), Vec2::new(8.0, 4.0));
            if t >= 20 {
                snapshot_tick = Some(t);
                break;
            }
        }
    }
    let snapshot_tick = snapshot_tick.expect("expected active contact within 120 ticks");
    assert!(
        reference.active_contact_pair_count() > 0,
        "snapshot must be taken mid-collision"
    );
    assert_eq!(reference.impulse_joint_count(), 1);
    assert!(reference.body_state(ent(10)).unwrap().position.is_finite());
    assert!(reference.body_state(ent(13)).unwrap().position.x < 256.0);

    let snap_bytes = reference.snapshot_bytes().unwrap();
    let hash_before = reference.state_hash().unwrap();

    // Restore into a completely fresh backend instance.
    let mut restored = Rapier2dBackend::new();
    restored.restore_bytes(&snap_bytes).unwrap();
    assert_eq!(restored.tick(), snapshot_tick);
    assert_eq!(restored.events(), reference.events());
    assert_eq!(
        restored.active_contact_pair_count(),
        reference.active_contact_pair_count()
    );
    assert_eq!(
        restored.impulse_joint_count(),
        reference.impulse_joint_count()
    );
    assert_eq!(restored.state_hash().unwrap(), hash_before);

    // Step both worlds 1,000 subsequent ticks applying identical deterministic inputs
    // to keep the wall-sliding actor pressing against the wall.
    for step_idx in 0..1_000 {
        if step_idx % 60 == 0 {
            reference
                .apply_impulse(ent(10), Vec2::new(6.0, 3.0))
                .unwrap();
            restored
                .apply_impulse(ent(10), Vec2::new(6.0, 3.0))
                .unwrap();
        }
        reference.step();
        restored.step();

        assert_eq!(
            reference.events(),
            restored.events(),
            "event mismatch at offset tick {step_idx}"
        );
        if step_idx % 100 == 0 || step_idx == 999 {
            assert_eq!(
                reference.state_hash().unwrap(),
                restored.state_hash().unwrap(),
                "BLAKE3 hash diverged at offset tick {step_idx}"
            );
        }
        // Assert no tunneling into solid walls on the wall-slider or CCD projectile.
        assert!(
            reference.max_penetration_depth() <= 1.0,
            "penetration exceeded 1.0 at offset tick {step_idx}: {}",
            reference.max_penetration_depth()
        );
    }

    assert!(reference.body_state(ent(13)).unwrap().position.is_finite());
    assert_eq!(reference.body_count(), restored.body_count());
    assert_eq!(reference.entities(), restored.entities());
    // Ensure bodies didn't escape the room bounds.
    for id in [ent(10), ent(11), ent(12), ent(13)] {
        let p = reference.body_state(id).unwrap().position;
        assert!(
            (0.0..=256.0).contains(&p.x) && (0.0..=192.0).contains(&p.y),
            "entity {id} escaped room bounds: {p:?}"
        );
    }
    assert!(BodyKind::Dynamic != BodyKind::Fixed);
}
