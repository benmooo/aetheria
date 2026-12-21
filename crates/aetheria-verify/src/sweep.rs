//! `rayon`-parallel balance parameter sweep optimizer (`M4.3` / `AKA-187`).

use aetheria_blueprint::compile_default_project;
use aetheria_math::{StateHasher, canonicalize_f32};
use aetheria_spec::CompiledProject;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::blueprint_bots::run_blueprint_session;
use crate::error::VerifyError;
use crate::playtest::{BotClass, SessionResult, derive_worker_seed};

/// Single axis in a parameter-sweep Cartesian grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KnobAxis {
    /// Target table entry (e.g., `"weapon.pulse_carbine"`, `"enemy.slime_basic"`).
    pub target: String,
    /// Tunable field name (e.g., `"damage_bp"`, `"cooldown_ticks"`, `"move_speed"`).
    pub field: String,
    /// Candidate finite values to sweep along this axis.
    pub values: Vec<f64>,
}

/// Concrete tuning override applied to one [`SweepVariant`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KnobSetting {
    /// Target table entry.
    pub target: String,
    /// Tunable field name.
    pub field: String,
    /// Applied numeric value.
    pub value: f64,
}

/// One point in the Cartesian parameter sweep grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SweepVariant {
    /// Deterministic variant identifier (e.g., `"v000"`).
    pub variant_id: String,
    /// Ordered list of knob settings defining this variant.
    pub settings: Vec<KnobSetting>,
}

/// Configuration for [`run_parameter_sweep`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SweepConfig {
    /// Level ID evaluated across all variants (e.g., `"floor_01_hub"`).
    pub level_id: String,
    /// Base seed partitioned deterministically across sessions.
    pub base_seed: u64,
    /// Number of independent seeds evaluated per variant.
    pub seeds_per_variant: u32,
    /// Maximum ticks per bot session.
    pub max_ticks: u64,
    /// Bot policy class driving each session.
    pub bot_class: BotClass,
    /// Lower bound of target win rate (`0.0..=1.0`).
    pub target_win_rate_min: f64,
    /// Upper bound of target win rate (`0.0..=1.0`).
    pub target_win_rate_max: f64,
    /// Optional explicit `rayon` thread count (`None` uses global pool).
    pub thread_count: Option<usize>,
    /// Parameter axes forming the Cartesian sweep grid.
    pub axes: Vec<KnobAxis>,
}

/// Aggregated balance metrics for a single [`SweepVariant`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VariantMetrics {
    /// Fraction of sessions won (`0.0..=1.0`).
    pub win_rate: f64,
    /// Mean ticks to clear across winning sessions (`0.0` if no wins).
    pub mean_clear_ticks: f64,
    /// Mean cumulative damage taken by player in basis points.
    pub mean_damage_taken_bp: f64,
    /// Fraction of sessions recording at least one invariant violation.
    pub violation_rate: f64,
    /// Sorted list of seeds that did not win.
    pub unbeatable_seeds: Vec<u64>,
    /// Scalar objective score (higher is better; peaks inside target win-rate band).
    pub objective_score: f64,
}

/// Sweep outcome for a single variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SweepVariantResult {
    /// Applied variant settings.
    pub variant: SweepVariant,
    /// Aggregated balance metrics.
    pub metrics: VariantMetrics,
    /// Underlying per-seed session results sorted strictly by `seed`.
    pub sessions: Vec<SessionResult>,
    /// Pareto frontier rank (`0` = non-dominated frontier).
    pub pareto_rank: u32,
}

/// Complete deterministic report produced by [`run_parameter_sweep`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SweepReport {
    /// Level ID evaluated.
    pub level_id: String,
    /// Base RNG seed.
    pub base_seed: u64,
    /// Number of variants swept.
    pub total_variants: usize,
    /// Total bot sessions executed (`total_variants * seeds_per_variant`).
    pub total_sessions: usize,
    /// Variant results sorted strictly by `variant_id`.
    pub variants: Vec<SweepVariantResult>,
    /// Human-readable Pareto-ranked recommendations (best first).
    pub recommendations: Vec<String>,
}

