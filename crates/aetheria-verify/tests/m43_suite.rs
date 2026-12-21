use std::collections::BTreeSet;

use aetheria_math::{StateHash, Tick};
use aetheria_verify::{
    BotClass, BotPolicy, FarmShardRequest, FuzzBlueprintBot, KnobAxis, PlaytestConfig,
    SearchBlueprintBot, SessionResult, StudioRole, SweepConfig, audit_worktree_changes,
    merge_shard_results, partition_seeds, run_farm_shard, run_parameter_sweep, run_playtest,
};

struct SyntheticBot {
    seed: u64,
}

impl BotPolicy for SyntheticBot {
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
        let mut cov = BTreeSet::new();
        cov.insert(format!("bucket_{}_{}", worker_idx % 5, seed & 0x0f));
        let mut digest_in = [0u8; 16];
        digest_in[..8].copy_from_slice(&seed.to_le_bytes());
        digest_in[8..].copy_from_slice(&self.seed.to_le_bytes());
        let final_hash = StateHash::from_bytes(*blake3::hash(&digest_in).as_bytes());
        SessionResult {
            bot_class: BotClass::Fuzz,
            worker_idx,
            seed,
            ticks_run: max_ticks,
            final_hash,
            first_violation_tick: None,
            violations: Vec::new(),
            coverage_buckets: cov,
            failures: Vec::new(),
            won: (seed & 1) == 0,
        }
    }
}

#[test]
fn live_blueprint_search_and_fuzz_bots_run_cleanly() {
    let mut search = SearchBlueprintBot {
        level_id: "floor_01_hub".to_string(),
    };
    let s_res = search.run_session(42, 0, 120);
    assert_eq!(s_res.bot_class, BotClass::Search);
    assert!(s_res.ticks_run > 0);
    assert!(!s_res.coverage_buckets.is_empty());

    let mut fuzz = FuzzBlueprintBot {
        level_id: "floor_01_hub".to_string(),
    };
    let f_res = fuzz.run_session(42, 0, 120);
    assert_eq!(f_res.bot_class, BotClass::Fuzz);
    assert!(f_res.ticks_run > 0);
    assert!(!f_res.coverage_buckets.is_empty());

    // Deterministic repeatability for same seed.
    let s_res_2 = search.run_session(42, 0, 120);
    assert_eq!(s_res.final_hash, s_res_2.final_hash);
}

#[test]
fn parameter_sweep_is_byte_identical_across_thread_counts_and_ranks_pareto() {
    let make_cfg = |threads: usize| SweepConfig {
        level_id: "floor_01_hub".to_string(),
        base_seed: 100,
        seeds_per_variant: 2,
        max_ticks: 90,
        bot_class: BotClass::Search,
        target_win_rate_min: 0.4,
        target_win_rate_max: 0.8,
        thread_count: Some(threads),
        axes: vec![
            KnobAxis {
                target: "weapon.pulse_carbine".to_string(),
                field: "damage_bp".to_string(),
                values: vec![1200.0, 2400.0],
            },
            KnobAxis {
                target: "enemy.slime_basic".to_string(),
                field: "move_speed".to_string(),
                values: vec![32.0, 64.0],
            },
        ],
    };

    let r1 = run_parameter_sweep(&make_cfg(1)).unwrap();
    let r4 = run_parameter_sweep(&make_cfg(4)).unwrap();
    assert_eq!(r1.total_variants, 4);
    assert_eq!(r1.total_sessions, 8);
    assert!(!r1.recommendations.is_empty());
    assert!(r1.variants.iter().any(|v| v.pareto_rank == 0));

    let j1 = serde_json::to_string(&r1).unwrap();
    let j4 = serde_json::to_string(&r4).unwrap();
    assert_eq!(j1, j4);
}

#[test]
fn distributed_farm_merge_matches_single_node_byte_for_byte() {
    let base_seed = 0xCAFE_BABE;
    let total_sessions = 32u32;
    let total_shards = 4u32;

    let single = run_playtest(
        &PlaytestConfig {
            base_seed,
            workers: (0..total_sessions).map(|i| (BotClass::Fuzz, i)).collect(),
            max_ticks: 50,
            thread_count: Some(4),
        },
        |_, _, seed| Box::new(SyntheticBot { seed }),
    )
    .unwrap();

    // Verify partition_seeds is disjoint and covers 0..total_sessions.
    let mut covered = BTreeSet::new();
    for shard_id in 0..total_shards {
        for (idx, _) in partition_seeds(base_seed, total_sessions, shard_id, total_shards).unwrap()
        {
            assert!(covered.insert(idx));
        }
    }
    assert_eq!(covered.len(), total_sessions as usize);

    // Run shards in reverse order to ensure merge is order-independent.
    let mut shards = Vec::new();
    for shard_id in (0..total_shards).rev() {
        let req = FarmShardRequest {
            base_seed,
            bot_class: BotClass::Fuzz,
            total_sessions,
            max_ticks: 50,
            shard_id,
            total_shards,
            thread_count: Some(1),
        };
        shards.push(run_farm_shard(&req, |_, _, seed| Box::new(SyntheticBot { seed })).unwrap());
    }

    let merged = merge_shard_results(&shards).unwrap();
    assert_eq!(
        serde_json::to_string(&merged).unwrap(),
        serde_json::to_string(&single).unwrap()
    );

    // Reject missing shard.
    assert!(merge_shard_results(&shards[..3]).is_err());

    // Reject duplicate shard.
    let mut dup = shards.clone();
    dup[0] = dup[1].clone();
    assert!(merge_shard_results(&dup).is_err());

    // Reject tampered shard hash.
    let mut tampered = shards;
    tampered[0].shard_hash = StateHash::ZERO;
    assert!(merge_shard_results(&tampered).is_err());
    let _ = Tick::ZERO;
}

#[test]
fn worktree_audit_enforces_roles_and_flags_schema_escalations() {
    let ok_level = audit_worktree_changes(
        StudioRole::LevelDesign,
        &[
            "levels/floor_02.toml".to_string(),
            "prefabs/goblin.toml".to_string(),
        ],
    );
    assert!(ok_level.passed);
    assert!(ok_level.forbidden_violations.is_empty());
    assert!(ok_level.escalations.is_empty());

    let bad_level = audit_worktree_changes(
        StudioRole::LevelDesign,
        &[
            "levels/floor_02.toml".to_string(),
            "crates/aetheria-sim/src/runner.rs".to_string(),
        ],
    );
    assert!(!bad_level.passed);
    assert_eq!(
        bad_level.forbidden_violations,
        vec!["crates/aetheria-sim/src/runner.rs"]
    );

    let ok_balance = audit_worktree_changes(
        StudioRole::Balance,
        &[
            "tables/weapons.toml".to_string(),
            "invariants/core.toml".to_string(),
        ],
    );
    assert!(ok_balance.passed);

    let bad_qa = audit_worktree_changes(StudioRole::Qa, &["tables/loot.toml".to_string()]);
    assert!(!bad_qa.passed);

    let schema_edit = audit_worktree_changes(
        StudioRole::Systems,
        &[
            "crates/aetheria-ecs/src/schema.rs".to_string(),
            "crates/aetheria-blueprint/src/components.rs".to_string(),
        ],
    );
    assert!(!schema_edit.passed);
    assert!(schema_edit.forbidden_violations.is_empty());
    assert_eq!(schema_edit.escalations.len(), 2);
    assert!(schema_edit.escalations[0].contains("schema_hash escalation"));
}
