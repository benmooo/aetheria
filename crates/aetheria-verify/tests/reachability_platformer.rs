use aetheria_spec::CompiledLevel;
use aetheria_verify::{
    MovingPlatformLink, PlatformerEdgeKind, PlatformerReachConfig, solve_level_reachability,
    solve_platformer_reachability,
};
use std::collections::BTreeMap;

fn platformer_level(rows: &[&str]) -> CompiledLevel {
    let height = rows.len() as u32;
    let width = rows[0].len() as u32;
    let mut tiles = Vec::with_capacity((width * height) as usize);
    let mut entry_positions = Vec::new();
    let mut legend = BTreeMap::new();
    legend.insert("#".to_string(), "wall_solid".to_string());
    legend.insert(".".to_string(), "air".to_string());
    legend.insert("=".to_string(), "one_way_platform".to_string());
    legend.insert("-".to_string(), "one_way:up".to_string());
    legend.insert("P".to_string(), "spawn:player".to_string());
    legend.insert("X".to_string(), "door_exit".to_string());
    legend.insert("K".to_string(), "spawn:key_gold".to_string());
    legend.insert("D".to_string(), "door_locked:key_gold".to_string());
    legend.insert("S".to_string(), "shard:sky".to_string());
    legend.insert("T".to_string(), "switch:bridge".to_string());
    legend.insert("G".to_string(), "gate_switch:bridge".to_string());
    legend.insert("^".to_string(), "spike_hazard".to_string());
    legend.insert("v".to_string(), "void".to_string());

    for (r, row) in rows.iter().enumerate() {
        assert_eq!(row.len() as u32, width, "row {r} width mismatch");
        for (c, ch) in row.chars().enumerate() {
            let tag = match ch {
                '#' => "wall_solid",
                '.' => "air",
                '=' => "one_way_platform",
                '-' => "one_way:up",
                'P' => {
                    entry_positions.push((c as u32, r as u32));
                    "spawn:player"
                }
                'X' => "door_exit",
                'K' => "spawn:key_gold",
                'D' => "door_locked:key_gold",
                'S' => "shard:sky",
                'T' => "switch:bridge",
                'G' => "gate_switch:bridge",
                '^' => "spike_hazard",
                'v' => "void",
                other => panic!("unexpected ASCII glyph `{other}`"),
            };
            tiles.push(tag.to_string());
        }
    }

    CompiledLevel {
        id: "skybound_test_stage".to_string(),
        tile_size: 16,
        theme: "skybound".to_string(),
        width,
        height,
        tiles,
        legend,
        entry: "spawn_main".to_string(),
        exit: "door_exit".to_string(),
        entry_positions,
        player_clearance_margin: 1.0,
        connections: Vec::new(),
    }
}

#[test]
fn solvable_platformer_stage_with_gaps_and_elevation() {
    let level = platformer_level(&[
        "................",
        "................",
        "..............X.",
        "............####",
        ".......###......",
        ".P...###........",
        "####............",
    ]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.0,
        max_jump_distance_tiles: 5.0,
        ..Default::default()
    };

    let report = solve_platformer_reachability(&level, &cfg).unwrap();
    assert!(report.reachable, "expected solvable stage: {report:?}");
    assert!(report.unreached_targets.is_empty());
    assert!(report.softlocks.is_empty());
    assert_eq!(report.solution_path.first().copied(), Some((1, 5)));
    assert_eq!(report.solution_path.last().copied(), Some((14, 2)));
    assert_eq!(report.solution_edges.len() + 1, report.solution_path.len());
    assert!(report.solution_edges.contains(&PlatformerEdgeKind::Jump));
    assert!(report.stand_count >= 10);
    assert!(report.edge_count > 0);
}

#[test]
fn unjumpable_gap_rejected() {
    // Gap between col 2 and col 10 is 8 tiles wide; max jump distance is 4 tiles.
    let level = platformer_level(&[
        ".............",
        ".............",
        ".P.........X.",
        "###.......###",
    ]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.0,
        max_jump_distance_tiles: 4.0,
        ..Default::default()
    };

    let report = solve_platformer_reachability(&level, &cfg).unwrap();
    assert!(!report.reachable);
    assert!(report.solution_path.is_empty());
    assert!(report.solution_edges.is_empty());
    assert!(report.unreached_targets.contains(&"door_exit".to_string()));
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "unreachable_exit")
    );
}

