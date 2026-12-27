use std::collections::{BTreeMap, BTreeSet};

use aetheria_spec::{Wfc2D, Wfc2DConfig, Wfc2DOutput, WfcError, WfcTileRule};
use serde_json::json;

fn uniform_rule(name: &str, allowed: &[&str], weight: u32, walkable: bool) -> WfcTileRule {
    let list = || allowed.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    WfcTileRule {
        name: name.to_string(),
        north: list(),
        east: list(),
        south: list(),
        west: list(),
        weight,
        walkable,
    }
}

fn rule(
    name: &str,
    north: &[&str],
    east: &[&str],
    south: &[&str],
    west: &[&str],
    weight: u32,
    walkable: bool,
) -> WfcTileRule {
    let conv = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    WfcTileRule {
        name: name.to_string(),
        north: conv(north),
        east: conv(east),
        south: conv(south),
        west: conv(west),
        weight,
        walkable,
    }
}

fn assert_grid_valid(config: &Wfc2DConfig, out: &Wfc2DOutput) {
    let width = config.width as usize;
    let height = config.height as usize;
    assert_eq!(out.tiles.len(), width * height);
    let rules: BTreeMap<&str, &WfcTileRule> =
        config.rules.iter().map(|r| (r.name.as_str(), r)).collect();
    for y in 0..height {
        for x in 0..width {
            let tile = out.tiles[y * width + x].as_str();
            let rule = rules
                .get(tile)
                .unwrap_or_else(|| panic!("unknown tile `{tile}` at ({x},{y})"));
            if let Some(boundary) = &config.boundary
                && (x == 0 || y == 0 || x + 1 == width || y + 1 == height)
            {
                assert_eq!(tile, boundary.as_str(), "border mismatch at ({x},{y})");
            }
            if x + 1 < width {
                let east = out.tiles[y * width + x + 1].as_str();
                assert!(
                    rule.east.iter().any(|n| n == east),
                    "`{tile}` east does not allow `{east}` at ({x},{y})"
                );
                let east_rule = rules[east];
                assert!(
                    east_rule.west.iter().any(|n| n == tile),
                    "`{east}` west does not allow `{tile}` at ({x},{y})"
                );
            }
            if y + 1 < height {
                let south = out.tiles[(y + 1) * width + x].as_str();
                assert!(
                    rule.south.iter().any(|n| n == south),
                    "`{tile}` south does not allow `{south}` at ({x},{y})"
                );
                let south_rule = rules[south];
                assert!(
                    south_rule.north.iter().any(|n| n == tile),
                    "`{south}` north does not allow `{tile}` at ({x},{y})"
                );
            }
        }
    }
    let walkable_count = out
        .tiles
        .iter()
        .filter(|t| rules[t.as_str()].walkable)
        .count() as u32;
    assert_eq!(out.walkable_count, walkable_count);
}

fn assert_hash_shape(hash: &str) {
    assert_eq!(hash.len(), 64, "hash must be 64 hex chars");
    assert!(
        hash.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "hash must be lowercase hex: {hash}"
    );
}

fn wall_floor_rules() -> Vec<WfcTileRule> {
    vec![
        uniform_rule("floor", &["floor", "wall"], 1, true),
        uniform_rule("wall", &["floor", "wall"], 1, false),
    ]
}

fn wall_floor_config(seed: u64) -> Wfc2DConfig {
    Wfc2DConfig {
        width: 10,
        height: 8,
        seed,
        max_backtracks: 256,
        boundary: Some("wall".to_string()),
        rules: wall_floor_rules(),
    }
}

#[test]
fn simple_wall_floor_generates_valid_deterministic_grid() {
    let config = wall_floor_config(42);
    let out = Wfc2D::generate(&config).expect("valid config solves");
    assert!(out.solved);
    assert_eq!(out.width, 10);
    assert_eq!(out.height, 8);
    assert_eq!(out.seed, 42);
    assert_eq!(out.tiles.len(), 80);
    assert!(out.backtracks <= config.max_backtracks);
    assert!(out.iterations >= 1);
    assert_hash_shape(&out.hash);
    assert_grid_valid(&config, &out);
    // Boundary is wall and at least some interior must be walkable floor.
    assert!(out.walkable_count > 0);
    assert!(out.walkable_count < 80);

    // Deterministic: same seed reproduces the exact output bit-for-bit.
    let again = Wfc2D::generate(&config).expect("repeat solve");
    assert_eq!(out, again);

    // Rule ordering must not affect the result.
    let mut reversed = config.clone();
    reversed.rules.reverse();
    let reversed_out = Wfc2D::generate(&reversed).expect("reversed rules solve");
    assert_eq!(out, reversed_out);

    // A different seed should produce a different layout for this nontrivial grid.
    let other = Wfc2D::generate(&wall_floor_config(43)).expect("other seed solves");
    assert!(other.solved);
    assert_ne!(out.hash, other.hash);
    assert_ne!(out.tiles, other.tiles);
    assert_grid_valid(&wall_floor_config(43), &other);
}

