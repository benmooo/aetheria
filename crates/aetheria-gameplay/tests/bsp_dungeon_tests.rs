use std::collections::{BTreeSet, VecDeque};

use aetheria_gameplay::{
    BspCorridor, BspDungeon, BspDungeonConfig, BspDungeonGenerator, BspPoint, BspRoom, BspTile,
    GameplayError,
};

fn in_bounds(dungeon: &BspDungeon, p: BspPoint) -> bool {
    p.x < dungeon.width && p.y < dungeon.height
}

fn assert_walkable_line(dungeon: &BspDungeon, a: BspPoint, b: BspPoint) {
    assert!(
        a.x == b.x || a.y == b.y,
        "corridor segment must be axis aligned: {a:?} -> {b:?}"
    );
    if a.x == b.x {
        let (lo, hi) = if a.y <= b.y { (a.y, b.y) } else { (b.y, a.y) };
        for y in lo..=hi {
            assert!(
                dungeon.is_walkable(a.x, y),
                "corridor tile ({}, {}) must be walkable",
                a.x,
                y
            );
        }
    } else {
        let (lo, hi) = if a.x <= b.x { (a.x, b.x) } else { (b.x, a.x) };
        for x in lo..=hi {
            assert!(
                dungeon.is_walkable(x, a.y),
                "corridor tile ({}, {}) must be walkable",
                x,
                a.y
            );
        }
    }
}

fn bfs_reachable(dungeon: &BspDungeon, start: BspPoint) -> BTreeSet<(u32, u32)> {
    let mut visited = BTreeSet::new();
    assert!(
        dungeon.is_walkable(start.x, start.y),
        "start {:?} must be walkable",
        start
    );
    let mut queue = VecDeque::new();
    visited.insert((start.x, start.y));
    queue.push_back((start.x, start.y));
    while let Some((x, y)) = queue.pop_front() {
        let neighbors = [
            (x.wrapping_sub(1), y, x > 0),
            (x + 1, y, x + 1 < dungeon.width),
            (x, y.wrapping_sub(1), y > 0),
            (x, y + 1, y + 1 < dungeon.height),
        ];
        for (nx, ny, valid) in neighbors {
            if valid && dungeon.is_walkable(nx, ny) && !visited.contains(&(nx, ny)) {
                visited.insert((nx, ny));
                queue.push_back((nx, ny));
            }
        }
    }
    visited
}