#[test]
fn ceiling_blocked_jump_arc_rejected_then_unblocked() {
    // Low ceiling right above the 3-tile gap blocks any jump arc.
    let blocked = platformer_level(&["##########", "##########", ".P......X.", "###...####"]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.0,
        max_jump_distance_tiles: 5.0,
        ..Default::default()
    };
    let report = solve_platformer_reachability(&blocked, &cfg).unwrap();
    assert!(
        !report.reachable,
        "expected ceiling to block jump arc: {report:?}"
    );
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "unreachable_exit")
    );

    // Raising the ceiling clears the parabola so the exact same jump succeeds.
    let open = platformer_level(&["..........", "..........", ".P......X.", "###...####"]);
    let report_open = solve_platformer_reachability(&open, &cfg).unwrap();
    assert!(
        report_open.reachable,
        "expected open-sky arc to succeed: {report_open:?}"
    );
    assert!(
        report_open
            .solution_edges
            .contains(&PlatformerEdgeKind::Jump)
    );
}

#[test]
fn one_way_ledge_jump_up_through_from_below_and_land() {
    for ledge in ['=', '-'] {
        let rows = [
            ".........".to_string(),
            "....X....".to_string(),
            format!("...{ledge}{ledge}{ledge}..."),
            ".........".to_string(),
            ".P..S....".to_string(),
            "#########".to_string(),
        ];
        let row_refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        let level = platformer_level(&row_refs);
        let cfg = PlatformerReachConfig {
            max_jump_height_tiles: 3.5,
            max_jump_distance_tiles: 4.0,
            ..Default::default()
        };

        let report = solve_platformer_reachability(&level, &cfg).unwrap();
        assert!(
            report.reachable,
            "expected one-way ledge `{ledge}` to be jumpable from below: {report:?}"
        );
        assert!(report.unreached_targets.is_empty());
        assert_eq!(report.solution_path.last().copied(), Some((4, 1)));
        assert!(report.solution_edges.contains(&PlatformerEdgeKind::Jump));
    }
}

#[test]
fn one_way_ledge_drop_through_respects_config() {
    let level = platformer_level(&["#######", "#..P..#", "#=====#", "#..X..#", "#######"]);
    let cfg_allow = PlatformerReachConfig {
        max_jump_height_tiles: 2.0,
        max_jump_distance_tiles: 3.0,
        allow_one_way_drop: true,
        ..Default::default()
    };
    let allow_report = solve_platformer_reachability(&level, &cfg_allow).unwrap();
    assert!(
        allow_report.reachable,
        "expected drop-through to reach exit: {allow_report:?}"
    );
    assert!(
        allow_report
            .solution_edges
            .contains(&PlatformerEdgeKind::DropThrough)
    );

    let cfg_deny = PlatformerReachConfig {
        allow_one_way_drop: false,
        ..cfg_allow
    };
    let deny_report = solve_platformer_reachability(&level, &cfg_deny).unwrap();
    assert!(
        !deny_report.reachable,
        "expected disabled drop-through to block exit: {deny_report:?}"
    );
}

