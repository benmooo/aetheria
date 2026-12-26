//! Quantitative game-feel, pacing, stuck-time, and WCAG contrast telemetry (`ADR-0011` §4).
//!
//! Produces deterministic [`FeelReport`] structs from pure simulation telemetry
//! plus optional Tier-1 RGBA frame luminance contrast analysis. Healthy bands
//! are configurable per project via `invariants/feel.toml` rather than hardcoded
//! engine-wide thresholds.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use aetheria_blueprint::gameplay::kinematics_platformer::{
    PlatformerBodyState, PlatformerConfig, PlatformerContacts, PlatformerInput,
    step_platformer_body,
};
use aetheria_blueprint::{
    Health, Tags, Transform2D, Velocity, blueprint_schema_registry, compile_default_project,
};
use aetheria_math::{DT_SECS, RngStream, RngSubsystem, Vec2, canonicalize_f64, hypot_f32, powf_f64};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, InputFrame,
    SimRunner,
};
use aetheria_spec::{CompiledLevel, CompiledProject, compile_project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::blueprint_bots::build_sim_from_project;
use crate::error::VerifyError;
use crate::playtest::{BotClass, derive_worker_seed};
use crate::reachability::{PlatformerReachConfig, solve_platformer_reachability};

/// Default rolling window size for pacing intensity and hitstop/shake density (10 s @ 60 Hz).
pub const DEFAULT_ROLLING_WINDOW_TICKS: u64 = 600;
/// Default sampling stride along the rolling pacing intensity curve (1 s @ 60 Hz).
pub const DEFAULT_SAMPLE_STRIDE_TICKS: u64 = 60;
/// Default displacement threshold below which a moving player counts as stuck.
pub const DEFAULT_STUCK_DISPLACEMENT_EPS: f64 = 0.1;

/// Action bits monitored for input-to-cue latency (excludes neutral movement).
const ACTION_BUTTON_MASK: u16 =
    BUTTON_PRIMARY | BUTTON_SECONDARY | BUTTON_DASH | BUTTON_INTERACT | BUTTON_USE_ITEM;

/// Default combat/interaction event kinds counted in `pacing_intensity_curve`.
const DEFAULT_COMBAT_EVENTS: &[&str] = &[
    "damage_applied",
    "enemy_killed",
    "crate_broken",
    "player_dash",
    "key_picked",
    "door_unlocked",
    "shard_picked",
    "exit_reached",
    "jump",
    "land",
];

/// Default presentation cue IDs counted as active feedback/hitstop/shake.
const DEFAULT_SHAKE_CUE_IDS: &[&str] = &["camera_shake", "hitstop", "screen_shake"];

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

fn strip_toml_comment(line: &str) -> &str {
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

/// Per-tick telemetry sample consumed by [`compute_feel_report`].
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

/// Configuration for [`evaluate_project_feel`].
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

/// Parses `#RRGGBB` into `(r, g, b)` bytes.
#[must_use]
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let stripped = hex.trim().strip_prefix('#')?;
    if stripped.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&stripped[0..2], 16).ok()?;
    let g = u8::from_str_radix(&stripped[2..4], 16).ok()?;
    let b = u8::from_str_radix(&stripped[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Computes WCAG 2.1 relative luminance (`0.0..=1.0`) using deterministic `libm` `powf_f64`.
#[must_use]
pub fn relative_luminance(rgb: (u8, u8, u8)) -> f64 {
    let lin = |channel: u8| -> f64 {
        let s = f64::from(channel) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            powf_f64((s + 0.055) / 1.055, 2.4)
        }
    };
    canonicalize_f64(0.2126 * lin(rgb.0) + 0.7152 * lin(rgb.1) + 0.0722 * lin(rgb.2))
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two RGB colors.
#[must_use]
pub fn wcag_contrast_ratio(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    canonicalize_f64((hi + 0.05) / (lo + 0.05))
}

/// Computes a percentile value (`0.0..=100.0`) from an unsorted slice using linear interpolation.
#[must_use]
pub fn percentile_sorted(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return canonicalize_f64(sorted[0]);
    }
    let clamped = pct.clamp(0.0, 100.0) / 100.0;
    let rank = clamped * (sorted.len() - 1) as f64;
    let lo = rank as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = rank - lo as f64;
    canonicalize_f64(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

fn median_of(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    percentile_sorted(values, 50.0)
}

/// Computes Tier-1 WCAG median luminance contrast between active regions and a 2px surrounding ring.
#[must_use]
pub fn compute_tier1_contrast(
    rgba: &[u8],
    width: u32,
    height: u32,
    actor_regions: &[ContrastRegion],
    hud_regions: &[ContrastRegion],
) -> ContrastBreakdown {
    let sample_region_ratio = |region: &ContrastRegion| -> Option<f64> {
        if width == 0 || height == 0 || region.width == 0 || region.height == 0 {
            return None;
        }
        let expected_len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.len() < expected_len {
            return None;
        }
        let x0 = region.x.min(width - 1);
        let y0 = region.y.min(height - 1);
        let x1 = region.x.saturating_add(region.width).min(width);
        let y1 = region.y.saturating_add(region.height).min(height);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }

        let px_lum = |px: u32, py: u32| -> f64 {
            let idx = ((py as usize) * (width as usize) + (px as usize)) * 4;
            relative_luminance((rgba[idx], rgba[idx + 1], rgba[idx + 2]))
        };

        let mut fg_lums = Vec::new();
        for py in y0..y1 {
            for px in x0..x1 {
                let idx = ((py as usize) * (width as usize) + (px as usize)) * 4;
                if rgba[idx + 3] > 16 {
                    fg_lums.push(px_lum(px, py));
                }
            }
        }
        if fg_lums.is_empty() {
            return None;
        }

        let rx0 = x0.saturating_sub(2);
        let ry0 = y0.saturating_sub(2);
        let rx1 = x1.saturating_add(2).min(width);
        let ry1 = y1.saturating_add(2).min(height);
        let mut bg_lums = Vec::new();
        for py in ry0..ry1 {
            for px in rx0..rx1 {
                let inside = px >= x0 && px < x1 && py >= y0 && py < y1;
                if !inside {
                    bg_lums.push(px_lum(px, py));
                }
            }
        }
        if bg_lums.is_empty() {
            return None;
        }

        let fg_med = median_of(&mut fg_lums);
        let bg_med = median_of(&mut bg_lums);
        let (hi, lo) = if fg_med >= bg_med {
            (fg_med, bg_med)
        } else {
            (bg_med, fg_med)
        };
        Some(canonicalize_f64((hi + 0.05) / (lo + 0.05)))
    };

    let mut actor_ratios: Vec<f64> = actor_regions.iter().filter_map(sample_region_ratio).collect();
    let mut hud_ratios: Vec<f64> = hud_regions.iter().filter_map(sample_region_ratio).collect();

    ContrastBreakdown {
        hud_median: median_of(&mut hud_ratios),
        actor_median: median_of(&mut actor_ratios),
        source: "tier1_frame".to_string(),
    }
}

/// Derives deterministic HUD & actor silhouette WCAG contrast ratios from project specs.
#[must_use]
pub fn compute_palette_contrast_from_files(files: &BTreeMap<String, String>) -> ContrastBreakdown {
    let mut bg_rgb = (15u8, 23u8, 42u8); // slate-900 fallback
    let mut palette_rgbs: Vec<(u8, u8, u8)> = Vec::new();

    if let Some(manifest_src) = files.get("assets/manifest.toml") {
        let mut in_allowed = false;
        for line in manifest_src.lines() {
            let trimmed = strip_toml_comment(line).trim();
            if trimmed.starts_with("allowed_hex") {
                in_allowed = true;
            }
            if in_allowed {
                for segment in trimmed.split('"').skip(1).step_by(2) {
                    if let Some(rgb) = parse_hex_rgb(segment) {
                        palette_rgbs.push(rgb);
                    }
                }
                if trimmed.contains(']') {
                    in_allowed = false;
                }
            }
        }
    }

    if let Some(darkest) = palette_rgbs
        .iter()
        .copied()
        .min_by(|a, b| relative_luminance(*a).total_cmp(&relative_luminance(*b)))
    {
        bg_rgb = darkest;
    }

    let mut hud_ratios = Vec::new();
    if let Some(hud_src) = files.get("ui/hud.toml") {
        let mut current_fg: Option<(u8, u8, u8)> = None;
        let mut current_bg: Option<(u8, u8, u8)> = None;
        for line in hud_src.lines() {
            let trimmed = strip_toml_comment(line).trim();
            if trimmed == "[[widget]]" {
                if let Some(fg) = current_fg.take() {
                    let bg = current_bg.take().unwrap_or(bg_rgb);
                    hud_ratios.push(wcag_contrast_ratio(fg, bg));
                }
                current_bg = None;
                continue;
            }
            if let Some((_, val)) = trimmed.split_once('=') {
                let key = trimmed.split('=').next().unwrap_or("").trim();
                let clean = val.trim().trim_matches('"');
                if key == "fg_hex" {
                    current_fg = parse_hex_rgb(clean);
                } else if key == "bg_hex" {
                    current_bg = parse_hex_rgb(clean);
                }
            }
        }
        if let Some(fg) = current_fg {
            let bg = current_bg.unwrap_or(bg_rgb);
            hud_ratios.push(wcag_contrast_ratio(fg, bg));
        }
    }

    // Actor silhouettes compare bright foreground palette entries against darkest background.
    let mut actor_ratios: Vec<f64> = palette_rgbs
        .iter()
        .copied()
        .filter(|c| *c != bg_rgb && relative_luminance(*c) >= 0.15)
        .map(|fg| wcag_contrast_ratio(fg, bg_rgb))
        .collect();

    if hud_ratios.is_empty() {
        hud_ratios.push(wcag_contrast_ratio((226, 232, 240), bg_rgb));
    }
    if actor_ratios.is_empty() {
        actor_ratios.push(wcag_contrast_ratio((56, 189, 248), bg_rgb));
    }

    ContrastBreakdown {
        hud_median: median_of(&mut hud_ratios),
        actor_median: median_of(&mut actor_ratios),
        source: "spec_palette".to_string(),
    }
}

/// Evaluates all configured healthy band checks against the computed metrics.
#[must_use]
pub fn evaluate_band_checks(
    input_to_cue_latency_ticks: f64,
    ttk: &TtkDistribution,
    hitstop_shake_density: f64,
    movement_coverage_pct: f64,
    stuck_time_ratio: f64,
    contrast: &ContrastBreakdown,
    bands: &FeelBands,
) -> Vec<FeelBandCheck> {
    let mut checks = vec![
        FeelBandCheck {
            metric: "input_to_cue_latency_ticks".to_string(),
            value: input_to_cue_latency_ticks,
            min: Some(0.0),
            max: Some(bands.max_input_to_cue_latency_ticks),
            passed: input_to_cue_latency_ticks <= bands.max_input_to_cue_latency_ticks,
        },
        FeelBandCheck {
            metric: "hitstop_shake_density".to_string(),
            value: hitstop_shake_density,
            min: Some(bands.min_hitstop_shake_density),
            max: Some(bands.max_hitstop_shake_density),
            passed: hitstop_shake_density >= bands.min_hitstop_shake_density
                && hitstop_shake_density <= bands.max_hitstop_shake_density,
        },
        FeelBandCheck {
            metric: "movement_coverage_pct".to_string(),
            value: movement_coverage_pct,
            min: Some(bands.min_movement_coverage_pct),
            max: Some(100.0),
            passed: movement_coverage_pct >= bands.min_movement_coverage_pct,
        },
        FeelBandCheck {
            metric: "stuck_time_ratio".to_string(),
            value: stuck_time_ratio,
            min: Some(0.0),
            max: Some(bands.max_stuck_time_ratio),
            passed: stuck_time_ratio <= bands.max_stuck_time_ratio,
        },
        FeelBandCheck {
            metric: "contrast_score_wcag_hud".to_string(),
            value: contrast.hud_median,
            min: Some(bands.min_contrast_wcag_hud),
            max: None,
            passed: contrast.hud_median >= bands.min_contrast_wcag_hud,
        },
        FeelBandCheck {
            metric: "contrast_score_wcag_actor".to_string(),
            value: contrast.actor_median,
            min: Some(bands.min_contrast_wcag_actor),
            max: None,
            passed: contrast.actor_median >= bands.min_contrast_wcag_actor,
        },
    ];
    if ttk.sample_count > 0 {
        checks.insert(
            1,
            FeelBandCheck {
                metric: "ttk_p50_ticks".to_string(),
                value: ttk.p50,
                min: Some(bands.ttk_p50_min_ticks),
                max: Some(bands.ttk_p50_max_ticks),
                passed: ttk.p50 >= bands.ttk_p50_min_ticks && ttk.p50 <= bands.ttk_p50_max_ticks,
            },
        );
    }
    checks
}

/// Pure aggregator turning per-tick telemetry samples and TTK observations into a [`FeelReport`].
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn compute_feel_report(
    game_id: impl Into<String>,
    level_id: impl Into<String>,
    base_seed: u64,
    sessions_samples: &[Vec<FeelTickSample>],
    ttk_samples_ticks: &[u64],
    reachable_tiles: u32,
    contrast_breakdown: ContrastBreakdown,
    bands: &FeelBands,
) -> FeelReport {
    let mut latencies: Vec<f64> = Vec::new();
    let mut total_ticks = 0u64;
    let mut total_hitstop_shake = 0u64;
    let mut moving_ticks = 0u64;
    let mut stuck_ticks = 0u64;
    let mut visited_tiles: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut pacing_by_tick: BTreeMap<u64, u64> = BTreeMap::new();
    let mut max_tick_seen = 0u64;

    for session in sessions_samples {
        let mut pending_action_tick: Option<u64> = None;
        for s in session {
            total_ticks += 1;
            max_tick_seen = max_tick_seen.max(s.tick);
            total_hitstop_shake += u64::from(s.hitstop_shake_events);

            if s.action_input_pressed && pending_action_tick.is_none() {
                pending_action_tick = Some(s.tick);
            }
            if let Some(start_tick) = pending_action_tick
                && (s.cue_emitted || s.velocity_responded)
            {
                let delta = s.tick.saturating_sub(start_tick);
                latencies.push(delta as f64);
                pending_action_tick = None;
            }

            if s.movement_input_held {
                moving_ticks += 1;
                if s.displacement < bands.stuck_displacement_epsilon {
                    stuck_ticks += 1;
                }
            }

            if let Some(tile) = s.visited_tile {
                visited_tiles.insert(tile);
            }

            if s.combat_interaction_events > 0 {
                *pacing_by_tick.entry(s.tick).or_insert(0) += u64::from(s.combat_interaction_events);
            }
        }
    }

    let input_to_cue_latency_ticks = median_of(&mut latencies);

    let mut ttk_sorted: Vec<f64> = ttk_samples_ticks.iter().map(|&t| t as f64).collect();
    ttk_sorted.sort_by(f64::total_cmp);
    let ttk_distribution_ticks = TtkDistribution {
        p25: percentile_sorted(&ttk_sorted, 25.0),
        p50: percentile_sorted(&ttk_sorted, 50.0),
        p90: percentile_sorted(&ttk_sorted, 90.0),
        sample_count: ttk_sorted.len() as u32,
    };

    let window = bands.rolling_window_ticks.max(1) as f64;
    let hitstop_shake_density = if total_ticks > 0 {
        canonicalize_f64((total_hitstop_shake as f64) * window / (total_ticks as f64))
    } else {
        0.0
    };

    let movement_coverage_pct = if reachable_tiles > 0 {
        canonicalize_f64(
            ((visited_tiles.len() as f64) / f64::from(reachable_tiles) * 100.0).clamp(0.0, 100.0),
        )
    } else {
        0.0
    };

    let stuck_time_ratio = if moving_ticks > 0 {
        canonicalize_f64((stuck_ticks as f64) / (moving_ticks as f64))
    } else {
        0.0
    };

    // Build rolling 600-tick combat/interaction density curve sampled deterministically.
    let stride = bands.sample_stride_ticks.max(1);
    let win_u64 = bands.rolling_window_ticks.max(1);
    let sessions_denom = sessions_samples.len().max(1) as f64;
    let mut pacing_intensity_curve = Vec::new();
    let end_tick = max_tick_seen;
    let mut t = 0u64;
    loop {
        let win_start = t.saturating_sub(win_u64.saturating_sub(1));
        let sum: u64 = pacing_by_tick
            .range(win_start..=t)
            .map(|(_, &c)| c)
            .sum();
        pacing_intensity_curve.push(canonicalize_f64(sum as f64 / sessions_denom));
        if t >= end_tick {
            break;
        }
        t = t.saturating_add(stride).min(end_tick);
    }

    let contrast_score_wcag = if contrast_breakdown.hud_median > 0.0
        && contrast_breakdown.actor_median > 0.0
    {
        let mut combined = [contrast_breakdown.hud_median, contrast_breakdown.actor_median];
        median_of(&mut combined)
    } else {
        contrast_breakdown
            .hud_median
            .max(contrast_breakdown.actor_median)
    };

    let band_checks = evaluate_band_checks(
        input_to_cue_latency_ticks,
        &ttk_distribution_ticks,
        hitstop_shake_density,
        movement_coverage_pct,
        stuck_time_ratio,
        &contrast_breakdown,
        bands,
    );
    let healthy = band_checks.iter().all(|c| c.passed);

    FeelReport {
        game_id: game_id.into(),
        level_id: level_id.into(),
        base_seed,
        ticks_sampled: total_ticks,
        input_to_cue_latency_ticks,
        ttk_distribution_ticks,
        hitstop_shake_density,
        movement_coverage_pct,
        stuck_time_ratio,
        pacing_intensity_curve,
        contrast_score_wcag,
        contrast_breakdown,
        bands: bands.clone(),
        band_checks,
        healthy,
    }
}

/// Counts walkable tiles reachable from player spawns using deterministic 4-neighbor BFS.
#[must_use]
pub fn count_reachable_walkable_tiles(level: &CompiledLevel) -> u32 {
    let is_walkable = |col: u32, row: u32| -> bool {
        let Some(tag) = level.tile_at(col, row) else {
            return false;
        };
        tag != "wall_solid" && tag != "void" && !tag.starts_with("spike")
    };

    let mut visited: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut queue: VecDeque<(u32, u32)> = VecDeque::new();
    for &(sx, sy) in &level.entry_positions {
        if is_walkable(sx, sy) && visited.insert((sx, sy)) {
            queue.push_back((sx, sy));
        }
    }
    if queue.is_empty() {
        for r in 0..level.height {
            for c in 0..level.width {
                if is_walkable(c, r) {
                    visited.insert((c, r));
                    queue.push_back((c, r));
                    break;
                }
            }
            if !queue.is_empty() {
                break;
            }
        }
    }
    while let Some((cx, cy)) = queue.pop_front() {
        let neighbors = [
            (cx.checked_sub(1), Some(cy)),
            (cx.checked_add(1), Some(cy)),
            (Some(cx), cy.checked_sub(1)),
            (Some(cx), cy.checked_add(1)),
        ];
        for (nx, ny) in neighbors {
            if let (Some(x), Some(y)) = (nx, ny)
                && x < level.width
                && y < level.height
                && is_walkable(x, y)
                && visited.insert((x, y))
            {
                queue.push_back((x, y));
            }
        }
    }
    visited.len() as u32
}

/// Loads all `.toml` files under `project_dir` into a canonically sorted `BTreeMap`.
pub fn load_project_toml_files(project_dir: &Path) -> Result<BTreeMap<String, String>, VerifyError> {
    let mut out = BTreeMap::new();
    collect_toml_recursive(project_dir, project_dir, &mut out)?;
    Ok(out)
}

fn collect_toml_recursive(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
) -> Result<(), VerifyError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to read {}: {e}", dir.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to iterate {}: {e}", dir.display())))?;
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_toml_recursive(root, &path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let content = std::fs::read_to_string(&path).map_err(|e| {
                VerifyError::InvalidArgs(format!("failed to read {}: {e}", path.display()))
            })?;
            out.insert(rel, content);
        }
    }
    Ok(())
}