fn rooms_overlap(a: &BspRoom, b: &BspRoom) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn assert_valid_dungeon(dungeon: &BspDungeon, config: &BspDungeonConfig) {
    assert_eq!(dungeon.width, config.width);
    assert_eq!(dungeon.height, config.height);
    assert_eq!(dungeon.seed, config.seed);
    assert_eq!(
        dungeon.tiles.len(),
        (config.width as usize) * (config.height as usize)
    );
    assert!(!dungeon.rooms.is_empty(), "dungeon must contain rooms");

    for (index, room) in dungeon.rooms.iter().enumerate() {
        assert_eq!(room.id as usize, index, "room ids must be dense row-major");
        assert!(room.width >= config.min_room_size);
        assert!(room.height >= config.min_room_size);
        assert!(room.x + room.width <= dungeon.width);
        assert!(room.y + room.height <= dungeon.height);
        assert_eq!(
            room.center,
            BspPoint {
                x: room.x + room.width / 2,
                y: room.y + room.height / 2,
            }
        );
        assert!(in_bounds(dungeon, room.center));
        for y in room.y..room.y + room.height {
            for x in room.x..room.x + room.width {
                assert_eq!(dungeon.tile(x, y), Some(BspTile::Floor));
            }
        }
    }
    for (i, a) in dungeon.rooms.iter().enumerate() {
        for b in dungeon.rooms.iter().skip(i + 1) {
            assert!(!rooms_overlap(a, b), "rooms {a:?} and {b:?} overlap");
        }
    }
    for pair in dungeon.rooms.windows(2) {
        let prev = (pair[0].center.y, pair[0].center.x);
        let next = (pair[1].center.y, pair[1].center.x);
        assert!(prev <= next, "rooms must be in row-major center order");
    }

    assert_eq!(dungeon.entry, dungeon.rooms[0].center);
    assert_eq!(dungeon.exit, dungeon.rooms[dungeon.rooms.len() - 1].center);
    if dungeon.rooms.len() >= 2 {
        assert_ne!(dungeon.entry, dungeon.exit);
    }
    assert!(dungeon.is_walkable(dungeon.entry.x, dungeon.entry.y));
    assert!(dungeon.is_walkable(dungeon.exit.x, dungeon.exit.y));
    assert_eq!(dungeon.tile(dungeon.width, 0), None);
    assert_eq!(dungeon.tile(0, dungeon.height), None);
    assert!(!dungeon.is_walkable(dungeon.width, 0));

    assert_eq!(dungeon.corridors.len(), dungeon.rooms.len() - 1);
    for corridor in &dungeon.corridors {
        assert_corridor_valid(dungeon, corridor);
    }

    let reachable = bfs_reachable(dungeon, dungeon.entry);
    assert!(reachable.contains(&(dungeon.exit.x, dungeon.exit.y)));
    for room in &dungeon.rooms {
        assert!(
            reachable.contains(&(room.center.x, room.center.y)),
            "room {} center unreachable",
            room.id
        );
    }
    assert_eq!(
        reachable.len() as u32,
        dungeon.walkable_count(),
        "all walkable tiles must be connected to entry"
    );
    assert_eq!(
        dungeon.walkable_count() as usize,
        dungeon.tiles.iter().filter(|t| t.is_walkable()).count()
    );

    assert_doors_valid(dungeon);

    assert_eq!(dungeon.hash.len(), 64);
    assert!(
        dungeon
            .hash
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "hash must be lowercase hex: {}",
        dungeon.hash
    );
}

fn assert_doors_valid(dungeon: &BspDungeon) {
    for y in 0..dungeon.height {
        for x in 0..dungeon.width {
            if dungeon.tile(x, y) != Some(BspTile::Door) {
                continue;
            }
            assert!(
                dungeon.is_walkable(x, y),
                "door tile ({x}, {y}) must be walkable"
            );
            let floor_left = x > 0 && dungeon.tile(x - 1, y) == Some(BspTile::Floor);
            let floor_right =
                x + 1 < dungeon.width && dungeon.tile(x + 1, y) == Some(BspTile::Floor);
            let floor_up = y > 0 && dungeon.tile(x, y - 1) == Some(BspTile::Floor);
            let floor_down =
                y + 1 < dungeon.height && dungeon.tile(x, y + 1) == Some(BspTile::Floor);
            let floor_neighbors = u8::from(floor_left)
                + u8::from(floor_right)
                + u8::from(floor_up)
                + u8::from(floor_down);
            assert_eq!(
                floor_neighbors, 1,
                "door tile ({x}, {y}) must have exactly one orthogonal floor neighbor"
            );
            if floor_left || floor_right {
                assert_eq!(dungeon.tile(x, y.wrapping_sub(1)), Some(BspTile::Wall));
                assert_eq!(dungeon.tile(x, y + 1), Some(BspTile::Wall));
            } else {
                assert_eq!(dungeon.tile(x.wrapping_sub(1), y), Some(BspTile::Wall));
                assert_eq!(dungeon.tile(x + 1, y), Some(BspTile::Wall));
            }
        }
    }
}

fn door_count(dungeon: &BspDungeon) -> usize {
    let mut count = 0;
    for y in 0..dungeon.height {
        for x in 0..dungeon.width {
            if dungeon.tile(x, y) != Some(BspTile::Door) {
                continue;
            }
            assert!(dungeon.is_walkable(x, y));
            count += 1;
        }
    }
    count
}