/// Expands `axes` into a canonically ordered Cartesian grid of [`SweepVariant`]s.
pub fn expand_sweep_grid(axes: &[KnobAxis]) -> Vec<SweepVariant> {
    if axes.is_empty() {
        return vec![SweepVariant {
            variant_id: "v000".to_string(),
            settings: Vec::new(),
        }];
    }
    let mut combos: Vec<Vec<KnobSetting>> = vec![Vec::new()];
    for axis in axes {
        let mut next = Vec::new();
        for existing in &combos {
            for &value in &axis.values {
                let mut item = existing.clone();
                item.push(KnobSetting {
                    target: axis.target.clone(),
                    field: axis.field.clone(),
                    value,
                });
                next.push(item);
            }
        }
        combos = next;
    }
    combos
        .into_iter()
        .enumerate()
        .map(|(i, settings)| SweepVariant {
            variant_id: format!("v{i:03}"),
            settings,
        })
        .collect()
}

/// Applies typed weapon/enemy tuning overrides to a cloned [`CompiledProject`]
/// and updates its `spec_hash` deterministically.
pub fn apply_knob_settings(
    project: &mut CompiledProject,
    settings: &[KnobSetting],
) -> Result<(), VerifyError> {
    for s in settings {
        if !s.value.is_finite() {
            return Err(VerifyError::InvalidArgs(format!(
                "non-finite knob value for {}.{}",
                s.target, s.field
            )));
        }
        if let Some(weapon_id) = s.target.strip_prefix("weapon.") {
            let def = project.weapons.get_mut(weapon_id).ok_or_else(|| {
                VerifyError::InvalidArgs(format!("unknown weapon target '{}'", s.target))
            })?;
            match s.field.as_str() {
                "damage_bp" => def.damage_bp = (s.value as i64).max(0),
                "cooldown_ticks" => def.cooldown_ticks = (s.value as u32).max(1),
                "burst_count" => def.burst_count = (s.value.clamp(1.0, 16.0)) as u8,
                "stamina_cost_bp" => def.stamina_cost_bp = (s.value as i64).max(0),
                "knockback_impulse" => {
                    def.knockback_impulse = canonicalize_f32((s.value as f32).max(0.0));
                }
                other => {
                    return Err(VerifyError::InvalidArgs(format!(
                        "unsupported weapon knob field '{other}'"
                    )));
                }
            }
        } else if let Some(enemy_id) = s.target.strip_prefix("enemy.") {
            let def = project.enemies.get_mut(enemy_id).ok_or_else(|| {
                VerifyError::InvalidArgs(format!("unknown enemy target '{}'", s.target))
            })?;
            match s.field.as_str() {
                "hp_bp" => def.hp_bp = (s.value as i64).max(1),
                "move_speed" => def.move_speed = canonicalize_f32((s.value as f32).max(0.0)),
                "aggro_radius" => def.aggro_radius = canonicalize_f32((s.value as f32).max(0.0)),
                "telegraph_ticks" => def.telegraph_ticks = (s.value as u32).max(1),
                "attack_cooldown_ticks" => def.attack_cooldown_ticks = (s.value as u32).max(1),
                "damage_bp" => def.damage_bp = (s.value as i64).max(0),
                other => {
                    return Err(VerifyError::InvalidArgs(format!(
                        "unsupported enemy knob field '{other}'"
                    )));
                }
            }
        } else {
            return Err(VerifyError::InvalidArgs(format!(
                "unsupported knob target '{}' (expected 'weapon.<id>' or 'enemy.<id>')",
                s.target
            )));
        }
    }

    let mut hasher = StateHasher::new();
    hasher.update_bytes(b"aetheria:sweep_spec:v1:");
    hasher.update_hash(project.spec_hash);
    for (id, w) in &project.weapons {
        hasher.update_str(id);
        hasher.update_i64(w.damage_bp);
        hasher.update_u32(w.cooldown_ticks);
        hasher.update_u32(u32::from(w.burst_count));
        hasher.update_f32(w.knockback_impulse);
    }
    for (id, e) in &project.enemies {
        hasher.update_str(id);
        hasher.update_i64(e.hp_bp);
        hasher.update_f32(e.move_speed);
        hasher.update_u32(e.telegraph_ticks);
        hasher.update_i64(e.damage_bp);
    }
    project.spec_hash = hasher.finalize();
    Ok(())
}

