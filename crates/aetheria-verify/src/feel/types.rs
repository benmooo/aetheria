use std::path::Path;

use aetheria_math::canonicalize_f64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::VerifyError;

/// Default rolling window size for pacing intensity and hitstop/shake density (10 s @ 60 Hz).
pub const DEFAULT_ROLLING_WINDOW_TICKS: u64 = 600;
/// Default sampling stride along the rolling pacing intensity curve (1 s @ 60 Hz).
pub const DEFAULT_SAMPLE_STRIDE_TICKS: u64 = 60;
/// Default displacement threshold below which a moving player counts as stuck.
pub const DEFAULT_STUCK_DISPLACEMENT_EPS: f64 = 0.1;

/// Default configurable healthy bands for [`FeelReport`] (`invariants/feel.toml`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeelBands {
    /// Maximum healthy input-to-cue latency in ticks (default `2.0` ≈ 33 ms @ 60 Hz).
    pub max_input_to_cue_latency_ticks: f64,
    /// Minimum healthy median enemy time-to-kill in ticks.
    pub ttk_p50_min_ticks: f64,
    /// Maximum healthy median enemy time-to-kill in ticks.
    pub ttk_p50_max_ticks: f64,
    /// Minimum healthy hitstop/shake events per 600 ticks.
    pub min_hitstop_shake_density: f64,
    /// Maximum healthy hitstop/shake events per 600 ticks.
    pub max_hitstop_shake_density: f64,
    /// Minimum healthy walkable tile coverage percentage (`0.0..=100.0`).
    pub min_movement_coverage_pct: f64,
    /// Maximum healthy stuck-time ratio (`0.0..=1.0`).
    pub max_stuck_time_ratio: f64,
    /// Minimum healthy WCAG contrast ratio for primary HUD text (`4.5:1`).
    pub min_contrast_wcag_hud: f64,
    /// Minimum healthy WCAG contrast ratio for actor silhouettes (`3.0:1`).
    pub min_contrast_wcag_actor: f64,
    /// Rolling window width in ticks for pacing & feedback density.
    pub rolling_window_ticks: u64,
    /// Stride in ticks between points in `pacing_intensity_curve`.
    pub sample_stride_ticks: u64,
    /// Displacement threshold below which movement input counts as stuck.
    pub stuck_displacement_epsilon: f64,
}

impl Default for FeelBands {
    fn default() -> Self {
        Self {
            max_input_to_cue_latency_ticks: 2.0,
            ttk_p50_min_ticks: 6.0,
            ttk_p50_max_ticks: 360.0,
            min_hitstop_shake_density: 0.0,
            max_hitstop_shake_density: 120.0,
            min_movement_coverage_pct: 5.0,
            max_stuck_time_ratio: 0.35,
            min_contrast_wcag_hud: 4.5,
            min_contrast_wcag_actor: 3.0,
            rolling_window_ticks: DEFAULT_ROLLING_WINDOW_TICKS,
            sample_stride_ticks: DEFAULT_SAMPLE_STRIDE_TICKS,
            stuck_displacement_epsilon: DEFAULT_STUCK_DISPLACEMENT_EPS,
        }
    }
}