fn assert_corridor_valid(dungeon: &BspDungeon, corridor: &BspCorridor) {
    assert!(corridor.from_room < dungeon.rooms.len() as u32);
    assert!(corridor.to_room < dungeon.rooms.len() as u32);
    assert_ne!(corridor.from_room, corridor.to_room);
    assert!(corridor.waypoints.len() == 2 || corridor.waypoints.len() == 3);
    let from_center = dungeon.rooms[corridor.from_room as usize].center;
    let to_center = dungeon.rooms[corridor.to_room as usize].center;
    assert_eq!(corridor.waypoints[0], from_center);
    assert_eq!(corridor.waypoints.last().copied(), Some(to_center));
    for point in &corridor.waypoints {
        assert!(in_bounds(dungeon, *point));
        assert!(dungeon.is_walkable(point.x, point.y));
    }
    for pair in corridor.waypoints.windows(2) {
        assert_walkable_line(dungeon, pair[0], pair[1]);
    }
}

#[test]
fn doors_are_placed_deterministically() {
    let mut total_doors = 0;
    for seed in 0..16_u64 {
        let config = BspDungeonConfig::new(64, 48, seed);
        let first = BspDungeonGenerator::generate(&config).expect("valid default config");
        let second = BspDungeonGenerator::generate(&config).expect("valid default config");
        assert_eq!(first, second);
        assert_eq!(first.tiles, second.tiles);
        assert_eq!(first.hash, second.hash);
        assert_valid_dungeon(&first, &config);
        assert_doors_valid(&first);
        let doors = door_count(&first);
        assert!(doors > 0, "seed {seed} should place at least one door");
        total_doors += doors;
    }
    assert!(total_doors > 0);

    let single_room = BspDungeonConfig {
        max_depth: 0,
        ..BspDungeonConfig::new(32, 32, 5)
    };
    let dungeon = BspDungeonGenerator::generate(&single_room).expect("single room valid");
    assert_eq!(door_count(&dungeon), 0);
}

#[test]
fn multiple_seeds_generate_valid_dungeons() {
    for seed in 0..16_u64 {
        let config = BspDungeonConfig::new(64, 48, seed);
        let dungeon = BspDungeonGenerator::generate(&config).expect("valid default config");
        assert!(
            dungeon.rooms.len() >= 2,
            "default config should split into multiple rooms"
        );
        assert_valid_dungeon(&dungeon, &config);
    }
    for seed in [7_u64, 99, 123_456] {
        let config = BspDungeonConfig {
            width: 80,
            height: 60,
            seed,
            min_leaf_size: 12,
            max_depth: 5,
            room_margin: 1,
            min_room_size: 5,
        };
        let dungeon = BspDungeonGenerator::generate(&config).expect("valid custom config");
        assert_valid_dungeon(&dungeon, &config);
    }
}

#[test]
fn generation_is_deterministic_and_seed_sensitive() {
    let config = BspDungeonConfig::new(64, 48, 1);
    let first = BspDungeonGenerator::generate(&config).expect("valid config");
    let second = BspDungeonGenerator::generate(&config).expect("valid config");
    assert_eq!(first, second);
    assert_eq!(first.hash, second.hash);
    assert_eq!(first.tiles, second.tiles);
    assert_eq!(first.rooms, second.rooms);
    assert_eq!(first.corridors, second.corridors);

    let mut hashes = BTreeSet::new();
    let mut layouts = BTreeSet::new();
    for seed in 1..=8_u64 {
        let d = BspDungeonGenerator::generate(&BspDungeonConfig::new(64, 48, seed))
            .expect("valid config");
        hashes.insert(d.hash.clone());
        layouts.insert(d.tiles.clone());
    }
    assert!(hashes.len() > 1, "different seeds must vary the hash");
    assert!(layouts.len() > 1, "different seeds must vary the layout");

    let a = BspDungeonGenerator::generate(&BspDungeonConfig::new(64, 48, 11)).unwrap();
    let b = BspDungeonGenerator::generate(&BspDungeonConfig::new(64, 48, 12)).unwrap();
    assert_ne!(a.hash, b.hash);
    assert_ne!(a, b);
}