#[test]
fn key_and_shard_locked_exit_progression() {
    // Player must walk left to grab K, pass D (door_locked:key_gold), collect S, reach X.
    let level = platformer_level(&["############", "#K..P...DSX#", "############"]);

    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 2.5,
        max_jump_distance_tiles: 4.0,
        ..Default::default()
    };
    let report = solve_platformer_reachability(&level, &cfg).unwrap();
    assert!(
        report.reachable,
        "expected key -> door -> shard -> exit path: {report:?}"
    );
    assert!(report.unreached_targets.is_empty());
    assert!(report.softlocks.is_empty());

    // Now move the shard into a sealed vault: fails with require_all_shards=true, passes when false.
    let sealed = platformer_level(&["########", "#..#S#.#", "#K.P.DX#", "########"]);
    let r_strict = solve_platformer_reachability(&sealed, &cfg).unwrap();
    assert!(!r_strict.reachable);
    assert!(r_strict.unreached_targets.contains(&"sky".to_string()));
    assert!(
        r_strict
            .softlocks
            .iter()
            .any(|s| s.kind == "unreachable_target")
    );

    let cfg_optional = PlatformerReachConfig {
        require_all_shards: false,
        ..cfg
    };
    let r_opt = solve_platformer_reachability(&sealed, &cfg_optional).unwrap();
    assert!(
        r_opt.reachable,
        "exit is reachable without optional shard: {r_opt:?}"
    );
    assert!(r_opt.unreached_targets.contains(&"sky".to_string()));
}

#[test]
fn self_locking_key_and_switch_gate() {
    let self_lock = platformer_level(&["#######", "#P.DKX#", "#######"]);
    let cfg = PlatformerReachConfig::default();
    let report = solve_platformer_reachability(&self_lock, &cfg).unwrap();
    assert!(!report.reachable);
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "self_locking_key")
    );

    let switch_level = platformer_level(&["########", "#T.P.GX#", "########"]);
    let sw_report = solve_platformer_reachability(&switch_level, &cfg).unwrap();
    assert!(
        sw_report.reachable,
        "switch should unlock gate: {sw_report:?}"
    );
}

#[test]
fn wall_jump_chimney_climb() {
    // Vertical chimney 5 tiles tall between solid left block (col 0..=2) and right wall (col 5).
    let level = platformer_level(&[
        ".........",
        "......X..",
        "###..####",
        "###..#...",
        "###..#...",
        "###..#...",
        "###P.#...",
        "######...",
    ]);
    let cfg_no_wj = PlatformerReachConfig {
        max_jump_height_tiles: 2.5,
        max_jump_distance_tiles: 4.0,
        allow_wall_jump: false,
        ..Default::default()
    };
    let r_no_wj = solve_platformer_reachability(&level, &cfg_no_wj).unwrap();
    assert!(
        !r_no_wj.reachable,
        "chimney should be unscalable without wall-jump: {r_no_wj:?}"
    );

    let cfg_wj = PlatformerReachConfig {
        allow_wall_jump: true,
        wall_jump_height_tiles: 2.5,
        wall_jump_distance_tiles: 3.0,
        ..cfg_no_wj
    };
    let r_wj = solve_platformer_reachability(&level, &cfg_wj).unwrap();
    assert!(
        r_wj.reachable,
        "chimney should be scalable with wall-jump: {r_wj:?}"
    );
    assert!(r_wj.solution_edges.contains(&PlatformerEdgeKind::WallJump));
}

#[test]
fn moving_platform_bridge_link_bidirectional_and_one_way() {
    // Huge 9-tile chasm impossible to jump.
    let level = platformer_level(&["...............", ".P...........X.", "###vvvvvvvvv###"]);
    let base_cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.0,
        max_jump_distance_tiles: 4.0,
        ..Default::default()
    };
    let r_no_link = solve_platformer_reachability(&level, &base_cfg).unwrap();
    assert!(!r_no_link.reachable);

    let with_bridge = PlatformerReachConfig {
        moving_platform_links: vec![MovingPlatformLink::bidirectional((2, 1), (12, 1))],
        ..base_cfg.clone()
    };
    let r_bridge = solve_platformer_reachability(&level, &with_bridge).unwrap();
    assert!(
        r_bridge.reachable,
        "moving platform bridge should connect chasm: {r_bridge:?}"
    );
    assert!(
        r_bridge
            .solution_edges
            .contains(&PlatformerEdgeKind::MovingPlatform)
    );

    // Reverse-only one-way moving platform cannot carry player forward to exit.
    let wrong_dir = PlatformerReachConfig {
        moving_platform_links: vec![MovingPlatformLink::one_way((12, 1), (2, 1))],
        ..base_cfg
    };
    let r_wrong = solve_platformer_reachability(&level, &wrong_dir).unwrap();
    assert!(!r_wrong.reachable);
}