impl FeelBands {
    /// Parses a minimal, strict `invariants/feel.toml` document with zero external crates.
    ///
    /// Accepts `[feel]` or `[bands]` headers, `#` comments, and typed scalar assignments.
    /// Rejects unknown keys or non-finite numeric values with [`VerifyError::InvalidArgs`].
    pub fn from_toml_str(src: &str) -> Result<Self, VerifyError> {
        let mut bands = Self::default();
        let mut section = String::new();

        for (line_idx, raw_line) in src.lines().enumerate() {
            let line_no = line_idx + 1;
            let without_comment = strip_toml_comment(raw_line).trim();
            if without_comment.is_empty() {
                continue;
            }
            if without_comment.starts_with('[') && without_comment.ends_with(']') {
                let inner = without_comment[1..without_comment.len() - 1].trim();
                if inner != "feel" && inner != "bands" {
                    return Err(VerifyError::InvalidArgs(format!(
                        "invariants/feel.toml:{line_no}: unknown section `[{inner}]`"
                    )));
                }
                section = inner.to_string();
                continue;
            }
            let Some((raw_key, raw_val)) = without_comment.split_once('=') else {
                return Err(VerifyError::InvalidArgs(format!(
                    "invariants/feel.toml:{line_no}: expected `key = value`"
                )));
            };
            let key = raw_key.trim();
            let val = raw_val.trim();
            let _ = &section;
            match key {
                "max_input_to_cue_latency_ticks" => {
                    bands.max_input_to_cue_latency_ticks = parse_nonneg_f64(val, key, line_no)?;
                }
                "ttk_p50_min_ticks" => {
                    bands.ttk_p50_min_ticks = parse_nonneg_f64(val, key, line_no)?;
                }
                "ttk_p50_max_ticks" => {
                    bands.ttk_p50_max_ticks = parse_nonneg_f64(val, key, line_no)?;
                }
                "min_hitstop_shake_density" => {
                    bands.min_hitstop_shake_density = parse_nonneg_f64(val, key, line_no)?;
                }
                "max_hitstop_shake_density" => {
                    bands.max_hitstop_shake_density = parse_nonneg_f64(val, key, line_no)?;
                }
                "min_movement_coverage_pct" => {
                    bands.min_movement_coverage_pct =
                        parse_nonneg_f64(val, key, line_no)?.clamp(0.0, 100.0);
                }
                "max_stuck_time_ratio" => {
                    bands.max_stuck_time_ratio =
                        parse_nonneg_f64(val, key, line_no)?.clamp(0.0, 1.0);
                }
                "min_contrast_wcag_hud" => {
                    bands.min_contrast_wcag_hud = parse_nonneg_f64(val, key, line_no)?.max(1.0);
                }
                "min_contrast_wcag_actor" => {
                    bands.min_contrast_wcag_actor = parse_nonneg_f64(val, key, line_no)?.max(1.0);
                }
                "rolling_window_ticks" => {
                    bands.rolling_window_ticks = parse_pos_u64(val, key, line_no)?;
                }
                "sample_stride_ticks" => {
                    bands.sample_stride_ticks = parse_pos_u64(val, key, line_no)?;
                }
                "stuck_displacement_epsilon" => {
                    bands.stuck_displacement_epsilon = parse_nonneg_f64(val, key, line_no)?;
                }
                other => {
                    return Err(VerifyError::InvalidArgs(format!(
                        "invariants/feel.toml:{line_no}: unknown key `{other}`"
                    )));
                }
            }
        }

        if bands.ttk_p50_min_ticks > bands.ttk_p50_max_ticks {
            return Err(VerifyError::InvalidArgs(
                "invariants/feel.toml: ttk_p50_min_ticks must be <= ttk_p50_max_ticks".to_string(),
            ));
        }
        if bands.min_hitstop_shake_density > bands.max_hitstop_shake_density {
            return Err(VerifyError::InvalidArgs(
                "invariants/feel.toml: min_hitstop_shake_density must be <= max_hitstop_shake_density"
                    .to_string(),
            ));
        }
        Ok(bands)
    }
}

pub(super) fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '#' && !in_quotes {
            return &line[..idx];
        }
    }
    line
}

fn parse_nonneg_f64(raw: &str, key: &str, line_no: usize) -> Result<f64, VerifyError> {
    let cleaned = raw.replace('_', "");
    let v: f64 = cleaned.parse().map_err(|_| {
        VerifyError::InvalidArgs(format!(
            "invariants/feel.toml:{line_no}: invalid float for `{key}`: `{raw}`"
        ))
    })?;
    if !v.is_finite() || v < 0.0 {
        return Err(VerifyError::InvalidArgs(format!(
            "invariants/feel.toml:{line_no}: `{key}` must be finite and >= 0"
        )));
    }
    Ok(canonicalize_f64(v))
}

