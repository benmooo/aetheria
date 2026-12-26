use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aetheria_math::{canonicalize_f64, powf_f64};
use aetheria_spec::CompiledLevel;

use super::types::{
    ContrastBreakdown, ContrastRegion, FeelBandCheck, FeelBands, FeelReport, FeelTickSample,
    TtkDistribution, strip_toml_comment,
};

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
        let expected_len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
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

    let mut actor_ratios: Vec<f64> = actor_regions
        .iter()
        .filter_map(sample_region_ratio)
        .collect();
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
                *pacing_by_tick.entry(s.tick).or_insert(0) +=
                    u64::from(s.combat_interaction_events);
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
        let sum: u64 = pacing_by_tick.range(win_start..=t).map(|(_, &c)| c).sum();
        pacing_intensity_curve.push(canonicalize_f64(sum as f64 / sessions_denom));
        if t >= end_tick {
            break;
        }
        t = t.saturating_add(stride).min(end_tick);
    }

    let contrast_score_wcag =
        if contrast_breakdown.hud_median > 0.0 && contrast_breakdown.actor_median > 0.0 {
            let mut combined = [
                contrast_breakdown.hud_median,
                contrast_breakdown.actor_median,
            ];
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