#[test]
fn single_room_and_tiny_configs() {
    let config = BspDungeonConfig {
        max_depth: 0,
        ..BspDungeonConfig::new(32, 32, 5)
    };
    let dungeon = BspDungeonGenerator::generate(&config).expect("depth zero is valid");
    assert_eq!(dungeon.rooms.len(), 1);
    assert!(dungeon.corridors.is_empty());
    assert_eq!(dungeon.entry, dungeon.exit);
    assert_valid_dungeon(&dungeon, &config);

    let tiny = BspDungeonConfig {
        width: 6,
        height: 6,
        seed: 3,
        min_leaf_size: 6,
        max_depth: 4,
        room_margin: 1,
        min_room_size: 4,
    };
    let dungeon = BspDungeonGenerator::generate(&tiny).expect("tiny config fits one room");
    assert_eq!(dungeon.rooms.len(), 1);
    let room = dungeon.rooms[0];
    assert_eq!((room.x, room.y, room.width, room.height), (1, 1, 4, 4));
    assert_eq!(room.center, BspPoint { x: 3, y: 3 });
    assert_valid_dungeon(&dungeon, &tiny);

    let no_margin = BspDungeonConfig {
        width: 4,
        height: 4,
        seed: 0,
        min_leaf_size: 4,
        max_depth: 3,
        room_margin: 0,
        min_room_size: 4,
    };
    let dungeon = BspDungeonGenerator::generate(&no_margin).expect("zero margin config valid");
    assert_eq!(dungeon.rooms.len(), 1);
    assert_eq!(dungeon.walkable_count(), 16);
    assert_valid_dungeon(&dungeon, &no_margin);

    let oversized_leaf = BspDungeonConfig {
        width: 12,
        height: 12,
        seed: 9,
        min_leaf_size: 40,
        max_depth: 4,
        room_margin: 1,
        min_room_size: 4,
    };
    let dungeon = BspDungeonGenerator::generate(&oversized_leaf).expect("root acts as one leaf");
    assert_eq!(dungeon.rooms.len(), 1);
    assert_valid_dungeon(&dungeon, &oversized_leaf);
}

#[test]
fn max_depth_limits_split_count() {
    let depth_one = BspDungeonConfig {
        max_depth: 1,
        ..BspDungeonConfig::new(64, 48, 2)
    };
    let dungeon = BspDungeonGenerator::generate(&depth_one).expect("valid config");
    assert_eq!(dungeon.rooms.len(), 2);
    assert_eq!(dungeon.corridors.len(), 1);
    assert_valid_dungeon(&dungeon, &depth_one);

    let depth_two = BspDungeonConfig {
        max_depth: 2,
        ..BspDungeonConfig::new(64, 48, 2)
    };
    let dungeon = BspDungeonGenerator::generate(&depth_two).expect("valid config");
    assert!(dungeon.rooms.len() >= 2 && dungeon.rooms.len() <= 4);
    assert_valid_dungeon(&dungeon, &depth_two);

    let mut prev_room_cap = 1;
    for depth in 0..=5_u32 {
        let config = BspDungeonConfig {
            max_depth: depth,
            ..BspDungeonConfig::new(96, 96, 17)
        };
        let dungeon = BspDungeonGenerator::generate(&config).expect("valid config");
        let cap = 1_usize << depth;
        assert!(dungeon.rooms.len() <= cap);
        if depth == 0 {
            assert_eq!(dungeon.rooms.len(), 1);
        }
        prev_room_cap = prev_room_cap.max(dungeon.rooms.len());
        assert_valid_dungeon(&dungeon, &config);
    }
    assert!(prev_room_cap > 1);
}