fn parse_pos_u64(raw: &str, key: &str, line_no: usize) -> Result<u64, VerifyError> {
    let cleaned = raw.replace('_', "");
    let v: u64 = cleaned.parse().map_err(|_| {
        VerifyError::InvalidArgs(format!(
            "invariants/feel.toml:{line_no}: invalid integer for `{key}`: `{raw}`"
        ))
    })?;
    if v == 0 {
        return Err(VerifyError::InvalidArgs(format!(
            "invariants/feel.toml:{line_no}: `{key}` must be >= 1"
        )));
    }
    Ok(v)
}

/// Loads `<project_dir>/invariants/feel.toml` when present, else returns [`FeelBands::default`].
pub fn load_feel_bands(project_dir: &Path) -> Result<FeelBands, VerifyError> {
    let path = project_dir.join("invariants").join("feel.toml");
    if !path.exists() {
        return Ok(FeelBands::default());
    }
    let src = std::fs::read_to_string(&path)
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to read {}: {e}", path.display())))?;
    FeelBands::from_toml_str(&src)
}

/// Time-to-kill percentile distribution in ticks (`p25 / p50 / p90`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TtkDistribution {
    /// 25th percentile ticks from first enemy damage to defeat.
    pub p25: f64,
    /// 50th percentile (median) ticks from first enemy damage to defeat.
    pub p50: f64,
    /// 90th percentile ticks from first enemy damage to defeat.
    pub p90: f64,
    /// Total enemy defeat samples contributing to this distribution.
    pub sample_count: u32,
}

impl Default for TtkDistribution {
    fn default() -> Self {
        Self {
            p25: 0.0,
            p50: 0.0,
            p90: 0.0,
            sample_count: 0,
        }
    }
}

/// Detailed WCAG luminance contrast breakdown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContrastBreakdown {
    /// Median WCAG contrast ratio for primary HUD text/bars.
    pub hud_median: f64,
    /// Median WCAG contrast ratio for active actor silhouettes against background.
    pub actor_median: f64,
    /// Source of contrast measurement (`"tier1_frame"` or `"spec_palette"`).
    pub source: String,
}

/// Pass/fail diagnostic checking one [`FeelReport`] metric against [`FeelBands`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeelBandCheck {
    /// Metric name.
    pub metric: String,
    /// Measured scalar value.
    pub value: f64,
    /// Inclusive lower bound, if any.
    pub min: Option<f64>,
    /// Inclusive upper bound, if any.
    pub max: Option<f64>,
    /// Whether the metric satisfied the configured healthy band.
    pub passed: bool,
}

/// Quantitative game-feel & pacing telemetry report (`ADR-0011` §4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeelReport {
    /// Project identifier (e.g., `"crypt-roguelike"`, `"skybound-platformer"`).
    pub game_id: String,
    /// Evaluated level identifier.
    pub level_id: String,
    /// Base seed used for deterministic evaluation.
    pub base_seed: u64,
    /// Total ticks sampled across all seeds.
    pub ticks_sampled: u64,
    /// Median ticks between player action input and matching cue or velocity delta.
    pub input_to_cue_latency_ticks: f64,
    /// Enemy time-to-kill percentile distribution (`p25 / p50 / p90`).
    pub ttk_distribution_ticks: TtkDistribution,
    /// Active hitstop ticks + camera shake impulse events per 600 ticks.
    pub hitstop_shake_density: f64,
    /// Percentage (`0.0..=100.0`) of reachable walkable tiles visited by bots.
    pub movement_coverage_pct: f64,
    /// Fraction (`0.0..=1.0`) of moving-input ticks with `< epsilon` displacement.
    pub stuck_time_ratio: f64,
    /// Rolling 600-tick combat/interaction event density series.
    pub pacing_intensity_curve: Vec<f64>,
    /// Median WCAG 2.1 luminance contrast ratio (`>= 1.0`).
    pub contrast_score_wcag: f64,
    /// Detailed breakdown of HUD vs actor luminance contrast.
    pub contrast_breakdown: ContrastBreakdown,
    /// Healthy band configuration applied to this report.
    pub bands: FeelBands,
    /// Individual band checks evaluated against `bands`.
    pub band_checks: Vec<FeelBandCheck>,
    /// `true` when every configured band check passed.
    pub healthy: bool,
}