#[test]
fn drop_into_trapped_pit_reports_dead_end_softlock() {
    let level = platformer_level(&[
        "..........",
        ".P.....X..",
        "###...####",
        "..#...#...",
        "..#...#...",
        "..#...#...",
        "..#...#...",
        "..#####...",
    ]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 2.5,
        max_jump_distance_tiles: 5.0,
        ..Default::default()
    };
    let report = solve_platformer_reachability(&level, &cfg).unwrap();
    assert!(!report.reachable);
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "dead_end_softlock"),
        "expected dead_end_softlock for trapped pit: {report:?}"
    );
}

#[test]
fn mid_air_shard_collected_along_jump_arc() {
    let level = platformer_level(&[".........", "...S.....", ".P....X..", "###..####"]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.0,
        max_jump_distance_tiles: 5.0,
        ..Default::default()
    };
    let report = solve_platformer_reachability(&level, &cfg).unwrap();
    assert!(
        report.reachable,
        "mid-air shard on arc should be collected: {report:?}"
    );
    assert!(report.unreached_targets.is_empty());
}

#[test]
fn from_world_envelope_and_input_validation() {
    // Matches default PlatformerConfig physics (H=48.4, D=106.7, tile_size=16).
    let cfg = PlatformerReachConfig::from_world_envelope(48.0, 96.0, 16).unwrap();
    assert!((cfg.max_jump_height_tiles - 3.0).abs() < 1e-6);
    assert!((cfg.max_jump_distance_tiles - 6.0).abs() < 1e-6);

    assert!(PlatformerReachConfig::from_world_envelope(48.0, 96.0, 0).is_err());
    assert!(PlatformerReachConfig::from_world_envelope(f32::NAN, 96.0, 16).is_err());
    assert!(PlatformerReachConfig::from_world_envelope(48.0, -1.0, 16).is_err());

    let level = platformer_level(&[".....", ".P.X.", "#####"]);
    let bad_link = PlatformerReachConfig {
        moving_platform_links: vec![MovingPlatformLink::bidirectional((0, 0), (1, 1))],
        ..Default::default()
    };
    assert!(solve_platformer_reachability(&level, &bad_link).is_err());

    let tiny_limit = PlatformerReachConfig {
        max_expanded_states: 1,
        ..Default::default()
    };
    assert_eq!(
        solve_platformer_reachability(&level, &tiny_limit)
            .unwrap_err()
            .code(),
        "ERR_SOLVER_LIMIT"
    );
}

#[test]
fn determinism_across_repeated_runs() {
    let level = platformer_level(&[
        "................",
        "......S...X.....",
        ".....===..####..",
        ".T.K.......D....",
        "#####..G..####..",
        "................",
        "#P...===........",
        "#####...#####...",
    ]);
    let cfg = PlatformerReachConfig {
        max_jump_height_tiles: 3.5,
        max_jump_distance_tiles: 5.5,
        allow_one_way_drop: true,
        allow_wall_jump: true,
        moving_platform_links: vec![MovingPlatformLink::bidirectional((1, 6), (1, 3))],
        ..Default::default()
    };

    let baseline = solve_platformer_reachability(&level, &cfg).unwrap();
    let baseline_json = serde_json::to_string(&baseline).unwrap();
    for run in 0..10 {
        let current = solve_platformer_reachability(&level, &cfg).unwrap();
        let current_json = serde_json::to_string(&current).unwrap();
        assert_eq!(current, baseline, "run {run} diverged");
        assert_eq!(current_json, baseline_json, "run {run} JSON diverged");
    }
}

#[test]
fn top_down_solver_remains_unchanged() {
    let level = platformer_level(&["#######", "#KPD.X#", "#######"]);
    let report = solve_level_reachability(&level, 12.0).unwrap();
    assert!(report.reachable);
    assert!(report.softlocks.is_empty());
    assert!(report.unreached_targets.is_empty());
}