#[test]
fn single_cell_and_minimal_grids_solve() {
    let config = Wfc2DConfig {
        width: 1,
        height: 1,
        seed: 0,
        max_backtracks: 0,
        boundary: None,
        rules: vec![uniform_rule("only", &["only"], 1, true)],
    };
    let out = Wfc2D::generate(&config).expect("1x1 solves");
    assert!(out.solved);
    assert_eq!(out.tiles, vec!["only".to_string()]);
    assert_eq!(out.walkable_count, 1);
    // Single-tile domain is collapsed by construction, so zero assignments are needed.
    assert_eq!(out.iterations, 0);
    assert_eq!(out.backtracks, 0);
    assert_hash_shape(&out.hash);

    let mut bounded = config.clone();
    bounded.boundary = Some("only".to_string());
    let out = Wfc2D::generate(&bounded).expect("1x1 boundary solves");
    assert!(out.solved);
    assert_eq!(out.tiles, vec!["only".to_string()]);
}

#[test]
fn single_tile_rule_fills_grid() {
    let config = Wfc2DConfig {
        width: 5,
        height: 4,
        seed: 123,
        max_backtracks: 16,
        boundary: None,
        rules: vec![uniform_rule("stone", &["stone"], 1, false)],
    };
    let out = Wfc2D::generate(&config).expect("single tile solves");
    assert!(out.solved);
    assert_eq!(out.tiles, vec!["stone".to_string(); 20]);
    assert_eq!(out.walkable_count, 0);
    assert_eq!(out.backtracks, 0);
    // Every domain is already a singleton, so no assignments were attempted.
    assert_eq!(out.iterations, 0);
    assert_grid_valid(&config, &out);
}

#[test]
fn weighted_multi_tile_rules_are_deterministic_and_valid() {
    let rules = vec![
        uniform_rule("grass", &["grass", "sand", "water"], 8, true),
        uniform_rule("sand", &["grass", "sand", "water"], 3, true),
        uniform_rule("water", &["grass", "water"], 1, false),
    ];
    let config = Wfc2DConfig {
        width: 12,
        height: 10,
        seed: 7,
        max_backtracks: 256,
        boundary: None,
        rules: rules.clone(),
    };
    let out = Wfc2D::generate(&config).expect("weighted config solves");
    assert!(out.solved);
    assert_eq!(out.tiles.len(), 120);
    assert_hash_shape(&out.hash);
    assert_grid_valid(&config, &out);

    assert_eq!(out, Wfc2D::generate(&config).expect("repeat"));
    let mut reversed = config.clone();
    reversed.rules.reverse();
    assert_eq!(out, Wfc2D::generate(&reversed).expect("reversed rules"));

    // Weighted preference: the high-weight tile should dominate the low-weight one.
    let grass = out.tiles.iter().filter(|t| t.as_str() == "grass").count();
    let water = out.tiles.iter().filter(|t| t.as_str() == "water").count();
    assert!(grass > water, "expected grass ({grass}) > water ({water})");

    let other = Wfc2D::generate(&Wfc2DConfig {
        seed: 8,
        ..config.clone()
    })
    .expect("other seed");
    assert!(other.solved);
    assert_ne!(out.hash, other.hash);
    assert_grid_valid(&config, &other);

    // Same rules in a different insertion order still produce valid output.
    let mut reordered = config.clone();
    reordered.rules = vec![rules[1].clone(), rules[2].clone(), rules[0].clone()];
    assert_eq!(out, Wfc2D::generate(&reordered).expect("reordered rules"));
}