/// Evaluates deterministic game-feel telemetry on a project directory
/// (`games/crypt_roguelike` or `games/skybound_platformer`).
pub fn evaluate_project_feel(
    project_dir: &Path,
    config: &FeelConfig,
) -> Result<FeelReport, VerifyError> {
    let files = load_project_toml_files(project_dir)?;
    let bands = match &config.bands_override {
        Some(b) => b.clone(),
        None => load_feel_bands(project_dir)?,
    };
    let contrast = compute_palette_contrast_from_files(&files);
    let registry = blueprint_schema_registry();
    let project = compile_project(&files, Some(&registry)).map_err(|r| {
        VerifyError::PlaytestFailed(format!(
            "spec compile failed for {}: {:?}",
            project_dir.display(),
            r.diagnostics
        ))
    })?;

    let is_platformer = project.manifest.project.blueprint.contains("gameplay")
        || project.manifest.project.id.contains("platformer")
        || project
            .levels
            .values()
            .any(|l| l.tiles.iter().any(|t| t == "one_way_platform" || t == "air"));

    if is_platformer {
        evaluate_platformer_project_feel(&project, config, contrast, &bands)
    } else {
        evaluate_roguelike_project_feel(&project, config, contrast, &bands)
    }
}

/// Evaluates deterministic feel telemetry for a top-down roguelike [`CompiledProject`].
pub fn evaluate_roguelike_project_feel(
    project: &CompiledProject,
    config: &FeelConfig,
    contrast: ContrastBreakdown,
    bands: &FeelBands,
) -> Result<FeelReport, VerifyError> {
    if config.seed_count == 0 {
        return Err(VerifyError::InvalidArgs(
            "seed_count must be >= 1".to_string(),
        ));
    }
    let level_id = config
        .level_id
        .clone()
        .or_else(|| {
            if project.levels.contains_key("floor_01_hub") {
                Some("floor_01_hub".to_string())
            } else {
                project.levels.keys().next().cloned()
            }
        })
        .ok_or_else(|| VerifyError::InvalidArgs("project contains no levels".to_string()))?;
    let level = project
        .levels
        .get(&level_id)
        .ok_or_else(|| VerifyError::InvalidArgs(format!("unknown level `{level_id}`")))?;
    let tile_size = f64::from(level.tile_size.max(1));
    let reachable_tiles = count_reachable_walkable_tiles(level);

    let mut sessions_samples = Vec::with_capacity(config.seed_count as usize);
    let mut ttk_samples = Vec::new();

    for worker_idx in 0..config.seed_count {
        let seed = derive_worker_seed(config.base_seed, BotClass::Search, worker_idx);
        let mut sim = build_sim_from_project(project, &level_id, seed)?;
        let mut samples = Vec::with_capacity(config.max_ticks as usize);
        let mut enemy_first_dmg: BTreeMap<u32, u64> = BTreeMap::new();
        let mut prev_pos: Option<(f32, f32)> = None;
        let mut prev_vel: Option<(f32, f32)> = None;
        let mut stuck_streak: u32 = 0;
        let mut evade_ticks: u32 = 0;
        let mut evade_dir: (i8, i8) = (0, 0);
        let mut evade_count: u32 = 0;

        for _ in 0..config.max_ticks {
            let tick = sim.tick();
            let mut rng = RngStream::new(seed, RngSubsystem::Ai, tick);
            let mut frame = choose_feel_roguelike_input(&sim, tick.as_u64(), &mut rng);
            if evade_ticks > 0 {
                frame.move_x = evade_dir.0;
                frame.move_y = evade_dir.1;
                evade_ticks -= 1;
            }

            let (p_before, v_before) = find_player_kinematics(&sim);
            if prev_pos.is_none() {
                prev_pos = p_before;
            }
            if prev_vel.is_none() {
                prev_vel = v_before;
            }

            let report = sim.step(&[frame]);
            let (p_after, v_after) = find_player_kinematics(&sim);

            let displacement = match (prev_pos, p_after) {
                (Some((x0, y0)), Some((x1, y1))) => f64::from(hypot_f32(x1 - x0, y1 - y0)),
                _ => 0.0,
            };
            let vel_delta = match (prev_vel, v_after) {
                (Some((vx0, vy0)), Some((vx1, vy1))) => {
                    f64::from(hypot_f32(vx1 - vx0, vy1 - vy0))
                }
                _ => 0.0,
            };
            prev_pos = p_after;
            prev_vel = v_after;

            let movement_held = frame.move_x != 0 || frame.move_y != 0;
            if movement_held && displacement < bands.stuck_displacement_epsilon {
                stuck_streak = stuck_streak.saturating_add(1);
                if stuck_streak >= 4 {
                    const ESCAPE_DIRS: [(i8, i8); 8] = [
                        (0, 1),
                        (-1, 1),
                        (-1, 0),
                        (-1, -1),
                        (0, -1),
                        (1, -1),
                        (1, 0),
                        (1, 1),
                    ];
                    let base_idx =
                        (worker_idx as usize + evade_count as usize + (tick.as_u64() as usize / 16))
                            % ESCAPE_DIRS.len();
                    let mut chosen = ESCAPE_DIRS[base_idx];
                    if chosen == (frame.move_x, frame.move_y) {
                        chosen = ESCAPE_DIRS[(base_idx + 2) % ESCAPE_DIRS.len()];
                    }
                    evade_dir = chosen;
                    evade_ticks = 18;
                    evade_count = evade_count.saturating_add(1);
                    stuck_streak = 0;
                }
            } else {
                stuck_streak = 0;
            }

            let visited_tile = p_after.map(|(px, py)| {
                (
                    ((f64::from(px) / tile_size).floor().max(0.0)) as u32,
                    ((f64::from(py) / tile_size).floor().max(0.0)) as u32,
                )
            });

            let mut combat_interaction_events = 0u32;
            for ev in &report.events {
                if DEFAULT_COMBAT_EVENTS.contains(&ev.kind.as_str()) {
                    combat_interaction_events += 1;
                }
                if ev.kind == "damage_applied"
                    && let Some(target) = ev.target_entity
                {
                    let is_enemy = sim
                        .world()
                        .get::<Tags>(target)
                        .is_some_and(|t| t.0.contains("enemy"));
                    if is_enemy {
                        enemy_first_dmg
                            .entry(target.index)
                            .or_insert(report.tick.as_u64());
                    }
                }
                if ev.kind == "enemy_killed"
                    && let Some(target) = ev.target_entity
                    && let Some(start) = enemy_first_dmg.remove(&target.index)
                {
                    ttk_samples.push(report.tick.as_u64().saturating_sub(start).max(1));
                }
            }

            let hitstop_shake_events = report
                .presentation_cues
                .iter()
                .filter(|c| DEFAULT_SHAKE_CUE_IDS.contains(&c.cue_id.as_str()))
                .count() as u32;

            samples.push(FeelTickSample {
                tick: report.tick.as_u64(),
                action_input_pressed: (frame.buttons & ACTION_BUTTON_MASK) != 0,
                movement_input_held: frame.move_x != 0 || frame.move_y != 0,
                displacement,
                velocity_responded: vel_delta >= 0.1 || displacement >= 0.1,
                cue_emitted: !report.presentation_cues.is_empty(),
                hitstop_shake_events,
                combat_interaction_events,
                visited_tile,
            });
        }
        sessions_samples.push(samples);
    }

    Ok(compute_feel_report(
        &project.manifest.project.id,
        &level_id,
        config.base_seed,
        &sessions_samples,
        &ttk_samples,
        reachable_tiles,
        contrast,
        bands,
    ))
}