/// Runs a `rayon`-parallel deterministic parameter sweep and computes Pareto ranks.
pub fn run_parameter_sweep(config: &SweepConfig) -> Result<SweepReport, VerifyError> {
    if config.seeds_per_variant == 0 {
        return Err(VerifyError::InvalidArgs(
            "seeds_per_variant must be >= 1".to_string(),
        ));
    }
    let base_project = compile_default_project()
        .map_err(|r| VerifyError::PlaytestFailed(format!("{:?}", r.diagnostics)))?;
    let variants = expand_sweep_grid(&config.axes);

    // Pre-build validated projects sequentially so errors fail fast and deterministically.
    let mut prepared: Vec<(SweepVariant, CompiledProject)> = Vec::with_capacity(variants.len());
    for variant in variants {
        let mut proj = base_project.clone();
        apply_knob_settings(&mut proj, &variant.settings)?;
        prepared.push((variant, proj));
    }

    let jobs: Vec<(usize, u32)> = (0..prepared.len())
        .flat_map(|vi| (0..config.seeds_per_variant).map(move |si| (vi, si)))
        .collect();

    struct SweepJobOutcome {
        variant_idx: usize,
        session: SessionResult,
        damage_taken_bp: i64,
        clear_ticks: Option<u64>,
    }

    let exec = || -> Result<Vec<SweepJobOutcome>, VerifyError> {
        jobs.par_iter()
            .map(|&(vi, si)| {
                let (_, ref project) = prepared[vi];
                let seed = derive_worker_seed(config.base_seed, config.bot_class, si);
                let (session, stats) = run_blueprint_session(
                    Some(project),
                    &config.level_id,
                    seed,
                    si,
                    config.max_ticks,
                    config.bot_class,
                    None,
                )?;
                Ok(SweepJobOutcome {
                    variant_idx: vi,
                    session,
                    damage_taken_bp: stats.damage_taken_bp,
                    clear_ticks: stats.clear_ticks,
                })
            })
            .collect()
    };

    let raw_results = match config.thread_count {
        Some(threads) => {
            if threads == 0 {
                return Err(VerifyError::InvalidArgs(
                    "thread_count must be >= 1".to_string(),
                ));
            }
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .map_err(|e| VerifyError::PlaytestFailed(e.to_string()))?;
            pool.install(exec)?
        }
        None => exec()?,
    };

    let mut per_variant: Vec<Vec<(SessionResult, i64, Option<u64>)>> =
        vec![Vec::new(); prepared.len()];
    for item in raw_results {
        per_variant[item.variant_idx].push((item.session, item.damage_taken_bp, item.clear_ticks));
    }

    let target_mid = (config.target_win_rate_min + config.target_win_rate_max) * 0.5;
    let mut variant_results = Vec::with_capacity(prepared.len());

    for (vi, (variant, _)) in prepared.into_iter().enumerate() {
        let mut rows = std::mem::take(&mut per_variant[vi]);
        rows.sort_by_key(|(s, _, _)| (s.worker_idx, s.seed));

        let n = rows.len() as f64;
        let mut wins = 0usize;
        let mut clear_tick_sum = 0.0f64;
        let mut damage_sum = 0.0f64;
        let mut violation_sessions = 0usize;
        let mut unbeatable_seeds = Vec::new();
        let mut sessions = Vec::with_capacity(rows.len());

        for (s, dmg, clear_ticks) in rows {
            if s.won {
                wins += 1;
                if let Some(ct) = clear_ticks {
                    clear_tick_sum += ct as f64;
                }
            } else {
                unbeatable_seeds.push(s.seed);
            }
            damage_sum += dmg as f64;
            if !s.violations.is_empty() {
                violation_sessions += 1;
            }
            sessions.push(s);
        }
        unbeatable_seeds.sort_unstable();

        let win_rate = wins as f64 / n;
        let mean_clear_ticks = if wins > 0 {
            clear_tick_sum / wins as f64
        } else {
            0.0
        };
        let mean_damage_taken_bp = damage_sum / n;
        let violation_rate = violation_sessions as f64 / n;

        let win_err = (win_rate - target_mid).abs();
        let objective_score =
            1.0 - win_err - violation_rate * 2.0 - (mean_damage_taken_bp / 50_000.0).min(0.5);

        variant_results.push(SweepVariantResult {
            variant,
            metrics: VariantMetrics {
                win_rate,
                mean_clear_ticks,
                mean_damage_taken_bp,
                violation_rate,
                unbeatable_seeds,
                objective_score,
            },
            sessions,
            pareto_rank: 0,
        });
    }

    // Strict sort by variant_id before computing Pareto ranks.
    variant_results.sort_by(|a, b| a.variant.variant_id.cmp(&b.variant.variant_id));
    assign_pareto_ranks(&mut variant_results, target_mid);

    let mut ranked_indices: Vec<usize> = (0..variant_results.len()).collect();
    ranked_indices.sort_by(|&a, &b| {
        let va = &variant_results[a];
        let vb = &variant_results[b];
        va.pareto_rank
            .cmp(&vb.pareto_rank)
            .then_with(|| {
                vb.metrics
                    .objective_score
                    .total_cmp(&va.metrics.objective_score)
            })
            .then_with(|| va.variant.variant_id.cmp(&vb.variant.variant_id))
    });

    let recommendations: Vec<String> = ranked_indices
        .into_iter()
        .take(5)
        .map(|i| {
            let v = &variant_results[i];
            format!(
                "{} (rank={}, score={:.3}, win_rate={:.2}, mean_dmg_bp={:.0}, violations={:.2})",
                v.variant.variant_id,
                v.pareto_rank,
                v.metrics.objective_score,
                v.metrics.win_rate,
                v.metrics.mean_damage_taken_bp,
                v.metrics.violation_rate
            )
        })
        .collect();

    Ok(SweepReport {
        level_id: config.level_id.clone(),
        base_seed: config.base_seed,
        total_variants: variant_results.len(),
        total_sessions: variant_results.len() * config.seeds_per_variant as usize,
        variants: variant_results,
        recommendations,
    })
}

fn dominates(a: &VariantMetrics, b: &VariantMetrics, target_mid: f64) -> bool {
    let a_err = (a.win_rate - target_mid).abs();
    let b_err = (b.win_rate - target_mid).abs();
    let no_worse = a_err <= b_err
        && a.violation_rate <= b.violation_rate
        && a.mean_damage_taken_bp <= b.mean_damage_taken_bp;
    let strictly_better = a_err < b_err
        || a.violation_rate < b.violation_rate
        || a.mean_damage_taken_bp < b.mean_damage_taken_bp;
    no_worse && strictly_better
}

fn assign_pareto_ranks(variants: &mut [SweepVariantResult], target_mid: f64) {
    let n = variants.len();
    for i in 0..n {
        let mut rank = 0u32;
        for j in 0..n {
            if i != j && dominates(&variants[j].metrics, &variants[i].metrics, target_mid) {
                rank += 1;
            }
        }
        variants[i].pareto_rank = rank;
    }
}
