use std::collections::BTreeMap;

use aetheria_blueprint::blueprint_schema_registry;
use aetheria_spec::{CompiledProject, compile_project};
use serde_json::Value;

use crate::blueprint_bots::run_blueprint_session;
use crate::feel::{
    FeelConfig, compute_palette_contrast_from_files, evaluate_roguelike_project_feel,
};
use crate::playtest::{BotClass, derive_worker_seed};
use crate::reachability::solve_level_reachability;

use super::oracles_ext::evaluate_oracle_ext;
use super::types::TaskManifest;

pub(super) fn compile_toml_subset(
    files: &BTreeMap<String, String>,
) -> Result<CompiledProject, Vec<String>> {
    let toml_files: BTreeMap<String, String> = files
        .iter()
        .filter(|(k, _)| k.ends_with(".toml"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let registry = blueprint_schema_registry();
    compile_project(&toml_files, Some(&registry)).map_err(|report| {
        report
            .diagnostics
            .into_iter()
            .map(|d| format!("[{}] {}:{} {}", d.rule_id, d.file, d.line, d.message))
            .collect()
    })
}

pub(super) fn primary_level_id(proj: &CompiledProject) -> Option<String> {
    for preferred in ["floor_01_hub", "stage_01_ascent"] {
        if proj.levels.contains_key(preferred) {
            return Some(preferred.to_string());
        }
    }
    proj.levels.keys().next().cloned()
}

pub(super) fn hash_diags_and_state(passed: bool, diags: &[String], extra: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"aetheria:agent_oracle:v1:");
    h.update(&[u8::from(passed)]);
    for d in diags {
        h.update(&(d.len() as u32).to_le_bytes());
        h.update(d.as_bytes());
    }
    h.update(extra.as_bytes());
    h.finalize().to_hex().to_string()
}

pub(super) fn evaluate_oracle(
    manifest: &TaskManifest,
    files: &BTreeMap<String, String>,
) -> (bool, Vec<String>, String) {
    let mut diags = Vec::new();
    let mut extra = String::new();

    let passed = match manifest.oracle_id.as_str() {
        "bugfix_wall_clip_replay" => {
            let max_allowed = manifest
                .oracle_params
                .get("max_penetration_depth")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let mut ok = true;
            match compile_toml_subset(files) {
                Ok(proj) => {
                    extra.push_str(&proj.spec_hash.to_hex());
                    let inv = proj.invariants.iter().find(|i| i.id == "no_wall_tunneling");
                    match inv.and_then(|i| i.max_depth) {
                        Some(d) if f64::from(d) <= max_allowed && d.is_finite() && d >= 0.0 => {
                            diags.push(format!("ok: no_wall_tunneling.max_depth={d}"));
                        }
                        other => {
                            ok = false;
                            diags.push(format!(
                                "fail: expected no_wall_tunneling.max_depth <= {max_allowed}, got {other:?}"
                            ));
                        }
                    }
                    // Verify committed regression replay fixture parses cleanly and reports no clip.
                    match files.get("replays/wall_clip.replay.json") {
                        Some(replay_src) => match serde_json::from_str::<Value>(replay_src) {
                            Ok(val) => {
                                let pen = val
                                    .get("observed_max_penetration")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(f64::INFINITY);
                                if pen <= max_allowed {
                                    diags.push(format!(
                                        "ok: replay penetration {pen} <= {max_allowed}"
                                    ));
                                } else {
                                    ok = false;
                                    diags.push(format!(
                                        "fail: replay penetration {pen} exceeds {max_allowed}"
                                    ));
                                }
                            }
                            Err(e) => {
                                ok = false;
                                diags.push(format!("fail: invalid replay json: {e}"));
                            }
                        },
                        None => {
                            ok = false;
                            diags.push("fail: missing replays/wall_clip.replay.json".to_string());
                        }
                    }
                    // Also run a short live sim step to confirm zero violations on holdout seed.
                    let seed = manifest.holdout_seeds.first().copied().unwrap_or(42);
                    if let Some(level_id) = primary_level_id(&proj) {
                        match run_blueprint_session(
                            Some(&proj),
                            &level_id,
                            seed,
                            0,
                            90,
                            BotClass::Search,
                            None,
                        ) {
                            Ok((session, _)) => {
                                if session.violations.is_empty() {
                                    diags.push(format!("ok: 0 violations on seed {seed}"));
                                } else {
                                    ok = false;
                                    diags.push(format!(
                                        "fail: {} violations on seed {seed}",
                                        session.violations.len()
                                    ));
                                }
                                extra.push_str(&session.final_hash.to_hex());
                            }
                            Err(e) => {
                                ok = false;
                                diags.push(format!("fail: sim error: {e}"));
                            }
                        }
                    }
                }
                Err(errs) => {
                    ok = false;
                    diags.extend(errs);
                }
            }
            ok
        }

        "bugfix_stuck_door_softlock" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = proj
                    .levels
                    .get("floor_01_hub")
                    .or_else(|| proj.levels.values().next())
                else {
                    diags.push("fail: no level found".to_string());
                    return (
                        false,
                        diags.clone(),
                        hash_diags_and_state(false, &diags, &extra),
                    );
                };
                match solve_level_reachability(level, 12.0) {
                    Ok(report) => {
                        let ok = report.reachable && report.softlocks.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: level `{}` reachable with 0 softlocks (path len {})",
                                level.id,
                                report.solution_path.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: reachable={} unreached={:?} softlocks={:?}",
                                report.reachable, report.unreached_targets, report.softlocks
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "bugfix_cooldown_monotonicity" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_cd = manifest
                    .oracle_params
                    .get("min_cooldown_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let mut ok = !proj.weapons.is_empty();
                for (id, w) in &proj.weapons {
                    if w.cooldown_ticks < min_cd {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` cooldown_ticks={} < {min_cd}",
                            w.cooldown_ticks
                        ));
                    }
                    if w.burst_count > 1 && w.burst_spacing_ticks == 0 {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` burst_count={} with burst_spacing_ticks=0",
                            w.burst_count
                        ));
                    }
                    if w.damage_bp <= 0 {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` damage_bp={} must be > 0",
                            w.damage_bp
                        ));
                    }
                }
                if ok {
                    diags.push(format!(
                        "ok: all {} weapons satisfy cooldown monotonicity >= {min_cd}",
                        proj.weapons.len()
                    ));
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_win_rate_band" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_wr = manifest
                    .oracle_params
                    .get("min_win_rate")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5);
                let max_wr = manifest
                    .oracle_params
                    .get("max_win_rate")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                let max_ticks = manifest
                    .oracle_params
                    .get("max_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(360);
                let level_id =
                    primary_level_id(&proj).unwrap_or_else(|| "floor_01_hub".to_string());
                let seeds = if manifest.holdout_seeds.is_empty() {
                    vec![101u64, 202, 303, 404]
                } else {
                    manifest.holdout_seeds.clone()
                };
                let mut wins = 0usize;
                let mut violations = 0usize;
                for (i, &base_seed) in seeds.iter().enumerate() {
                    let seed = derive_worker_seed(base_seed, BotClass::Search, i as u32);
                    match run_blueprint_session(
                        Some(&proj),
                        &level_id,
                        seed,
                        i as u32,
                        max_ticks,
                        BotClass::Search,
                        None,
                    ) {
                        Ok((session, _)) => {
                            if session.won {
                                wins += 1;
                            }
                            violations += session.violations.len();
                            extra.push_str(&session.final_hash.to_hex());
                        }
                        Err(e) => {
                            diags.push(format!("fail: sim error on seed {seed}: {e}"));
                            return (
                                false,
                                diags.clone(),
                                hash_diags_and_state(false, &diags, &extra),
                            );
                        }
                    }
                }
                let wr = wins as f64 / seeds.len().max(1) as f64;
                let ok = wr >= min_wr && wr <= max_wr && violations == 0;
                diags.push(format!(
                    "{}: win_rate={wr:.2} ({wins}/{}), target=[{min_wr:.2}, {max_wr:.2}], violations={violations}",
                    if ok { "ok" } else { "fail" },
                    seeds.len()
                ));
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_ttk_window" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_ttk = manifest
                    .oracle_params
                    .get("min_ttk_p50")
                    .and_then(Value::as_f64)
                    .unwrap_or(10.0);
                let max_ttk = manifest
                    .oracle_params
                    .get("max_ttk_p50")
                    .and_then(Value::as_f64)
                    .unwrap_or(240.0);
                let max_ticks = manifest
                    .oracle_params
                    .get("max_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(480);
                let contrast = compute_palette_contrast_from_files(files);
                let feel_cfg = FeelConfig {
                    level_id: primary_level_id(&proj),
                    base_seed: manifest.holdout_seeds.first().copied().unwrap_or(777),
                    seed_count: 2,
                    max_ticks,
                    bands_override: None,
                };
                match evaluate_roguelike_project_feel(
                    &proj,
                    &feel_cfg,
                    contrast,
                    &Default::default(),
                ) {
                    Ok(report) => {
                        let ttk = &report.ttk_distribution_ticks;
                        let ok = ttk.sample_count > 0 && ttk.p50 >= min_ttk && ttk.p50 <= max_ttk;
                        diags.push(format!(
                            "{}: ttk_p50={:.1} (samples={}), target=[{min_ttk:.1}, {max_ttk:.1}]",
                            if ok { "ok" } else { "fail" },
                            ttk.p50,
                            ttk.sample_count
                        ));
                        extra.push_str(&format!("{:.2}:{:.2}", ttk.p50, ttk.p90));
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: feel evaluation error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_loot_table_sum" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let mut ok = !proj.loot_tables.is_empty();
                for (id, table) in &proj.loot_tables {
                    let sum: i64 = table.entries.iter().map(|e| e.weight_bp).sum();
                    if sum != 10_000 {
                        ok = false;
                        diags.push(format!("fail: loot table `{id}` sum={sum} != 10000"));
                    }
                }
                if ok {
                    diags.push(format!(
                        "ok: all {} loot tables sum to exactly 10000 bp",
                        proj.loot_tables.len()
                    ));
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        _ => match evaluate_oracle_ext(manifest, files, &mut diags, &mut extra) {
            Ok(ok) => ok,
            Err(early) => return early,
        },
    };

    let digest = hash_diags_and_state(passed, &diags, &extra);
    (passed, diags, digest)
}