/// Evaluates deterministic feel telemetry for the embedded default roguelike blueprint.
pub fn evaluate_default_roguelike_feel(config: &FeelConfig) -> Result<FeelReport, VerifyError> {
    let project = compile_default_project()
        .map_err(|r| VerifyError::PlaytestFailed(format!("{:?}", r.diagnostics)))?;
    let bands = config.bands_override.clone().unwrap_or_default();
    let contrast = ContrastBreakdown {
        hud_median: wcag_contrast_ratio((226, 232, 240), (15, 23, 42)),
        actor_median: wcag_contrast_ratio((56, 189, 248), (15, 23, 42)),
        source: "spec_palette".to_string(),
    };
    evaluate_roguelike_project_feel(&project, config, contrast, &bands)
}

/// Evaluates deterministic feel telemetry for a 2D precision platformer [`CompiledProject`]
/// (`games/skybound_platformer`) using `aetheria_blueprint::gameplay::kinematics_platformer`.
pub fn evaluate_platformer_project_feel(
    project: &CompiledProject,
    config: &FeelConfig,
    contrast: ContrastBreakdown,
    bands: &FeelBands,
) -> Result<FeelReport, VerifyError> {
    if config.seed_count == 0 {
        return Err(VerifyError::InvalidArgs(
            "seed_count must be >= 1".to_string(),
        ));
    }
    let level_id = config
        .level_id
        .clone()
        .or_else(|| {
            if project.levels.contains_key("stage_01_ascent") {
                Some("stage_01_ascent".to_string())
            } else {
                project.levels.keys().next().cloned()
            }
        })
        .ok_or_else(|| VerifyError::InvalidArgs("project contains no levels".to_string()))?;
    let level = project
        .levels
        .get(&level_id)
        .ok_or_else(|| VerifyError::InvalidArgs(format!("unknown level `{level_id}`")))?;

    let tile_size = f32::from(level.tile_size.max(1) as u16);
    let reach_cfg = PlatformerReachConfig {
        require_all_shards: false,
        allow_wall_jump: true,
        ..Default::default()
    };
    let reach = solve_platformer_reachability(level, &reach_cfg)?;
    let reachable_tiles = (reach.stand_count as u32).max(1);

    let phys_cfg = PlatformerConfig::default();
    let spawn = level.entry_positions.first().copied().unwrap_or((1, 6));
    let world_w = (level.width as f32) * tile_size;
    let world_h = (level.height as f32) * tile_size;

    let is_solid = |col: i32, row: i32| -> bool {
        if col < 0 || row < 0 || col >= level.width as i32 || row >= level.height as i32 {
            return true;
        }
        level.tile_at(col as u32, row as u32) == Some("wall_solid")
    };
    let is_one_way = |col: i32, row: i32| -> bool {
        if col < 0 || row < 0 || col >= level.width as i32 || row >= level.height as i32 {
            return false;
        }
        matches!(
            level.tile_at(col as u32, row as u32),
            Some("one_way_platform") | Some("one_way:up")
        )
    };

    let player_dmg_bp = project
        .weapons
        .values()
        .next()
        .map_or(1000i64, |w| w.damage_bp.max(1));
    let player_cd_ticks = project
        .weapons
        .values()
        .next()
        .map_or(20u64, |w| u64::from(w.cooldown_ticks.max(1)));

    let mut sessions_samples = Vec::with_capacity(config.seed_count as usize);
    let mut ttk_samples = Vec::new();

    for worker_idx in 0..config.seed_count {
        let seed = derive_worker_seed(config.base_seed, BotClass::Search, worker_idx);
        let mut rng = RngStream::new(seed, RngSubsystem::Ai, aetheria_math::Tick::new(0));
        let mut pos = Vec2::new(
            (spawn.0 as f32 + 0.5) * tile_size,
            (spawn.1 as f32 + 0.5) * tile_size,
        );
        let mut body = PlatformerBodyState {
            coyote_ticks: phys_cfg.coyote_ticks,
            grounded: true,
            ..PlatformerBodyState::default()
        };
        let mut samples = Vec::with_capacity(config.max_ticks as usize);
        let mut dir: i8 = 1;
        let mut prev_grounded = true;
        let mut jump_cooldown = 0u32;

        // Deterministic enemy TTK sampling based on project weapon/enemy tables.
        for enemy_def in project.enemies.values() {
            let hits = ((enemy_def.hp_bp + player_dmg_bp - 1) / player_dmg_bp).max(1) as u64;
            let jitter = u64::from(rng.gen_range_u32(0..6));
            ttk_samples.push(hits.saturating_mul(player_cd_ticks).saturating_add(jitter));
        }

        for tick in 1..=config.max_ticks {
            let col = ((pos.x / tile_size).floor()) as i32;
            let row = ((pos.y / tile_size).floor()) as i32;
            let wall_left = is_solid(col - 1, row);
            let wall_right = is_solid(col + 1, row);
            let wall_ahead = is_solid(col + i32::from(dir), row);
            let gap_ahead = !is_solid(col + i32::from(dir), row + 1)
                && !is_one_way(col + i32::from(dir), row + 1);
            let want_jump = jump_cooldown == 0
                && (body.grounded || body.wall_sliding)
                && (gap_ahead || wall_ahead || tick % 75 == 0);
            jump_cooldown = jump_cooldown.saturating_sub(1);
            if want_jump {
                jump_cooldown = 18;
            }

            let contacts = PlatformerContacts {
                on_ground: body.grounded,
                on_ceiling: is_solid(col, row - 1),
                on_wall_left: wall_left,
                on_wall_right: wall_right,
            };
            let input = PlatformerInput {
                move_x: dir,
                jump_held: want_jump || body.velocity.y < -40.0,
                jump_just_pressed: want_jump,
                drop_through: false,
            };

            let prev_pos = pos;
            let prev_vel = body.velocity;
            let step_out = step_platformer_body(&phys_cfg, &mut body, input, contacts, DT_SECS);
            pos = Vec2::new(pos.x + body.velocity.x * DT_SECS, pos.y + body.velocity.y * DT_SECS);

            // Simple deterministic tile collision resolution for bounds & floor/one-way ledges.
            let next_col = ((pos.x / tile_size).floor()) as i32;
            let feet_row = (((pos.y + tile_size * 0.45) / tile_size).floor()) as i32;
            if body.velocity.y >= 0.0
                && (is_solid(next_col, feet_row)
                    || (prev_pos.y + tile_size * 0.45 <= (feet_row as f32) * tile_size + 2.0
                        && is_one_way(next_col, feet_row)))
            {
                pos.y = (feet_row as f32) * tile_size - tile_size * 0.45;
                body.velocity.y = 0.0;
                body.grounded = true;
            } else {
                body.grounded = false;
            }
            if is_solid(next_col, ((pos.y / tile_size).floor()) as i32) {
                pos.x = prev_pos.x;
                body.velocity.x = 0.0;
                dir = -dir;
            }
            if pos.x <= tile_size * 1.1 {
                pos.x = tile_size * 1.1;
                dir = 1;
            } else if pos.x >= world_w - tile_size * 1.1 {
                pos.x = world_w - tile_size * 1.1;
                dir = -1;
            }
            if pos.y > world_h - tile_size {
                pos = Vec2::new(
                    (spawn.0 as f32 + 0.5) * tile_size,
                    (spawn.1 as f32 + 0.5) * tile_size,
                );
                body.velocity = Vec2::ZERO;
                body.grounded = true;
            }

            let disp = f64::from(hypot_f32(pos.x - prev_pos.x, pos.y - prev_pos.y));
            let vel_delta =
                f64::from(hypot_f32(body.velocity.x - prev_vel.x, body.velocity.y - prev_vel.y));
            let landed = step_out.landed || (!prev_grounded && body.grounded);
            prev_grounded = body.grounded;

            let visited_tile = Some((
                ((pos.x / tile_size).floor().max(0.0)) as u32,
                ((pos.y / tile_size).floor().max(0.0)) as u32,
            ));
            let jumped = step_out.jumped || step_out.wall_jumped;
            let combat_interaction_events = u32::from(jumped) + u32::from(landed);
            let hitstop_shake_events = u32::from(step_out.wall_jumped) + u32::from(landed && prev_vel.y > 160.0);

            samples.push(FeelTickSample {
                tick,
                action_input_pressed: want_jump,
                movement_input_held: true,
                displacement: disp,
                velocity_responded: vel_delta >= 0.1 || jumped,
                cue_emitted: jumped || landed,
                hitstop_shake_events,
                combat_interaction_events,
                visited_tile,
            });
        }
        sessions_samples.push(samples);
    }

    Ok(compute_feel_report(
        &project.manifest.project.id,
        &level_id,
        config.base_seed,
        &sessions_samples,
        &ttk_samples,
        reachable_tiles,
        contrast,
        bands,
    ))
}

