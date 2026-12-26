//! Horizon 6 verification suite: `FeelReport` telemetry (`ADR-0011` §4)
//! and 12-task E2E agent iteration benchmark (`ADR-0011` §2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aetheria_verify::{
    ContrastBreakdown, ContrastRegion, EXPECTED_TASK_COUNT, FeelBands, FeelConfig, FeelTickSample,
    TaskCategory, compute_feel_report, compute_tier1_contrast, diff_feel_reports,
    evaluate_project_feel, list_agent_tasks, load_baseline_report, parse_hex_rgb,
    run_agent_bench_suite, run_task_oracle, wcag_contrast_ratio,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

#[test]
fn feel_bands_toml_parses_and_rejects_bad_input() {
    let valid = r#"
# Custom project bands
[feel]
max_input_to_cue_latency_ticks = 3.0
ttk_p50_min_ticks = 12.0
ttk_p50_max_ticks = 240.0
min_hitstop_shake_density = 1.0
max_hitstop_shake_density = 60.0
min_movement_coverage_pct = 15.0
max_stuck_time_ratio = 0.2
min_contrast_wcag_hud = 4.5
min_contrast_wcag_actor = 3.0
rolling_window_ticks = 600
sample_stride_ticks = 30
stuck_displacement_epsilon = 0.1
"#;
    let bands = FeelBands::from_toml_str(valid).expect("valid feel.toml");
    assert_eq!(bands.max_input_to_cue_latency_ticks, 3.0);
    assert_eq!(bands.ttk_p50_min_ticks, 12.0);
    assert_eq!(bands.ttk_p50_max_ticks, 240.0);
    assert_eq!(bands.sample_stride_ticks, 30);

    assert!(FeelBands::from_toml_str("[feel]\nunknown_key = 1\n").is_err());
    assert!(
        FeelBands::from_toml_str("[feel]\nttk_p50_min_ticks = 500\nttk_p50_max_ticks = 100\n")
            .is_err()
    );
}

#[test]
fn wcag_contrast_tier1_rgba_and_hex_helpers() {
    assert_eq!(parse_hex_rgb("#FFFFFF"), Some((255, 255, 255)));
    assert_eq!(parse_hex_rgb("#0F172A"), Some((15, 23, 42)));
    assert_eq!(parse_hex_rgb("bad"), None);

    let bw = wcag_contrast_ratio((255, 255, 255), (0, 0, 0));
    assert!((bw - 21.0).abs() < 1e-6, "expected 21:1, got {bw}");

    // 16x16 dark slate RGBA image with a bright white HUD box and sky-blue actor box.
    let (w, h) = (16u32, 16u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [15, 23, 42, 255];
    }
    let fill_box = |buf: &mut [u8], bx: u32, by: u32, bw: u32, bh: u32, color: [u8; 4]| {
        for y in by..by + bh {
            for x in bx..bx + bw {
                let idx = ((y * w + x) * 4) as usize;
                buf[idx..idx + 4].copy_from_slice(&color);
            }
        }
    };
    fill_box(&mut rgba, 2, 2, 4, 4, [248, 250, 252, 255]);
    fill_box(&mut rgba, 9, 9, 4, 4, [56, 189, 248, 255]);

    let breakdown = compute_tier1_contrast(
        &rgba,
        w,
        h,
        &[ContrastRegion {
            x: 9,
            y: 9,
            width: 4,
            height: 4,
        }],
        &[ContrastRegion {
            x: 2,
            y: 2,
            width: 4,
            height: 4,
        }],
    );
    assert_eq!(breakdown.source, "tier1_frame");
    assert!(breakdown.hud_median >= 15.0, "got {}", breakdown.hud_median);
    assert!(
        breakdown.actor_median >= 7.0,
        "got {}",
        breakdown.actor_median
    );
}