#[test]
fn directional_asymmetric_adjacency_is_enforced() {
    let config = Wfc2DConfig {
        width: 5,
        height: 1,
        seed: 0,
        max_backtracks: 64,
        boundary: None,
        rules: vec![
            rule(
                "left",
                &["left", "right"],
                &["right"],
                &["left", "right"],
                &["left", "right"],
                1,
                true,
            ),
            rule(
                "right",
                &["left", "right"],
                &["left", "right"],
                &["left", "right"],
                &["left"],
                1,
                true,
            ),
        ],
    };
    for seed in 0..16 {
        let mut cfg = config.clone();
        cfg.seed = seed;
        let out = Wfc2D::generate(&cfg).expect("asymmetric config solves");
        assert!(out.solved);
        assert_grid_valid(&cfg, &out);
        for pair in out.tiles.windows(2) {
            assert_ne!(pair[0], pair[1], "row must alternate left/right");
        }
    }
    // Across seeds both alternating layouts are reachable.
    let mut layouts: BTreeSet<Vec<String>> = BTreeSet::new();
    for seed in 0..32 {
        let mut cfg = config.clone();
        cfg.seed = seed;
        layouts.insert(Wfc2D::generate(&cfg).unwrap().tiles);
    }
    assert_eq!(layouts.len(), 2);
}

#[test]
fn unsolvable_boundary_conflict_returns_unsolved_output() {
    let config = Wfc2DConfig {
        width: 3,
        height: 3,
        seed: 5,
        max_backtracks: 32,
        boundary: Some("wall".to_string()),
        rules: vec![
            uniform_rule("wall", &["floor"], 1, false),
            uniform_rule("floor", &["floor", "wall"], 1, true),
        ],
    };
    let out = Wfc2D::generate(&config).expect("unsolved is Ok with solved=false");
    assert!(!out.solved);
    assert_eq!(out.tiles.len(), 9);
    assert!(out.tiles.iter().all(String::is_empty));
    assert_eq!(out.walkable_count, 0);
    assert_eq!(out.iterations, 0);
    assert_eq!(out.backtracks, 0);
    assert_hash_shape(&out.hash);
    let again = Wfc2D::generate(&config).expect("repeat");
    assert_eq!(out, again);
}

#[test]
fn unsolvable_adjacency_exhausts_backtracks_deterministically() {
    // Every tile forbids every neighbor, so no 2x2 grid can exist.
    // Initial arc consistency prunes a neighbor domain to empty before search.
    let config = Wfc2DConfig {
        width: 2,
        height: 2,
        seed: 99,
        max_backtracks: 256,
        boundary: None,
        rules: vec![
            uniform_rule("a", &[], 1, true),
            uniform_rule("b", &[], 1, true),
            uniform_rule("c", &[], 1, true),
        ],
    };
    let out = Wfc2D::generate(&config).expect("unsolved is Ok");
    assert!(!out.solved);
    assert_eq!(out.tiles, vec![String::new(); 4]);
    assert_eq!(out.walkable_count, 0);
    assert_eq!(out.backtracks, 0);
    assert_eq!(out.iterations, 0);
    assert_hash_shape(&out.hash);
    assert_eq!(out, Wfc2D::generate(&config).expect("repeat"));

    // Zero budget refuses to backtrack.
    let mut zero = config.clone();
    zero.max_backtracks = 0;
    let out = Wfc2D::generate(&zero).expect("zero budget is Ok");
    assert!(!out.solved);
    assert_eq!(out.backtracks, 0);

    // Tight budget stops within the configured bound.
    let mut tight = config.clone();
    tight.max_backtracks = 1;
    let out = Wfc2D::generate(&tight).expect("tight budget is Ok");
    assert!(!out.solved);
    assert!(out.backtracks <= 1);
}

#[test]
fn invalid_dimensions_and_budgets_are_rejected() {
    let base = Wfc2DConfig {
        width: 2,
        height: 2,
        seed: 1,
        max_backtracks: 16,
        boundary: None,
        rules: wall_floor_rules(),
    };

    let cases: Vec<(Wfc2DConfig, &str)> = vec![
        (
            Wfc2DConfig {
                width: 0,
                ..base.clone()
            },
            "width",
        ),
        (
            Wfc2DConfig {
                height: 0,
                ..base.clone()
            },
            "height",
        ),
        (
            Wfc2DConfig {
                width: 257,
                ..base.clone()
            },
            "width",
        ),
        (
            Wfc2DConfig {
                height: 257,
                ..base.clone()
            },
            "height",
        ),
        (
            Wfc2DConfig {
                max_backtracks: 1_000_001,
                ..base.clone()
            },
            "max_backtracks",
        ),
    ];
    for (cfg, field) in cases {
        match Wfc2D::generate(&cfg) {
            Err(WfcError::InvalidConfig { field: got, .. }) => assert_eq!(got, field),
            other => panic!("expected InvalidConfig({field}), got {other:?}"),
        }
    }
}

