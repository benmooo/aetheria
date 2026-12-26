use aetheria_math::Vec2;
use aetheria_physics::{
    CollisionFilter, CollisionLayerMatrix, LayerError, MAX_COLLISION_LAYERS, SensorEvent,
    SensorVolume, SensorZone,
};

#[test]
fn layer_matrix_is_symmetric_and_builds_collision_filters() {
    let mut matrix = CollisionLayerMatrix::new();
    let player = matrix.define_layer("player").unwrap();
    let enemy = matrix.define_layer("enemy").unwrap();
    let wall = matrix.define_layer("wall").unwrap();
    let pickup = matrix.define_layer("pickup").unwrap();

    // Defining the same layer twice is idempotent.
    assert_eq!(matrix.define_layer("player").unwrap(), player);
    assert_eq!(matrix.len(), 4);
    assert_eq!(
        matrix.layer_names(),
        vec!["enemy", "pickup", "player", "wall"]
    );

    matrix.set_collides("player", "wall", true).unwrap();
    matrix.set_collides("player", "enemy", true).unwrap();
    matrix.set_collides("player", "pickup", true).unwrap();
    matrix.set_collides("enemy", "wall", true).unwrap();

    assert!(matrix.can_collide("player", "wall"));
    assert!(matrix.can_collide("wall", "player"));
    assert!(!matrix.can_collide("enemy", "pickup"));
    assert!(!matrix.can_collide("pickup", "enemy"));
    assert!(!matrix.can_collide("player", "missing"));

    let player_filter = matrix.to_collision_filter("player");
    assert_eq!(
        player_filter,
        CollisionFilter::new(
            1u32 << player,
            (1u32 << wall) | (1u32 << enemy) | (1u32 << pickup)
        )
    );
    assert_eq!(matrix.mask_for("player"), player_filter.mask);
    assert_eq!(matrix.to_collision_filter("missing"), CollisionFilter::NONE);

    // Disable symmetrically.
    matrix.set_collides("enemy", "player", false).unwrap();
    assert!(!matrix.can_collide("player", "enemy"));
    assert!(!matrix.can_collide("enemy", "player"));
}

#[test]
fn layer_matrix_enforces_errors_and_32_layer_limit() {
    let mut matrix = CollisionLayerMatrix::new();
    assert_eq!(matrix.define_layer(""), Err(LayerError::EmptyLayerName));
    assert_eq!(
        matrix.set_collides("a", "b", true),
        Err(LayerError::UnknownLayer("a".into()))
    );

    for i in 0..MAX_COLLISION_LAYERS {
        assert_eq!(matrix.define_layer(&format!("layer_{i}")).unwrap(), i as u8);
    }
    assert_eq!(
        matrix.define_layer("overflow"),
        Err(LayerError::LayerLimitReached)
    );
}

#[test]
fn sensor_zone_emits_deterministic_enter_stay_exit_events() {
    let mut matrix = CollisionLayerMatrix::new();
    matrix.define_layer("player").unwrap();
    matrix.define_layer("ghost").unwrap();
    let player_bit = matrix.layer_bit("player").unwrap();
    let ghost_bit = matrix.layer_bit("ghost").unwrap();

    let mut zone = SensorZone::new();
    zone.insert_sensor(
        10,
        SensorVolume::aabb(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), player_bit),
    );
    zone.insert_sensor(
        20,
        SensorVolume::circle(Vec2::new(50.0, 0.0), 8.0, player_bit),
    );

    // Tick 1: entities 2 and 1 enter sensor 10 (unsorted input order); ghost ignored.
    let e1 = zone.update(&[
        (2, Vec2::new(5.0, 5.0), player_bit),
        (3, Vec2::new(0.0, 0.0), ghost_bit),
        (1, Vec2::new(-5.0, -5.0), player_bit),
    ]);
    assert_eq!(
        e1,
        vec![
            SensorEvent::Enter {
                sensor: 10,
                entity: 1
            },
            SensorEvent::Enter {
                sensor: 10,
                entity: 2
            },
        ]
    );

    // Tick 2: entity 1 stays in 10, entity 2 moves to circle sensor 20.
    let e2 = zone.update(&[
        (2, Vec2::new(52.0, 0.0), player_bit),
        (1, Vec2::new(0.0, 0.0), player_bit),
    ]);
    assert_eq!(
        e2,
        vec![
            SensorEvent::Enter {
                sensor: 20,
                entity: 2
            },
            SensorEvent::Stay {
                sensor: 10,
                entity: 1
            },
            SensorEvent::Exit {
                sensor: 10,
                entity: 2
            },
        ]
    );

    // Tick 3: both leave.
    let e3 = zone.update(&[]);
    assert_eq!(
        e3,
        vec![
            SensorEvent::Exit {
                sensor: 10,
                entity: 1
            },
            SensorEvent::Exit {
                sensor: 20,
                entity: 2
            },
        ]
    );
    assert!(zone.active_entities(10).is_none());
    assert!(zone.active_entities(20).is_none());

    // Circle overlap helper checks layer mask and geometry.
    let aabb = zone.sensor(10).unwrap();
    assert!(aabb.overlaps_circle(Vec2::new(14.0, 0.0), 5.0, player_bit));
    assert!(!aabb.overlaps_circle(Vec2::new(16.0, 0.0), 5.0, player_bit));
    assert!(!aabb.overlaps_circle(Vec2::new(14.0, 0.0), 5.0, ghost_bit));
}