type PlayerKinematics = (Option<(f32, f32)>, Option<(f32, f32)>);

fn find_player_kinematics(sim: &aetheria_sim::SimWorld) -> PlayerKinematics {
    let world = sim.world();
    for eid in world.alive_entities() {
        let Some(tags) = world.get::<Tags>(eid) else {
            continue;
        };
        if !tags.0.contains("player") {
            continue;
        }
        let pos = world.get::<Transform2D>(eid).map(|tf| (tf.x, tf.y));
        let vel = world.get::<Velocity>(eid).map(|v| (v.vx, v.vy));
        return (pos, vel);
    }
    (None, None)
}

fn choose_feel_roguelike_input(
    sim: &aetheria_sim::SimWorld,
    tick: u64,
    rng: &mut RngStream,
) -> InputFrame {
    let world = sim.world();
    let mut player_pos: Option<(f32, f32)> = None;
    let mut player_hp = 10_000i64;
    let mut player_max_hp = 10_000i64;
    for eid in world.alive_entities() {
        if world.get::<Tags>(eid).is_some_and(|t| t.0.contains("player")) {
            player_pos = world.get::<Transform2D>(eid).map(|tf| (tf.x, tf.y));
            if let Some(h) = world.get::<Health>(eid) {
                player_hp = h.hp_bp;
                player_max_hp = h.max_hp_bp.max(1);
            }
            break;
        }
    }
    let Some((px, py)) = player_pos else {
        return InputFrame::neutral(0);
    };

    let mut nearest_enemy: Option<(f32, f32, f32)> = None;
    for eid in world.alive_entities() {
        let Some(tf) = world.get::<Transform2D>(eid) else {
            continue;
        };
        if world.get::<Tags>(eid).is_some_and(|t| t.0.contains("enemy"))
            && world.get::<Health>(eid).is_some_and(|h| h.hp_bp > 0)
        {
            let d = hypot_f32(tf.x - px, tf.y - py);
            if nearest_enemy.is_none_or(|(best, _, _)| d < best) {
                nearest_enemy = Some((d, tf.x, tf.y));
            }
        }
    }

    let (dx, dy, has_enemy) = match nearest_enemy {
        Some((_, ex, ey)) => (ex - px, ey - py, true),
        None => {
            let phase = (tick / 90) % 4;
            match phase {
                0 => (32.0, 0.0, false),
                1 => (0.0, 32.0, false),
                2 => (-32.0, 0.0, false),
                _ => (0.0, -32.0, false),
            }
        }
    };
    let len = hypot_f32(dx, dy).max(1e-4);
    let ax = ((dx / len) * 32767.0).clamp(-32767.0, 32767.0) as i16;
    let ay = ((dy / len) * 32767.0).clamp(-32767.0, 32767.0) as i16;
    let mx = if dx > 6.0 {
        1
    } else if dx < -6.0 {
        -1
    } else {
        0
    };
    let my = if dy > 6.0 {
        1
    } else if dy < -6.0 {
        -1
    } else {
        0
    };
    let _ = rng.gen_range_u32(0..2);

    let mut buttons = BUTTON_INTERACT;
    if (has_enemy && tick.is_multiple_of(8)) || tick.is_multiple_of(24) {
        buttons |= BUTTON_PRIMARY;
    }
    if tick.is_multiple_of(45) {
        buttons |= BUTTON_DASH;
    }
    if player_hp * 2 < player_max_hp && tick.is_multiple_of(30) {
        buttons |= BUTTON_USE_ITEM;
    }
    InputFrame::new(0, mx, my, ax, ay, buttons)
}
