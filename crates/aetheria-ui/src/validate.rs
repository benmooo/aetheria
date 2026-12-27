//! Deterministic UI screen validator reporting occlusion, bounds, clipping, overlap, and i18n gaps.

use std::collections::BTreeSet;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::layout::{IntRect, LayoutOptions, UiLayout, solve_layout};
use crate::schema::{LocaleTable, UiScreenSpec, UiWidgetKind, parse_hex_rgba8};

/// Severity of a UI validation diagnostic.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum UiDiagnosticSeverity {
    /// Non-blocking recommendation or visual warning.
    Warning,
    /// Hard structural, layout, or localization failure.
    Error,
}

/// Machine-readable diagnostic code emitted by [`validate_ui_screen`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum UiDiagnosticCode {
    /// Two or more widgets share the same `id`.
    DuplicateWidgetId,
    /// A widget references a missing `parent` ID.
    MissingParent,
    /// A widget references a missing `nav` target ID.
    InvalidNavTarget,
    /// A color string failed `#RGB`/`#RGBA`/`#RRGGBB`/`#RRGGBBAA` parsing.
    InvalidColor,
    /// A widget has non-positive width or height.
    InvalidSize,
    /// A widget lies partially or fully outside the viewport.
    OutOfBounds,
    /// A widget extends outside the screen's `safe_margin_px` inset.
    OutsideSafeMargin,
    /// Rendered text exceeds its widget bounds.
    ClippedText,
    /// Two interactive buttons overlap in pixel space.
    OverlappingButtons,
    /// An i18n key is missing from both primary and fallback locale tables.
    MissingI18nKey,
    /// Visible widgets exceed the configured center gameplay safe-zone occlusion threshold.
    CenterOcclusionExceeded,
    /// A numeric widget configuration field is NaN or infinite.
    NonFiniteValue,
    /// A `Slider` has an invalid range, value, or step.
    InvalidSliderConfig,
    /// A `TextInput` has an invalid `max_length`.
    InvalidTextInputConfig,
    /// A `ScrollView` has an invalid content size or scroll offset.
    InvalidScrollViewConfig,
}

/// Single structured diagnostic entry.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiDiagnostic {
    /// Severity level.
    pub severity: UiDiagnosticSeverity,
    /// Machine-readable code.
    pub code: UiDiagnosticCode,
    /// Optional primary widget ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_id: Option<String>,
    /// Human-readable explanation.
    pub message: String,
}

/// Configuration knobs for [`validate_ui_screen`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidationConfig {
    /// Target viewport width in pixels (default `640`).
    pub viewport_w: u32,
    /// Target viewport height in pixels (default `360`).
    pub viewport_h: u32,
    /// Width/height percentage of viewport defining the center gameplay focal zone (default `50`).
    pub center_zone_pct: u8,
    /// Maximum allowed center safe-zone occlusion percentage before reporting a warning (default `15.0`).
    pub max_center_occlusion_pct: f32,
}

impl Default for UiValidationConfig {
    fn default() -> Self {
        Self {
            viewport_w: 640,
            viewport_h: 360,
            center_zone_pct: 50,
            max_center_occlusion_pct: 15.0,
        }
    }
}

/// Deterministic validation report returned by [`validate_ui_screen`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidationReport {
    /// True when zero [`UiDiagnosticSeverity::Error`] diagnostics were emitted.
    pub ok: bool,
    /// Screen identifier.
    pub screen_id: String,
    /// Exact percentage (`0.0..=100.0`) of the center gameplay safe zone occluded by visible widgets.
    pub center_occlusion_pct: f32,
    /// The center gameplay safe-zone pixel rectangle evaluated.
    pub center_safe_zone: IntRect,
    /// Missing i18n keys (sorted, deduplicated).
    pub missing_i18n_keys: Vec<String>,
    /// Out-of-bounds widget IDs (sorted, deduplicated).
    pub out_of_bounds_widgets: Vec<String>,
    /// Widget IDs whose measured text clips outside their bounds.
    pub clipped_text_widgets: Vec<String>,
    /// Pairs of overlapping interactive button IDs.
    pub overlapping_button_pairs: Vec<(String, String)>,
    /// Complete structured diagnostics list.
    pub diagnostics: Vec<UiDiagnostic>,
    /// Solved layout produced during validation.
    pub layout: UiLayout,
}