#[test]
fn compute_feel_report_aggregates_all_metrics_and_deltas() {
    let mut samples = Vec::new();
    for tick in 1..=600u64 {
        let action = tick % 30 == 1;
        let stuck = tick % 10 == 0;
        samples.push(FeelTickSample {
            tick,
            action_input_pressed: action,
            movement_input_held: true,
            displacement: if stuck { 0.02 } else { 2.0 },
            velocity_responded: action,
            cue_emitted: tick % 30 == 2,
            hitstop_shake_events: u32::from(tick % 60 == 0),
            combat_interaction_events: u32::from(tick % 20 == 0),
            visited_tile: Some((((tick / 30) % 20) as u32, 1)),
        });
    }
    let contrast = ContrastBreakdown {
        hud_median: 12.0,
        actor_median: 6.0,
        source: "tier1_frame".to_string(),
    };
    let bands = FeelBands::default();
    let baseline = compute_feel_report(
        "test-game",
        "lvl-1",
        99,
        &[samples],
        &[20, 40, 60, 80, 120],
        40,
        contrast.clone(),
        &bands,
    );
    assert_eq!(baseline.ticks_sampled, 600);
    assert_eq!(baseline.input_to_cue_latency_ticks, 0.0);
    assert_eq!(baseline.ttk_distribution_ticks.sample_count, 5);
    assert_eq!(baseline.ttk_distribution_ticks.p25, 40.0);
    assert_eq!(baseline.ttk_distribution_ticks.p50, 60.0);
    assert!((baseline.ttk_distribution_ticks.p90 - 104.0).abs() < 1e-6);
    assert!((baseline.hitstop_shake_density - 10.0).abs() < 1e-6);
    assert!((baseline.movement_coverage_pct - 50.0).abs() < 1e-6);
    assert!((baseline.stuck_time_ratio - 0.1).abs() < 1e-6);
    assert!(!baseline.pacing_intensity_curve.is_empty());
    assert_eq!(baseline.contrast_score_wcag, 9.0);
    assert!(
        baseline.healthy,
        "expected healthy report: {:?}",
        baseline.band_checks
    );

    let worse = compute_feel_report(
        "test-game",
        "lvl-1",
        99,
        &[vec![FeelTickSample {
            tick: 1,
            action_input_pressed: true,
            movement_input_held: true,
            displacement: 0.0,
            velocity_responded: false,
            cue_emitted: false,
            hitstop_shake_events: 0,
            combat_interaction_events: 0,
            visited_tile: Some((0, 0)),
        }]],
        &[100],
        40,
        contrast,
        &bands,
    );
    let delta = diff_feel_reports(&baseline, &worse);
    assert!((delta.ttk_p50_ticks - 40.0).abs() < 1e-6);
    assert!(delta.stuck_time_ratio > 0.8);
}

#[test]
fn feel_report_is_deterministic_on_both_games() {
    let root = repo_root();
    let cfg = FeelConfig {
        level_id: None,
        base_seed: 0x2026_0606,
        seed_count: 2,
        max_ticks: 360,
        bands_override: None,
    };

    for rel in ["games/crypt_roguelike", "games/skybound_platformer"] {
        let dir = root.join(rel);
        let r1 = evaluate_project_feel(&dir, &cfg).expect("feel report run 1");
        let r2 = evaluate_project_feel(&dir, &cfg).expect("feel report run 2");
        let j1 = serde_json::to_string(&r1).expect("serialize run 1");
        let j2 = serde_json::to_string(&r2).expect("serialize run 2");
        assert_eq!(j1, j2, "FeelReport diverged across repeated runs on {rel}");
        assert!(r1.ticks_sampled > 0, "no ticks sampled on {rel}");
        assert!(
            !r1.pacing_intensity_curve.is_empty(),
            "empty pacing curve on {rel}"
        );
        assert!(
            r1.contrast_score_wcag >= 3.0,
            "unexpectedly low WCAG contrast {} on {rel}",
            r1.contrast_score_wcag
        );
        assert!(
            r1.movement_coverage_pct > 0.0,
            "zero movement coverage on {rel}"
        );
    }
}