#[test]
fn invalid_rules_are_rejected() {
    // Empty rules.
    let empty_rules = Wfc2DConfig {
        width: 2,
        height: 2,
        seed: 1,
        max_backtracks: 16,
        boundary: None,
        rules: vec![],
    };
    match Wfc2D::generate(&empty_rules) {
        Err(WfcError::InvalidConfig { field, .. }) => assert_eq!(field, "rules"),
        other => panic!("expected InvalidConfig(rules), got {other:?}"),
    }

    // Duplicate tile names.
    let duplicate = Wfc2DConfig {
        rules: vec![
            uniform_rule("a", &["a"], 1, true),
            uniform_rule("a", &["a"], 1, true),
        ],
        ..empty_rules.clone()
    };
    match Wfc2D::generate(&duplicate) {
        Err(WfcError::InvalidConfig { field, .. }) => assert_eq!(field, "rules"),
        other => panic!("expected InvalidConfig(rules), got {other:?}"),
    }

    // Empty tile name.
    let empty_name = Wfc2DConfig {
        rules: vec![uniform_rule("", &[""], 1, true)],
        ..empty_rules.clone()
    };
    match Wfc2D::generate(&empty_name) {
        Err(WfcError::InvalidConfig { field, .. }) => assert_eq!(field, "rules"),
        other => panic!("expected InvalidConfig(rules), got {other:?}"),
    }

    // Unknown neighbor tile.
    let unknown_neighbor = Wfc2DConfig {
        rules: vec![uniform_rule("a", &["ghost"], 1, true)],
        ..empty_rules.clone()
    };
    assert_eq!(
        Wfc2D::generate(&unknown_neighbor),
        Err(WfcError::UnknownTile("ghost".to_string()))
    );

    // Unknown boundary tile.
    let unknown_boundary = Wfc2DConfig {
        boundary: Some("ghost".to_string()),
        rules: wall_floor_rules(),
        ..empty_rules.clone()
    };
    assert_eq!(
        Wfc2D::generate(&unknown_boundary),
        Err(WfcError::UnknownTile("ghost".to_string()))
    );

    // Zero weight.
    let zero_weight = Wfc2DConfig {
        rules: vec![uniform_rule("a", &["a"], 0, true)],
        ..empty_rules.clone()
    };
    match Wfc2D::generate(&zero_weight) {
        Err(WfcError::InvalidConfig { field, reason }) => {
            assert_eq!(field, "rules.a.weight");
            assert!(!reason.is_empty());
        }
        other => panic!("expected InvalidConfig(weight), got {other:?}"),
    }

    // Duplicate adjacency entry in one direction.
    let duplicate_neighbor = Wfc2DConfig {
        rules: vec![rule("a", &["a", "a"], &["a"], &["a"], &["a"], 1, true)],
        ..empty_rules.clone()
    };
    match Wfc2D::generate(&duplicate_neighbor) {
        Err(WfcError::InvalidConfig { field, .. }) => assert_eq!(field, "rules.a.north"),
        other => panic!("expected InvalidConfig(north), got {other:?}"),
    }

    // Too many tiles for the domain bitmask.
    let too_many: Vec<WfcTileRule> = (0..65)
        .map(|i| uniform_rule(&format!("t{i}"), &[], 1, true))
        .collect();
    let too_many_cfg = Wfc2DConfig {
        rules: too_many,
        ..empty_rules
    };
    match Wfc2D::generate(&too_many_cfg) {
        Err(WfcError::InvalidConfig { field, .. }) => assert_eq!(field, "rules"),
        other => panic!("expected InvalidConfig(rules), got {other:?}"),
    }
}

