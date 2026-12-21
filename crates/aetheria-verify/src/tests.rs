use super::*;
use aetheria_ecs::{Component, World};
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, HoldMode, InputFrame,
    InputScript, InvariantViolation, Severity, TickPhase,
};
use aetheria_spec::{CompiledLevel, DiagnosticSeverity, InvariantDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TestPos {
    x: f32,
    y: f32,
}

impl Component for TestPos {
    const NAME: &'static str = "core.transform2d";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct TestHp {
    hp_bp: i64,
    max_hp_bp: i64,
}

impl Component for TestHp {
    const NAME: &'static str = "combat.health";
}

fn level_from_ascii(rows: &[&str], margin: f32) -> CompiledLevel {
    let height = rows.len() as u32;
    let width = rows[0].len() as u32;
    let mut tiles = Vec::with_capacity((width * height) as usize);
    let mut entry_positions = Vec::new();
    let mut legend = BTreeMap::new();
    legend.insert("#".to_string(), "wall_solid".to_string());
    legend.insert(".".to_string(), "floor_stone".to_string());
    legend.insert("P".to_string(), "spawn:player".to_string());
    legend.insert("K".to_string(), "spawn:key_bronze".to_string());
    legend.insert("D".to_string(), "door_locked:key_bronze".to_string());
    legend.insert("X".to_string(), "door_exit".to_string());
    legend.insert(">".to_string(), "one_way:east".to_string());

    for (r, row) in rows.iter().enumerate() {
        for (c, ch) in row.chars().enumerate() {
            let tag = match ch {
                '#' => "wall_solid",
                '.' => "floor_stone",
                'P' => {
                    entry_positions.push((c as u32, r as u32));
                    "spawn:player"
                }
                'K' => "spawn:key_bronze",
                'D' => "door_locked:key_bronze",
                'X' => "door_exit",
                '>' => "one_way:east",
                _ => "floor_stone",
            };
            tiles.push(tag.to_string());
        }
    }

    CompiledLevel {
        id: "test_floor".to_string(),
        tile_size: 16,
        theme: "crypt".to_string(),
        width,
        height,
        tiles,
        legend,
        entry: "spawn_main".to_string(),
        exit: "door_exit".to_string(),
        entry_positions,
        player_clearance_margin: margin,
        connections: Vec::new(),
    }
}

#[test]
fn wiring_smoke() {
    assert_eq!(crate_name(), "aetheria-verify");
    assert_eq!(aetheria_sim::crate_name(), "aetheria-sim");
}

#[test]
fn invariants_fail_fast_vs_collect_all() {
    let mut world = World::new();
    world.register::<TestPos>();
    world.register::<TestHp>();
    let e0 = world.spawn().unwrap();
    world.insert(e0, TestPos { x: 1.0, y: 2.0 }).unwrap();
    world
        .insert(
            e0,
            TestHp {
                hp_bp: 150,
                max_hp_bp: 100,
            },
        )
        .unwrap();

    let defs = vec![
        InvariantDef {
            id: "no_wall_tunneling".to_string(),
            kind: "max_penetration".to_string(),
            severity: DiagnosticSeverity::Error,
            max_depth: Some(1.0),
            components: None,
            component: None,
            field: None,
            min: None,
            max: None,
            max_field: None,
            max_us: None,
        },
        InvariantDef {
            id: "finite_transforms".to_string(),
            kind: "finite_components".to_string(),
            severity: DiagnosticSeverity::Fatal,
            max_depth: None,
            components: Some(vec!["core.transform2d".to_string()]),
            component: None,
            field: None,
            min: None,
            max: None,
            max_field: None,
            max_us: None,
        },
        InvariantDef {
            id: "hp_within_bounds".to_string(),
            kind: "field_range".to_string(),
            severity: DiagnosticSeverity::Error,
            max_depth: None,
            components: None,
            component: Some("combat.health".to_string()),
            field: Some("hp_bp".to_string()),
            min: Some(0),
            max: None,
            max_field: Some("max_hp_bp".to_string()),
            max_us: None,
        },
        InvariantDef {
            id: "tick_budget_us".to_string(),
            kind: "tick_duration_max".to_string(),
            severity: DiagnosticSeverity::Warn,
            max_depth: None,
            components: None,
            component: None,
            field: None,
            min: None,
            max: None,
            max_field: None,
            max_us: Some(2000),
        },
    ];

    let suite = InvariantSuite::from_defs(&defs).unwrap();
    let ctx = InvariantCtx {
        tick: Tick::new(42),
        world: &world,
        max_penetration_depth: 2.5,
        tick_duration_us: 3500,
        entity_cap: 100,
    };

    let fail_fast = suite.evaluate(&ctx, InvariantMode::FailFast);
    assert_eq!(fail_fast.len(), 1);
    assert_eq!(fail_fast[0].rule_id, "no_wall_tunneling");

    let collected = suite.evaluate(&ctx, InvariantMode::CollectAll);
    assert_eq!(collected.len(), 3);
    let ids: Vec<&str> = collected.iter().map(|v| v.rule_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["no_wall_tunneling", "hp_within_bounds", "tick_budget_us"]
    );
}

#[test]
fn reachability_solvable_key_lock_level() {
    let level = level_from_ascii(
        &[
            "###########",
            "#P..K#...X#",
            "#....D....#",
            "#....#....#",
            "###########",
        ],
        1.25,
    );
    let report = solve_level_reachability(&level, 12.0).unwrap();
    assert!(report.reachable);
    assert!(report.unreached_targets.is_empty());
    assert!(report.softlocks.is_empty());
    assert!(report.clearance_issues.is_empty());
    assert!(report.solution_path.len() >= 2);
}

#[test]
fn reachability_detects_unreachable_exit() {
    let level = level_from_ascii(&["#########", "#P..#..X#", "#...#...#", "#########"], 1.25);
    let report = solve_level_reachability(&level, 12.0).unwrap();
    assert!(!report.reachable);
    assert_eq!(report.unreached_targets, vec!["door_exit".to_string()]);
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "unreachable_exit")
    );
}