/// Validates a [`UiScreenSpec`] against viewport geometry and optional locale tables.
///
/// Reports `center_occlusion_pct`, out-of-bounds widgets, clipped text, overlapping interactive
/// buttons, missing i18n keys, and structural graph errors deterministically.
pub fn validate_ui_screen(
    spec: &UiScreenSpec,
    locale: Option<&LocaleTable>,
    fallback_locale: Option<&LocaleTable>,
    config: UiValidationConfig,
) -> UiValidationReport {
    let opts = LayoutOptions {
        locale,
        fallback_locale,
        data: None,
        focused_widget: None,
        focused_slot: None,
    };
    let layout = solve_layout(spec, config.viewport_w, config.viewport_h, opts);

    let mut diagnostics = Vec::new();
    let mut missing_i18n_keys = BTreeSet::new();
    let mut out_of_bounds_widgets = BTreeSet::new();
    let mut clipped_text_widgets = BTreeSet::new();
    let mut overlapping_button_pairs = Vec::new();

    // 1. Structural ID uniqueness check.
    let mut seen_ids = BTreeSet::new();
    for w in &spec.widget {
        if !seen_ids.insert(w.id.as_str()) {
            diagnostics.push(UiDiagnostic {
                severity: UiDiagnosticSeverity::Error,
                code: UiDiagnosticCode::DuplicateWidgetId,
                widget_id: Some(w.id.clone()),
                message: format!("duplicate widget id `{}`", w.id),
            });
        }
    }

    // 2. Check screen-level i18n key.
    if let Some(title_key) = spec.screen.title_key.as_deref()
        && is_i18n_key_missing(title_key, locale, fallback_locale)
    {
        missing_i18n_keys.insert(title_key.to_string());
        diagnostics.push(UiDiagnostic {
            severity: UiDiagnosticSeverity::Error,
            code: UiDiagnosticCode::MissingI18nKey,
            widget_id: None,
            message: format!("missing screen title i18n key `{title_key}`"),
        });
    }

    // 3. Per-widget structural, color, i18n, bounds, and clipping checks.
    for w in &spec.widget {
        if let Some(parent) = w.parent.as_deref()
            && !seen_ids.contains(parent)
        {
            diagnostics.push(UiDiagnostic {
                severity: UiDiagnosticSeverity::Error,
                code: UiDiagnosticCode::MissingParent,
                widget_id: Some(w.id.clone()),
                message: format!("widget `{}` references missing parent `{parent}`", w.id),
            });
        }

        if let Some(nav) = &w.nav {
            for (dir, target) in [
                ("up", nav.up.as_deref()),
                ("down", nav.down.as_deref()),
                ("left", nav.left.as_deref()),
                ("right", nav.right.as_deref()),
            ] {
                if let Some(tid) = target
                    && !seen_ids.contains(tid)
                {
                    diagnostics.push(UiDiagnostic {
                        severity: UiDiagnosticSeverity::Error,
                        code: UiDiagnosticCode::InvalidNavTarget,
                        widget_id: Some(w.id.clone()),
                        message: format!(
                            "widget `{}` nav.{dir} references missing target `{tid}`",
                            w.id
                        ),
                    });
                }
            }
        }

        for (field, value) in [
            ("min_value", w.min_value),
            ("max_value", w.max_value),
            ("value", w.value),
            ("step", w.step),
        ] {
            if let Some(v) = value
                && !v.is_finite()
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::NonFiniteValue,
                    widget_id: Some(w.id.clone()),
                    message: format!("widget `{}` {field} must be finite", w.id),
                });
            }
        }

        if w.kind == UiWidgetKind::Slider {
            let min = w.min_value.unwrap_or(0.0);
            let max = w.max_value.unwrap_or(100.0);
            if min.is_finite() && max.is_finite() && min >= max {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidSliderConfig,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "slider `{}` requires min_value < max_value (got {min} >= {max})",
                        w.id
                    ),
                });
            }
            if let Some(step) = w.step
                && (!step.is_finite() || step <= 0.0)
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidSliderConfig,
                    widget_id: Some(w.id.clone()),
                    message: format!("slider `{}` step must be > 0 (got {step})", w.id),
                });
            }
            if let Some(value) = w.value
                && value.is_finite()
                && min.is_finite()
                && max.is_finite()
                && (value < min || value > max)
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidSliderConfig,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "slider `{}` value {value} lies outside [{min}, {max}]",
                        w.id
                    ),
                });
            }
        }

        if w.kind == UiWidgetKind::TextInput && w.max_length == Some(0) {
            diagnostics.push(UiDiagnostic {
                severity: UiDiagnosticSeverity::Error,
                code: UiDiagnosticCode::InvalidTextInputConfig,
                widget_id: Some(w.id.clone()),
                message: format!("text input `{}` max_length must be > 0", w.id),
            });
        }

        if w.kind == UiWidgetKind::ScrollView {
            if let Some([cw, ch]) = w.content_size
                && (cw == 0 || ch == 0)
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidScrollViewConfig,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "scroll view `{}` content_size must be non-zero (got {cw}x{ch})",
                        w.id
                    ),
                });
            }
            if let Some([sx, sy]) = w.scroll_offset
                && (sx < 0 || sy < 0)
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidScrollViewConfig,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "scroll view `{}` scroll_offset must be non-negative (got [{sx}, {sy}])",
                        w.id
                    ),
                });
            }
        }

        for (field, color_opt) in [
            ("fg_hex", w.fg_hex.as_deref()),
            ("bg_hex", w.bg_hex.as_deref()),
            ("border_hex", w.border_hex.as_deref()),
            ("focus_hex", w.focus_hex.as_deref()),
        ] {
            if let Some(hex) = color_opt
                && parse_hex_rgba8(hex).is_err()
            {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidColor,
                    widget_id: Some(w.id.clone()),
                    message: format!("widget `{}` has invalid {field} `{hex}`", w.id),
                });
            }
        }

        if locale.is_some() || fallback_locale.is_some() {
            for key_opt in [w.text_key.as_deref(), w.label_key.as_deref()] {
                if let Some(key) = key_opt
                    && is_i18n_key_missing(key, locale, fallback_locale)
                {
                    missing_i18n_keys.insert(key.to_string());
                    diagnostics.push(UiDiagnostic {
                        severity: UiDiagnosticSeverity::Error,
                        code: UiDiagnosticCode::MissingI18nKey,
                        widget_id: Some(w.id.clone()),
                        message: format!("widget `{}` references missing i18n key `{key}`", w.id),
                    });
                }
            }
        }

        if let Some(wl) = layout.widgets.get(&w.id)
            && wl.visible
        {
            if wl.rect.w <= 0 || wl.rect.h <= 0 {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::InvalidSize,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "widget `{}` resolved to non-positive size {}x{}",
                        w.id, wl.rect.w, wl.rect.h
                    ),
                });
            }

            if !wl.rect.is_contained_in(layout.viewport) {
                out_of_bounds_widgets.insert(w.id.clone());
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::OutOfBounds,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "widget `{}` ({},{},{}x{}) extends outside viewport {}x{}",
                        w.id,
                        wl.rect.x,
                        wl.rect.y,
                        wl.rect.w,
                        wl.rect.h,
                        layout.viewport.w,
                        layout.viewport.h
                    ),
                });
            } else if spec.screen.safe_margin_px > 0 && !wl.rect.is_contained_in(layout.safe_rect) {
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Warning,
                    code: UiDiagnosticCode::OutsideSafeMargin,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "widget `{}` violates safe_margin_px={} inset",
                        w.id, spec.screen.safe_margin_px
                    ),
                });
            }

            if wl.text_clipped {
                clipped_text_widgets.insert(w.id.clone());
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Warning,
                    code: UiDiagnosticCode::ClippedText,
                    widget_id: Some(w.id.clone()),
                    message: format!(
                        "widget `{}` text ({}x{}px) clips inside {}x{}px bounds",
                        w.id, wl.measured_text_px.0, wl.measured_text_px.1, wl.rect.w, wl.rect.h
                    ),
                });
            }
        }
    }

    // 4. Overlapping interactive buttons check.
    let buttons: Vec<_> = layout
        .widgets
        .values()
        .filter(|w| w.kind == UiWidgetKind::Button && w.visible && w.enabled)
        .collect();
    for i in 0..buttons.len() {
        for j in (i + 1)..buttons.len() {
            if buttons[i].rect.overlaps(buttons[j].rect) {
                let a = buttons[i].id.clone();
                let b = buttons[j].id.clone();
                diagnostics.push(UiDiagnostic {
                    severity: UiDiagnosticSeverity::Error,
                    code: UiDiagnosticCode::OverlappingButtons,
                    widget_id: Some(a.clone()),
                    message: format!("interactive buttons `{a}` and `{b}` overlap"),
                });
                overlapping_button_pairs.push((a, b));
            }
        }
    }

    // 5. Exact integer union-area occlusion check against the center gameplay safe zone.
    let pct = u32::from(config.center_zone_pct.clamp(1, 100));
    let cz_w = ((config.viewport_w.saturating_mul(pct)) / 100) as i32;
    let cz_h = ((config.viewport_h.saturating_mul(pct)) / 100) as i32;
    let cz_x = ((config.viewport_w as i32).saturating_sub(cz_w)) / 2;
    let cz_y = ((config.viewport_h as i32).saturating_sub(cz_h)) / 2;
    let center_safe_zone = IntRect::new(cz_x, cz_y, cz_w, cz_h);

    let visible_rects: Vec<IntRect> = layout
        .widgets
        .values()
        .filter(|w| w.visible && w.rect.is_non_empty())
        .filter_map(|w| w.rect.intersect(center_safe_zone))
        .collect();
    let covered_area = rect_union_area(&visible_rects);
    let safe_area = (center_safe_zone.w.max(0) as u64) * (center_safe_zone.h.max(0) as u64);
    let center_occlusion_pct = if safe_area == 0 {
        0.0
    } else {
        canonicalize_f32(((covered_area as f64 / safe_area as f64) * 100.0) as f32)
    };

    if center_occlusion_pct > config.max_center_occlusion_pct {
        diagnostics.push(UiDiagnostic {
            severity: UiDiagnosticSeverity::Warning,
            code: UiDiagnosticCode::CenterOcclusionExceeded,
            widget_id: None,
            message: format!(
                "center gameplay safe zone occlusion {center_occlusion_pct:.2}% exceeds threshold {:.2}%",
                config.max_center_occlusion_pct
            ),
        });
    }

    let ok = !diagnostics
        .iter()
        .any(|d| d.severity == UiDiagnosticSeverity::Error);

    UiValidationReport {
        ok,
        screen_id: spec.screen.id.clone(),
        center_occlusion_pct,
        center_safe_zone,
        missing_i18n_keys: missing_i18n_keys.into_iter().collect(),
        out_of_bounds_widgets: out_of_bounds_widgets.into_iter().collect(),
        clipped_text_widgets: clipped_text_widgets.into_iter().collect(),
        overlapping_button_pairs,
        diagnostics,
        layout,
    }
}