#[test]
fn agent_bench_lists_12_tasks_across_4_categories_and_passes_all_oracles() {
    let root = repo_root();
    let suite_dir = root.join("benchmarks/agent_tasks");
    let manifests = list_agent_tasks(&suite_dir).expect("list 12 agent tasks");
    assert_eq!(manifests.len(), EXPECTED_TASK_COUNT);

    let mut counts: BTreeMap<TaskCategory, usize> = BTreeMap::new();
    for m in &manifests {
        *counts.entry(m.category).or_insert(0) += 1;
        assert!(!m.allowed_paths.is_empty());
        assert!(!m.allowed_mcp_tools.is_empty());
        assert!(m.token_budget > 0);
        assert!(m.time_budget_ms > 0);
    }
    assert_eq!(counts.get(&TaskCategory::BugfixFromReplay), Some(&3));
    assert_eq!(counts.get(&TaskCategory::BalanceTuning), Some(&3));
    assert_eq!(counts.get(&TaskCategory::LevelAuthoring), Some(&3));
    assert_eq!(counts.get(&TaskCategory::FeatureUiAddition), Some(&3));

    // All 12 starting fixtures must FAIL their oracle (non-trivial tasks).
    let baseline_fixtures =
        run_agent_bench_suite(&suite_dir, false).expect("run baseline fixtures");
    assert_eq!(baseline_fixtures.total_tasks, 12);
    let unexpected_passes: Vec<_> = baseline_fixtures
        .tasks
        .iter()
        .filter(|t| t.passed)
        .map(|t| t.task_id.as_str())
        .collect();
    assert!(
        unexpected_passes.is_empty(),
        "starting fixtures unexpectedly passed: {unexpected_passes:?}"
    );

    // All 12 reference solutions must PASS deterministically.
    let ref_report = run_agent_bench_suite(&suite_dir, true).expect("run reference solutions");
    assert_eq!(ref_report.total_tasks, 12);
    let failures: Vec<_> = ref_report
        .tasks
        .iter()
        .filter(|t| !t.passed || !t.determinism_verified)
        .map(|t| (&t.task_id, &t.oracle_diagnostics))
        .collect();
    assert!(
        failures.is_empty(),
        "reference solution failures: {failures:#?}"
    );
    assert_eq!(ref_report.passed_tasks, 12);
    assert_eq!(ref_report.pass_rate, 1.0);

    // Verify committed baseline.json matches schema & task set.
    let baseline_path = suite_dir.join("baseline.json");
    if baseline_path.exists() {
        let committed = load_baseline_report(&suite_dir).expect("parse baseline.json");
        assert_eq!(committed.total_tasks, 12);
        assert_eq!(committed.passed_tasks, 12);
        assert_eq!(committed.pass_rate, 1.0);
        let c_ids: Vec<&str> = committed.tasks.iter().map(|t| t.task_id.as_str()).collect();
        let r_ids: Vec<&str> = ref_report
            .tasks
            .iter()
            .map(|t| t.task_id.as_str())
            .collect();
        assert_eq!(c_ids, r_ids);
        assert!(committed.tasks.iter().all(|t| t.determinism_verified));
    } else {
        panic!("missing benchmarks/agent_tasks/baseline.json");
    }
}

#[test]
#[ignore = "writes benchmarks/agent_tasks/baseline.json from live reference oracle run"]
fn write_baseline_json() {
    let root = repo_root();
    let suite_dir = root.join("benchmarks/agent_tasks");
    let report = run_agent_bench_suite(&suite_dir, true).expect("run reference solutions");
    let failures: Vec<_> = report
        .tasks
        .iter()
        .filter(|t| !t.passed || !t.determinism_verified)
        .map(|t| (&t.task_id, &t.oracle_diagnostics))
        .collect();
    assert_eq!(report.passed_tasks, 12, "failures: {failures:#?}");
    let json = serde_json::to_string_pretty(&report).expect("serialize baseline");
    std::fs::write(suite_dir.join("baseline.json"), format!("{json}\n"))
        .expect("write baseline.json");
}

#[test]
fn agent_bench_rejects_forbidden_overlay_paths() {
    let root = repo_root();
    let suite_dir = root.join("benchmarks/agent_tasks");
    let manifests = list_agent_tasks(&suite_dir).expect("list tasks");
    let task = manifests
        .iter()
        .find(|m| m.task_id == "balance_03_loot_table_sum")
        .expect("find loot task");

    let temp_overlay = std::env::temp_dir().join("aetheria_forbidden_overlay_test");
    let _ = std::fs::remove_dir_all(&temp_overlay);
    std::fs::create_dir_all(&temp_overlay).unwrap();
    std::fs::write(temp_overlay.join("game.toml"), "tampered").unwrap();

    let res = run_task_oracle(&suite_dir, task, Some(&temp_overlay)).expect("run oracle");
    let _ = std::fs::remove_dir_all(&temp_overlay);
    assert!(!res.passed);
    assert!(
        res.oracle_diagnostics
            .iter()
            .any(|d| d.contains("forbidden edit outside allowed_paths")),
        "expected forbidden path diagnostic, got {:?}",
        res.oracle_diagnostics
    );
}