#[test]
fn reachability_detects_self_locking_key() {
    let level = level_from_ascii(
        &[
            "###########",
            "#P...#K..X#",
            "#....D....#",
            "#....#....#",
            "###########",
        ],
        1.25,
    );
    let report = solve_level_reachability(&level, 12.0).unwrap();
    assert!(!report.reachable);
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "self_locking_key")
    );
}

#[test]
fn reachability_detects_narrow_corridor_clearance() {
    let level = level_from_ascii(
        &[
            "###########",
            "#P..###..X#",
            "#.........#",
            "#...###...#",
            "###########",
        ],
        1.25,
    );
    // Player diameter 14.0 * 1.25 = 17.5 > 16.0 (single-tile corridor).
    let report = solve_level_reachability(&level, 14.0).unwrap();
    assert!(report.reachable);
    assert!(!report.clearance_issues.is_empty());
    assert!(
        report
            .clearance_issues
            .iter()
            .all(|c| c.measured_width == 16.0)
    );
}

#[test]
fn reachability_detects_one_way_dead_end_softlock() {
    let level = level_from_ascii(
        &[
            "###########",
            "#P...#...X#",
            "#....>....#",
            "#...#..####",
            "#...#..#..#",
            "#...#..>..#",
            "###########",
        ],
        1.25,
    );
    let report = solve_level_reachability(&level, 12.0).unwrap();
    assert!(
        report
            .softlocks
            .iter()
            .any(|s| s.kind == "dead_end_softlock"),
        "expected dead_end_softlock, got {:?}",
        report.softlocks
    );
}

#[test]
fn reachability_enforces_solver_limit() {
    let level = level_from_ascii(
        &["###########", "#P..K#...X#", "#....D....#", "###########"],
        1.25,
    );
    let err = solve_level_reachability_with_limit(&level, 12.0, 1).unwrap_err();
    assert_eq!(err.code(), "ERR_SOLVER_LIMIT");
}

struct SyntheticBot {
    seed: u64,
    worker_idx: u32,
}

impl BotPolicy for SyntheticBot {
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
        assert_eq!(seed, self.seed);
        assert_eq!(worker_idx, self.worker_idx);
        let mut cov = BTreeSet::new();
        let bucket = CoverageBucket::from_tile(
            (seed % 4) as u32,
            (seed % 17) as i32,
            ((seed >> 4) % 13) as i32,
            (seed % 4) as u8,
            "move",
            "step",
        );
        cov.insert(bucket.fingerprint().to_hex());

        let mut violations = Vec::new();
        let mut failures = Vec::new();
        let mut first_violation_tick = None;
        if worker_idx.is_multiple_of(11) {
            let tick = Tick::new(10 + (seed % 20));
            first_violation_tick = Some(tick);
            violations.push(InvariantViolation {
                rule_id: "no_wall_tunneling".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: Vec::new(),
                detail: format!("seed {seed}"),
            });
            let mut script = InputScript::new();
            script.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 0, 0, BUTTON_DASH));
            failures.push(RecordedFailure {
                signature: FailureSignature::new(
                    "no_wall_tunneling",
                    vec!["player".to_string(), "wall_solid".to_string()],
                    TickPhase::InvariantCheck,
                ),
                seed,
                first_violation_tick: tick,
                input_script: script,
            });
        }

        SessionResult {
            bot_class: BotClass::Fuzz,
            worker_idx,
            seed,
            ticks_run: max_ticks,
            final_hash: StateHash::from_bytes(*blake3::hash(&seed.to_le_bytes()).as_bytes()),
            first_violation_tick,
            violations,
            coverage_buckets: cov,
            failures,
            won: first_violation_tick.is_none(),
        }
    }
}