fn is_i18n_key_missing(
    key: &str,
    locale: Option<&LocaleTable>,
    fallback_locale: Option<&LocaleTable>,
) -> bool {
    if let Some(loc) = locale {
        return !loc.resolve(key, fallback_locale).1;
    }
    if let Some(fb) = fallback_locale {
        return !fb.resolve(key, None).1;
    }
    false
}

/// Computes the exact integer union area of a set of rectangles using a deterministic X-slab sweep.
fn rect_union_area(rects: &[IntRect]) -> u64 {
    if rects.is_empty() {
        return 0;
    }
    let mut xs = Vec::with_capacity(rects.len().saturating_mul(2));
    for r in rects {
        if r.is_non_empty() {
            xs.push(r.x);
            xs.push(r.right());
        }
    }
    xs.sort_unstable();
    xs.dedup();

    let mut total: u64 = 0;
    let mut y_intervals: Vec<(i32, i32)> = Vec::new();
    for pair in xs.windows(2) {
        let x0 = pair[0];
        let x1 = pair[1];
        if x1 <= x0 {
            continue;
        }
        y_intervals.clear();
        for r in rects {
            if r.x <= x0 && r.right() >= x1 && r.h > 0 {
                y_intervals.push((r.y, r.bottom()));
            }
        }
        if y_intervals.is_empty() {
            continue;
        }
        y_intervals.sort_unstable();
        let mut covered_y: u64 = 0;
        let (mut cur_start, mut cur_end) = y_intervals[0];
        for &(sy, ey) in &y_intervals[1..] {
            if sy <= cur_end {
                cur_end = cur_end.max(ey);
            } else {
                covered_y = covered_y.saturating_add((cur_end - cur_start) as u64);
                cur_start = sy;
                cur_end = ey;
            }
        }
        covered_y = covered_y.saturating_add((cur_end - cur_start) as u64);
        total = total.saturating_add(((x1 - x0) as u64).saturating_mul(covered_y));
    }
    total
}
