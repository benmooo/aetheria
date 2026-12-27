use aetheria_math::Vec2;
use aetheria_physics::{
    BodyDesc, ColliderDesc, EntityKey, PhysicsBackend, PhysicsError, Rapier2dBackend,
};

fn ent(index: u32) -> EntityKey {
    EntityKey::from_parts(index, 1)
}

fn spawn_wall_and_projectile(
    backend: &mut Rapier2dBackend,
    kinematic_wall: bool,
) -> (EntityKey, EntityKey) {
    let wall = ent(1);
    let projectile = ent(2);

    // Thin vertical barrier at x = 12.0, half-width = 0.5 (spans x = 11.5..12.5).
    // Note: in rapier2d 0.36, fast dynamic bodies always sweep Fixed colliders;
    // `enable_ccd(true)` upgrades a body to "bullet" mode so it also sweeps
    // Kinematic and Dynamic colliders (e.g. kinematic gates/walls/platforms).
    let wall_desc = if kinematic_wall {
        BodyDesc::kinematic().with_position(Vec2::new(12.0, 0.0))
    } else {
        BodyDesc::fixed().with_position(Vec2::new(12.0, 0.0))
    };
    backend
        .add_body(wall, wall_desc, ColliderDesc::cuboid(0.5, 40.0))
        .unwrap();

    // High-speed dynamic projectile at x = 10.0 moving +X at 400.0 units/sec
    // (6.67 units per 1/60s step > 6.5x the wall's 1.0-unit thickness).
    backend
        .add_body(
            projectile,
            BodyDesc::dynamic()
                .with_position(Vec2::new(10.0, 0.0))
                .with_velocity(Vec2::new(400.0, 0.0))
                .with_ccd(false),
            ColliderDesc::circle(0.5).with_restitution(0.0),
        )
        .unwrap();

    (wall, projectile)
}

#[test]
fn runtime_ccd_toggle_prevents_tunneling_and_errors_on_unknown_entity() {
    let mut no_ccd = Rapier2dBackend::new();
    let (_wall_a, proj_a) = spawn_wall_and_projectile(&mut no_ccd, true);

    assert_eq!(no_ccd.is_ccd_enabled(proj_a), Some(false));
    no_ccd.set_ccd_enabled(proj_a, false).unwrap();
    assert_eq!(no_ccd.is_ccd_enabled(proj_a), Some(false));

    // Unknown entity returns UnknownEntity error for set and None for query.
    let missing = ent(999);
    assert_eq!(no_ccd.is_ccd_enabled(missing), None);
    assert_eq!(
        no_ccd.set_ccd_enabled(missing, true),
        Err(PhysicsError::UnknownEntity(missing))
    );

    // Without bullet CCD, the projectile tunnels past the thin wall in 1 step (10 + 6.67 = 16.67 > 12.5).
    no_ccd.step();
    let state_no_ccd = no_ccd.body_state(proj_a).unwrap();
    assert!(
        state_no_ccd.position.x > 12.5,
        "expected tunneling without CCD, got x={}",
        state_no_ccd.position.x
    );

    // Identical setup with runtime set_ccd_enabled(projectile, true).
    let mut with_ccd = Rapier2dBackend::new();
    let (_wall_b, proj_b) = spawn_wall_and_projectile(&mut with_ccd, true);
    with_ccd.set_ccd_enabled(proj_b, true).unwrap();
    assert_eq!(with_ccd.is_ccd_enabled(proj_b), Some(true));

    with_ccd.step();
    let state_with_ccd = with_ccd.body_state(proj_b).unwrap();
    assert!(
        state_with_ccd.position.x < 12.0,
        "expected CCD to prevent tunneling past wall, got x={}",
        state_with_ccd.position.x
    );

    // Also test toggling CCD on mid-flight after initial spawn with CCD disabled.
    let mut mid_flight = Rapier2dBackend::new();
    let (_wall_c, proj_c) = spawn_wall_and_projectile(&mut mid_flight, true);
    mid_flight
        .set_position(proj_c, Vec2::new(3.333_333, 0.0))
        .unwrap();
    assert_eq!(mid_flight.is_ccd_enabled(proj_c), Some(false));
    mid_flight.step(); // reaches ~10.0
    mid_flight.set_ccd_enabled(proj_c, true).unwrap();
    assert_eq!(mid_flight.is_ccd_enabled(proj_c), Some(true));
    mid_flight.step();
    let state_mid = mid_flight.body_state(proj_c).unwrap();
    assert!(
        state_mid.position.x < 12.0,
        "expected runtime mid-flight CCD toggle to stop projectile at wall, got x={}",
        state_mid.position.x
    );
}

#[test]
fn ccd_state_survives_snapshot_restore_and_preserves_determinism() {
    let mut world = Rapier2dBackend::new();
    let (_wall, proj) = spawn_wall_and_projectile(&mut world, true);
    world.set_ccd_enabled(proj, true).unwrap();
    assert_eq!(world.is_ccd_enabled(proj), Some(true));

    let snap = world.snapshot_bytes().unwrap();
    let hash_before = world.state_hash().unwrap();

    // Mutate world, then restore snapshot.
    world.set_ccd_enabled(proj, false).unwrap();
    assert_eq!(world.is_ccd_enabled(proj), Some(false));
    world.step();

    world.restore_bytes(&snap).unwrap();
    assert_eq!(world.is_ccd_enabled(proj), Some(true));
    assert_eq!(world.state_hash().unwrap(), hash_before);

    // Advance restored world and compare with fresh identical world.
    let mut fresh = Rapier2dBackend::new();
    let (_wall2, proj2) = spawn_wall_and_projectile(&mut fresh, true);
    fresh.set_ccd_enabled(proj2, true).unwrap();

    for _ in 0..5 {
        world.step();
        fresh.step();
    }
    assert_eq!(world.state_hash().unwrap(), fresh.state_hash().unwrap());
    assert_eq!(world.body_state(proj), fresh.body_state(proj2));
}

fn toggle_via_trait<B: PhysicsBackend>(
    backend: &mut B,
    entity: EntityKey,
    enabled: bool,
) -> Option<bool> {
    backend.set_ccd_enabled(entity, enabled).unwrap();
    backend.is_ccd_enabled(entity)
}

#[test]
fn ccd_toggle_wakes_sleeping_body_and_works_through_trait() {
    let mut world = Rapier2dBackend::new();
    let actor = ent(10);
    world
        .add_body(
            actor,
            BodyDesc::dynamic()
                .with_position(Vec2::new(0.0, 0.0))
                .with_can_sleep(true)
                .with_ccd(false),
            ColliderDesc::circle(2.0),
        )
        .unwrap();

    // Step until the stationary body goes to sleep.
    for _ in 0..180 {
        world.step();
        if world.body_state(actor).unwrap().sleeping {
            break;
        }
    }
    assert!(
        world.body_state(actor).unwrap().sleeping,
        "expected stationary dynamic body to sleep"
    );

    assert_eq!(toggle_via_trait(&mut world, actor, true), Some(true));
    assert!(
        !world.body_state(actor).unwrap().sleeping,
        "toggling CCD on a sleeping body should wake it"
    );
}
