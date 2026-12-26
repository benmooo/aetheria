//! Quantitative game-feel, pacing, stuck-time, and WCAG contrast telemetry (`ADR-0011` §4).
//!
//! Produces deterministic [`FeelReport`] structs from pure simulation telemetry
//! plus optional Tier-1 RGBA frame luminance contrast analysis. Healthy bands
//! are configurable per project via `invariants/feel.toml` rather than hardcoded
//! engine-wide thresholds.

mod eval;
mod metrics;
mod platformer_eval;
mod types;

pub use eval::{
    evaluate_default_roguelike_feel, evaluate_project_feel, evaluate_roguelike_project_feel,
    load_project_toml_files,
};
pub use metrics::{
    compute_feel_report, compute_palette_contrast_from_files, compute_tier1_contrast,
    count_reachable_walkable_tiles, evaluate_band_checks, parse_hex_rgb, percentile_sorted,
    relative_luminance, wcag_contrast_ratio,
};
pub use platformer_eval::evaluate_platformer_project_feel;
pub use types::{
    ContrastBreakdown, ContrastRegion, DEFAULT_ROLLING_WINDOW_TICKS, DEFAULT_SAMPLE_STRIDE_TICKS,
    DEFAULT_STUCK_DISPLACEMENT_EPS, FeelBandCheck, FeelBands, FeelConfig, FeelDelta, FeelReport,
    FeelTickSample, TtkDistribution, diff_feel_reports, load_feel_bands,
};