/// Signed delta comparing a candidate [`FeelReport`] against a baseline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeelDelta {
    /// `candidate - baseline` for `input_to_cue_latency_ticks`.
    pub input_to_cue_latency_ticks: f64,
    /// `candidate - baseline` for `ttk_distribution_ticks.p50`.
    pub ttk_p50_ticks: f64,
    /// `candidate - baseline` for `hitstop_shake_density`.
    pub hitstop_shake_density: f64,
    /// `candidate - baseline` for `movement_coverage_pct`.
    pub movement_coverage_pct: f64,
    /// `candidate - baseline` for `stuck_time_ratio`.
    pub stuck_time_ratio: f64,
    /// `candidate - baseline` for `contrast_score_wcag`.
    pub contrast_score_wcag: f64,
}

/// Computes the deterministic delta between `baseline` and `candidate` reports.
#[must_use]
pub fn diff_feel_reports(baseline: &FeelReport, candidate: &FeelReport) -> FeelDelta {
    FeelDelta {
        input_to_cue_latency_ticks: canonicalize_f64(
            candidate.input_to_cue_latency_ticks - baseline.input_to_cue_latency_ticks,
        ),
        ttk_p50_ticks: canonicalize_f64(
            candidate.ttk_distribution_ticks.p50 - baseline.ttk_distribution_ticks.p50,
        ),
        hitstop_shake_density: canonicalize_f64(
            candidate.hitstop_shake_density - baseline.hitstop_shake_density,
        ),
        movement_coverage_pct: canonicalize_f64(
            candidate.movement_coverage_pct - baseline.movement_coverage_pct,
        ),
        stuck_time_ratio: canonicalize_f64(candidate.stuck_time_ratio - baseline.stuck_time_ratio),
        contrast_score_wcag: canonicalize_f64(
            candidate.contrast_score_wcag - baseline.contrast_score_wcag,
        ),
    }
}

/// Per-tick telemetry sample consumed by [`super::compute_feel_report`].
#[derive(Clone, Debug, PartialEq)]
pub struct FeelTickSample {
    /// Simulation tick index.
    pub tick: u64,
    /// Whether the player issued a discrete action button press on this tick.
    pub action_input_pressed: bool,
    /// Whether the player held directional movement input on this tick.
    pub movement_input_held: bool,
    /// Player displacement magnitude in world units during this tick.
    pub displacement: f64,
    /// Whether a velocity delta matching an action occurred on this tick.
    pub velocity_responded: bool,
    /// Whether any `PresentationCue` was emitted on this tick.
    pub cue_emitted: bool,
    /// Number of active hitstop ticks or camera shake impulses on this tick.
    pub hitstop_shake_events: u32,
    /// Number of combat/interaction events on this tick.
    pub combat_interaction_events: u32,
    /// Optional tile coordinate visited by the player this tick.
    pub visited_tile: Option<(u32, u32)>,
}

/// Configuration for [`super::evaluate_project_feel`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeelConfig {
    /// Optional explicit level ID (defaults to the first canonical level).
    pub level_id: Option<String>,
    /// Base deterministic seed.
    pub base_seed: u64,
    /// Number of deterministic seeds to aggregate.
    pub seed_count: u32,
    /// Maximum ticks simulated per seed.
    pub max_ticks: u64,
    /// Optional explicit healthy bands overriding `invariants/feel.toml`.
    pub bands_override: Option<FeelBands>,
}

impl Default for FeelConfig {
    fn default() -> Self {
        Self {
            level_id: None,
            base_seed: 0xAE74_F331,
            seed_count: 2,
            max_ticks: 600,
            bands_override: None,
        }
    }
}

/// Rectangular region inside a Tier-1 RGBA8 frame used for WCAG luminance contrast checks.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ContrastRegion {
    /// Left pixel coordinate (inclusive).
    pub x: u32,
    /// Top pixel coordinate (inclusive).
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}