#[test]
fn large_config_sanity() {
    let config = BspDungeonConfig::new(256, 256, 42);
    let dungeon = BspDungeonGenerator::generate(&config).expect("max size config is valid");
    assert!(dungeon.rooms.len() >= 8);
    assert_eq!(dungeon.tiles.len(), 256 * 256);
    assert_valid_dungeon(&dungeon, &config);

    let wide = BspDungeonConfig {
        width: 200,
        height: 24,
        seed: 8,
        min_leaf_size: 10,
        max_depth: 4,
        room_margin: 1,
        min_room_size: 4,
    };
    let dungeon = BspDungeonGenerator::generate(&wide).expect("wide config is valid");
    assert_valid_dungeon(&dungeon, &wide);
}

#[test]
fn invalid_configs_are_rejected() {
    let base = BspDungeonConfig::new(64, 48, 1);
    let cases: Vec<(BspDungeonConfig, &str)> = vec![
        (BspDungeonConfig::new(0, 48, 1), "bsp_dungeon.width"),
        (BspDungeonConfig::new(64, 0, 1), "bsp_dungeon.height"),
        (BspDungeonConfig::new(257, 48, 1), "bsp_dungeon.width"),
        (BspDungeonConfig::new(64, 257, 1), "bsp_dungeon.height"),
        (BspDungeonConfig::new(5, 48, 1), "bsp_dungeon.width"),
        (BspDungeonConfig::new(64, 5, 1), "bsp_dungeon.height"),
        (
            BspDungeonConfig {
                min_room_size: 0,
                ..base.clone()
            },
            "bsp_dungeon.min_room_size",
        ),
        (
            BspDungeonConfig {
                min_leaf_size: 4,
                ..base.clone()
            },
            "bsp_dungeon.min_leaf_size",
        ),
        (
            BspDungeonConfig {
                min_leaf_size: 0,
                ..base.clone()
            },
            "bsp_dungeon.min_leaf_size",
        ),
        (
            BspDungeonConfig {
                room_margin: u32::MAX,
                ..base
            },
            "bsp_dungeon.room_margin",
        ),
    ];
    for (config, expected_field) in cases {
        let err =
            BspDungeonGenerator::generate(&config).expect_err("invalid config must be rejected");
        match err {
            GameplayError::InvalidConfig { field, reason } => {
                assert_eq!(field, expected_field);
                assert!(!reason.is_empty());
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }
}

#[test]
fn json_roundtrip_and_tile_helpers() {
    let config = BspDungeonConfig::new(64, 48, 21);
    let dungeon = BspDungeonGenerator::generate(&config).expect("valid config");
    let json = serde_json::to_string(&dungeon).expect("serialize dungeon");
    let restored: BspDungeon = serde_json::from_str(&json).expect("deserialize dungeon");
    assert_eq!(dungeon, restored);
    assert_eq!(dungeon.hash, restored.hash);
    assert_eq!(dungeon.tiles, restored.tiles);

    let config_json = serde_json::to_string(&config).expect("serialize config");
    let restored_config: BspDungeonConfig =
        serde_json::from_str(&config_json).expect("deserialize config");
    assert_eq!(config, restored_config);

    assert!(BspTile::Floor.is_walkable());
    assert!(BspTile::Corridor.is_walkable());
    assert!(BspTile::Door.is_walkable());
    assert!(!BspTile::Wall.is_walkable());
    assert_eq!(BspTile::Wall.as_str(), "wall");
    assert_eq!(BspTile::Floor.as_str(), "floor");
    assert_eq!(BspTile::Corridor.as_str(), "corridor");
    assert_eq!(BspTile::Door.as_str(), "door");
    assert_eq!(serde_json::to_string(&BspTile::Wall).unwrap(), "\"wall\"");
    assert_eq!(serde_json::to_string(&BspTile::Floor).unwrap(), "\"floor\"");
    assert_eq!(
        serde_json::to_string(&BspTile::Corridor).unwrap(),
        "\"corridor\""
    );
    assert_eq!(serde_json::to_string(&BspTile::Door).unwrap(), "\"door\"");
    assert!(
        serde_json::to_string(&config)
            .unwrap()
            .contains("\"min_leaf_size\"")
    );
}
