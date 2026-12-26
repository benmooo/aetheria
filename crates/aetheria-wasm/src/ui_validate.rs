//! Deterministic declarative UI screen layout validation export.

use aetheria_math::canonicalize_f32;
use aetheria_perception::{FONT_ADVANCE, FONT_HEIGHT};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::memory::{read_utf8_slice, with_state};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IntRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl IntRect {
    const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    const fn is_non_empty(self) -> bool {
        self.w > 0 && self.h > 0
    }

    const fn is_contained_in(self, outer: Self) -> bool {
        self.x >= outer.x
            && self.y >= outer.y
            && self.right() <= outer.right()
            && self.bottom() <= outer.bottom()
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 && y1 > y0 {
            Some(Self {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        } else {
            None
        }
    }

    fn overlaps(self, other: Self) -> bool {
        self.intersect(other).is_some()
    }
}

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
        let (x0, x1) = (pair[0], pair[1]);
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

fn default_true() -> bool {
    true
}

fn default_screen_id() -> String {
    "hud".to_string()
}

fn default_center_zone_pct() -> u8 {
    50
}

fn default_max_center_occlusion_pct() -> f32 {
    15.0
}

#[derive(Debug, Default, Deserialize)]
struct UiNavInput {
    up: Option<String>,
    down: Option<String>,
    left: Option<String>,
    right: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UiWidgetInput {
    id: String,
    kind: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    #[serde(default = "default_true")]
    visible: bool,
    #[serde(default = "default_true")]
    enabled: bool,
    text: Option<String>,
    font_size_px: Option<u32>,
    nav: Option<UiNavInput>,
}

#[derive(Debug, Deserialize)]
struct UiScreenValidateInput {
    #[serde(default = "default_screen_id")]
    screen_id: String,
    viewport_w: u32,
    viewport_h: u32,
    #[serde(default)]
    safe_margin_px: i32,
    #[serde(default = "default_center_zone_pct")]
    center_zone_pct: u8,
    #[serde(default = "default_max_center_occlusion_pct")]
    max_center_occlusion_pct: f32,
    #[serde(default)]
    widgets: Vec<UiWidgetInput>,
}

/// Validates a declarative UI screen layout JSON payload deterministically (zero sim mutation).
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_ui_validate_json(json_ptr: *const u8, json_len: usize) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let input: UiScreenValidateInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| s.set_error(&format!("invalid UI validation JSON: {err}")));
        }
    };

    let viewport = IntRect {
        x: 0,
        y: 0,
        w: input.viewport_w as i32,
        h: input.viewport_h as i32,
    };
    let margin = input.safe_margin_px.max(0);
    let safe_rect = IntRect {
        x: margin,
        y: margin,
        w: viewport.w.saturating_sub(margin.saturating_mul(2)).max(0),
        h: viewport.h.saturating_sub(margin.saturating_mul(2)).max(0),
    };

    let mut seen_ids = std::collections::BTreeSet::new();
    let mut diagnostics: Vec<Value> = Vec::new();
    let mut out_of_bounds_widgets: Vec<String> = Vec::new();
    let mut clipped_text_widgets: Vec<String> = Vec::new();
    let mut overlapping_button_pairs: Vec<[String; 2]> = Vec::new();
    let mut has_error = false;

    for w in &input.widgets {
        if !seen_ids.insert(w.id.as_str()) {
            has_error = true;
            diagnostics.push(json!({
                "severity": "error",
                "code": "duplicate_widget_id",
                "widget_id": w.id,
                "message": format!("duplicate widget id `{}`", w.id),
            }));
        }
    }

    for w in &input.widgets {
        let rect = IntRect {
            x: w.x,
            y: w.y,
            w: w.w,
            h: w.h,
        };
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
                    has_error = true;
                    diagnostics.push(json!({
                        "severity": "error",
                        "code": "invalid_nav_target",
                        "widget_id": w.id,
                        "message": format!("widget `{}` nav.{dir} references missing target `{tid}`", w.id),
                    }));
                }
            }
        }
        if !w.visible {
            continue;
        }
        if w.w <= 0 || w.h <= 0 {
            has_error = true;
            diagnostics.push(json!({
                "severity": "error",
                "code": "invalid_size",
                "widget_id": w.id,
                "message": format!("widget `{}` has non-positive size {}x{}", w.id, w.w, w.h),
            }));
        }
        if !rect.is_contained_in(viewport) {
            has_error = true;
            out_of_bounds_widgets.push(w.id.clone());
            diagnostics.push(json!({
                "severity": "error",
                "code": "out_of_bounds",
                "widget_id": w.id,
                "message": format!("widget `{}` extends outside viewport {}x{}", w.id, viewport.w, viewport.h),
            }));
        } else if margin > 0 && !rect.is_contained_in(safe_rect) {
            diagnostics.push(json!({
                "severity": "warning",
                "code": "outside_safe_margin",
                "widget_id": w.id,
                "message": format!("widget `{}` violates safe_margin_px={margin}", w.id),
            }));
        }

        if let Some(text) = w.text.as_deref()
            && !text.is_empty()
        {
            let font_px = w.font_size_px.unwrap_or(7).max(1);
            let chars = text.chars().count() as u32;
            let text_w = (chars.saturating_mul(FONT_ADVANCE).saturating_mul(font_px)) / FONT_HEIGHT;
            let text_h = font_px;
            if (text_w as i32) > w.w || (text_h as i32) > w.h {
                clipped_text_widgets.push(w.id.clone());
                diagnostics.push(json!({
                    "severity": "warning",
                    "code": "clipped_text",
                    "widget_id": w.id,
                    "message": format!("widget `{}` text ({text_w}x{text_h}px) clips inside {}x{}px", w.id, w.w, w.h),
                }));
            }
        }
    }

    let buttons: Vec<(&str, IntRect)> = input
        .widgets
        .iter()
        .filter(|w| w.kind == "button" && w.visible && w.enabled)
        .map(|w| {
            (
                w.id.as_str(),
                IntRect {
                    x: w.x,
                    y: w.y,
                    w: w.w,
                    h: w.h,
                },
            )
        })
        .collect();
    for i in 0..buttons.len() {
        for j in (i + 1)..buttons.len() {
            if buttons[i].1.overlaps(buttons[j].1) {
                has_error = true;
                let a = buttons[i].0.to_string();
                let b = buttons[j].0.to_string();
                diagnostics.push(json!({
                    "severity": "error",
                    "code": "overlapping_buttons",
                    "widget_id": a,
                    "message": format!("interactive buttons `{}` and `{}` overlap", buttons[i].0, buttons[j].0),
                }));
                overlapping_button_pairs.push([a, b]);
            }
        }
    }

    let pct = u32::from(input.center_zone_pct.clamp(1, 100));
    let cz_w = (input.viewport_w.saturating_mul(pct) / 100) as i32;
    let cz_h = (input.viewport_h.saturating_mul(pct) / 100) as i32;
    let center_safe_zone = IntRect {
        x: (viewport.w.saturating_sub(cz_w)) / 2,
        y: (viewport.h.saturating_sub(cz_h)) / 2,
        w: cz_w,
        h: cz_h,
    };
    let clipped_rects: Vec<IntRect> = input
        .widgets
        .iter()
        .filter(|w| w.visible && w.w > 0 && w.h > 0)
        .filter_map(|w| {
            IntRect {
                x: w.x,
                y: w.y,
                w: w.w,
                h: w.h,
            }
            .intersect(center_safe_zone)
        })
        .collect();
    let covered_area = rect_union_area(&clipped_rects);
    let safe_area = (center_safe_zone.w.max(0) as u64) * (center_safe_zone.h.max(0) as u64);
    let center_occlusion_pct = if safe_area == 0 {
        0.0
    } else {
        canonicalize_f32(((covered_area as f64 / safe_area as f64) * 100.0) as f32)
    };
    if center_occlusion_pct > input.max_center_occlusion_pct {
        diagnostics.push(json!({
            "severity": "warning",
            "code": "center_occlusion_exceeded",
            "message": format!(
                "center safe zone occlusion {center_occlusion_pct:.2}% exceeds {:.2}%",
                input.max_center_occlusion_pct
            ),
        }));
    }

    out_of_bounds_widgets.sort();
    out_of_bounds_widgets.dedup();
    clipped_text_widgets.sort();
    clipped_text_widgets.dedup();

    let report = json!({
        "ok": !has_error,
        "screen_id": input.screen_id,
        "center_occlusion_pct": center_occlusion_pct,
        "center_safe_zone": {
            "x": center_safe_zone.x,
            "y": center_safe_zone.y,
            "w": center_safe_zone.w,
            "h": center_safe_zone.h,
        },
        "out_of_bounds_widgets": out_of_bounds_widgets,
        "clipped_text_widgets": clipped_text_widgets,
        "overlapping_button_pairs": overlapping_button_pairs,
        "diagnostics": diagnostics,
    });
    with_state(|s| s.set_result_json(&report))
}