#[test]
fn parallel_playtest_is_byte_identical_across_thread_counts() {
    let make_report = |threads: usize| -> String {
        let mut cfg = PlaytestConfig::uniform(0xDEAD_BEEF_1234, BotClass::Fuzz, 100, 60);
        cfg.thread_count = Some(threads);
        let report = run_playtest(&cfg, |_class, worker_idx, seed| {
            Box::new(SyntheticBot { seed, worker_idx })
        })
        .unwrap();
        assert_eq!(report.total_sessions, 100);
        assert!(!report.crash_clusters.is_empty());
        serde_json::to_string(&report).unwrap()
    };

    let json_1 = make_report(1);
    let json_4 = make_report(4);
    let json_8 = make_report(8);

    assert_eq!(json_1, json_4);
    assert_eq!(json_1, json_8);
}

#[test]
fn minimizer_shrinks_500_tick_script_preserving_signature() {
    let target_sig = FailureSignature::new(
        "no_wall_tunneling",
        vec!["wall_solid".to_string(), "player".to_string()],
        TickPhase::InvariantCheck,
    );

    // 500-tick sparse script with noise before/after a 12-tick dash sequence at ticks 200..212.
    let mut script = InputScript::with_hold_mode(HoldMode::HoldLast);
    for t in (0..200).step_by(10) {
        script.set_frame(
            Tick::new(t),
            InputFrame::new(0, 0, 1, 100, 0, BUTTON_SECONDARY),
        );
    }
    for t in 200..212 {
        script.set_frame(
            Tick::new(t),
            InputFrame::new(0, 1, 0, 32000, 0, BUTTON_DASH | BUTTON_USE_ITEM),
        );
    }
    for t in (212..500).step_by(10) {
        script.set_frame(
            Tick::new(t),
            InputFrame::new(0, -1, 0, 0, 0, BUTTON_PRIMARY),
        );
    }

    // Bug triggers whenever there exist >= 12 frames holding move_x == 1 and BUTTON_DASH.
    let runner = |cand: &InputScript| -> Option<FailureSignature> {
        let mut dash_ticks = 0u32;
        for list in cand.frames.values() {
            for f in list {
                if f.move_x == 1 && f.has_button(BUTTON_DASH) {
                    dash_ticks += 1;
                }
            }
        }
        if dash_ticks >= 12 {
            Some(target_sig.clone())
        } else {
            None
        }
    };

    let report = minimize_input_script(&script, &target_sig, runner, DEFAULT_MAX_MINIMIZE_ATTEMPTS);
    assert!(report.preserved);
    assert_eq!(report.signature, target_sig);
    assert_eq!(report.minimized_entries, 12);
    assert!(
        report.minimized_last_tick <= 25,
        "expected minimized_last_tick <= 25, got {}",
        report.minimized_last_tick
    );
    // Irrelevant USE_ITEM flag and aim vector should have been stripped.
    for list in report.minimized_script.frames.values() {
        for f in list {
            assert!(f.has_button(BUTTON_DASH));
            assert!(!f.has_button(BUTTON_USE_ITEM));
            assert_eq!(f.aim_x, 0);
            assert_eq!(f.aim_y, 0);
        }
    }
}

#[test]
fn crash_clustering_deduplicates_and_picks_shortest() {
    let sig_a = FailureSignature::new(
        "no_wall_tunneling",
        vec!["wall".to_string(), "player".to_string()],
        TickPhase::InvariantCheck,
    );
    let sig_a_reordered = FailureSignature::new(
        "no_wall_tunneling",
        vec!["player".to_string(), "wall".to_string()],
        TickPhase::InvariantCheck,
    );
    assert_eq!(sig_a.cluster_key(), sig_a_reordered.cluster_key());

    let mut long = InputScript::new();
    long.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 0, 0, 0));
    long.set_frame(Tick::new(1), InputFrame::new(0, 1, 0, 0, 0, 0));
    long.set_frame(Tick::new(2), InputFrame::new(0, 1, 0, 0, 0, 0));

    let mut short = InputScript::new();
    short.set_frame(Tick::new(0), InputFrame::new(0, 1, 0, 0, 0, BUTTON_DASH));

    let clusters = cluster_failures(&[
        RecordedFailure {
            signature: sig_a,
            seed: 99,
            first_violation_tick: Tick::new(10),
            input_script: long,
        },
        RecordedFailure {
            signature: sig_a_reordered,
            seed: 7,
            first_violation_tick: Tick::new(5),
            input_script: short.clone(),
        },
    ]);

    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].count, 2);
    assert_eq!(clusters[0].affected_seeds, vec![7, 99]);
    assert_eq!(clusters[0].shortest_len, 1);
    assert_eq!(clusters[0].shortest_script, short);
}