#[test]
fn serde_defaults_roundtrip_json_and_postcard() {
    let minimal = json!({
        "width": 3,
        "height": 2,
        "seed": 11,
        "rules": [
            {"name": "a", "north": ["a"], "east": ["a"], "south": ["a"], "west": ["a"]}
        ]
    });
    let config: Wfc2DConfig = serde_json::from_value(minimal).expect("parse defaults");
    assert_eq!(config.max_backtracks, 256);
    assert_eq!(config.boundary, None);
    assert_eq!(config.rules[0].weight, 1);
    assert!(config.rules[0].walkable);

    let full = wall_floor_config(77);
    let json = serde_json::to_string(&full).expect("serialize config");
    let decoded: Wfc2DConfig = serde_json::from_str(&json).expect("deserialize config");
    assert_eq!(full, decoded);

    let bytes = postcard::to_allocvec(&full).expect("postcard serialize config");
    let postcard_decoded: Wfc2DConfig =
        postcard::from_bytes(&bytes).expect("postcard deserialize config");
    assert_eq!(full, postcard_decoded);

    let out = Wfc2D::generate(&full).expect("generate");
    let out_json = serde_json::to_string(&out).expect("serialize output");
    let out_decoded: Wfc2DOutput = serde_json::from_str(&out_json).expect("deserialize output");
    assert_eq!(out, out_decoded);
    let out_bytes = postcard::to_allocvec(&out).expect("postcard serialize output");
    let out_postcard: Wfc2DOutput =
        postcard::from_bytes(&out_bytes).expect("postcard deserialize output");
    assert_eq!(out, out_postcard);

    // JsonSchema derives compile for all public contract types.
    let schema = serde_json::to_value(schemars::schema_for!(Wfc2DConfig)).expect("schema");
    assert!(schema.is_object());
    let _ = schemars::schema_for!(Wfc2DOutput);
    let _ = schemars::schema_for!(WfcTileRule);
}

#[test]
fn hash_is_stable_and_sensitive_to_dimensions_seed_and_tiles() {
    let base = wall_floor_config(42);
    let out = Wfc2D::generate(&base).expect("generate");
    let again = Wfc2D::generate(&base).expect("generate again");
    assert_eq!(out.hash, again.hash);

    let other_seed = Wfc2D::generate(&Wfc2DConfig {
        seed: 43,
        ..base.clone()
    })
    .expect("other seed");
    assert_ne!(out.hash, other_seed.hash);

    let mut other_width = base.clone();
    other_width.width = 11;
    let wider = Wfc2D::generate(&other_width).expect("wider");
    assert_ne!(out.hash, wider.hash);
    assert_hash_shape(&wider.hash);
}

#[test]
fn initial_arc_consistency_prunes_impossible_support_without_boundary() {
    let config = Wfc2DConfig {
        width: 2,
        height: 1,
        seed: 0,
        max_backtracks: 0,
        boundary: None,
        rules: vec![rule("x", &["x"], &[], &["x"], &["x"], 1, true)],
    };
    let out = Wfc2D::generate(&config).expect("unsolved is Ok");
    assert!(!out.solved);
    assert_eq!(out.iterations, 0);
    assert_eq!(out.backtracks, 0);
    assert_eq!(out.tiles, vec![String::new(); 2]);
    assert_eq!(out.walkable_count, 0);
    assert_hash_shape(&out.hash);
    assert_eq!(out, Wfc2D::generate(&config).expect("repeat"));

    // A valid rule set with no boundary still solves deterministically and validly.
    let valid = Wfc2DConfig {
        width: 2,
        height: 2,
        seed: 9,
        max_backtracks: 0,
        boundary: None,
        rules: vec![rule("x", &["x"], &["x"], &["x"], &["x"], 1, true)],
    };
    let out = Wfc2D::generate(&valid).expect("valid config solves");
    assert!(out.solved);
    assert_eq!(out.tiles, vec!["x".to_string(); 4]);
    assert_grid_valid(&valid, &out);
    assert_eq!(out, Wfc2D::generate(&valid).expect("repeat"));
}

#[test]
fn initial_arc_consistency_does_not_prune_missing_out_of_bounds_edge() {
    // Empty north support must not prune the cell when no north neighbor exists.
    let config = Wfc2DConfig {
        width: 1,
        height: 1,
        seed: 0,
        max_backtracks: 0,
        boundary: None,
        rules: vec![rule("x", &[], &["x"], &["x"], &["x"], 1, true)],
    };
    let out = Wfc2D::generate(&config).expect("1x1 solves");
    assert!(out.solved);
    assert_eq!(out.tiles, vec!["x".to_string()]);
    assert_eq!(out.iterations, 0);
    assert_eq!(out.backtracks, 0);
    assert_grid_valid(&config, &out);
}
