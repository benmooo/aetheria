//! Tier-1 CPU rasterizer (`tiny-skia`), contact sheets, and golden PNG diffing (`AKA-174`).

use aetheria_math::{StateHash, Tick, atan2_f32, cos_f32, sin_f32};
use aetheria_sim::InvariantViolation;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use crate::draw_list::{DrawList, DrawShape, LegendEntry, Rgba8};
use crate::font::blit_text_rgba;

/// Errors emitted by Tier-1 rendering and PNG diffing.
#[derive(Debug, Error)]
pub enum PerceptionError {
    /// Width or height was zero or exceeded allocation limits.
    #[error("invalid raster dimensions {width}x{height}")]
    InvalidDimensions {
        /// Requested width in pixels.
        width: u32,
        /// Requested height in pixels.
        height: u32,
    },
    /// Supplied RGBA buffer length did not match `width * height * 4`.
    #[error("buffer size mismatch: expected {expected} bytes, got {actual}")]
    BufferSizeMismatch {
        /// Expected byte length.
        expected: usize,
        /// Actual byte length.
        actual: usize,
    },
    /// PNG encoding failed.
    #[error("failed to encode PNG: {0}")]
    PngEncode(String),
    /// Host artifact write failed.
    #[error("failed to write PNG artifact: {0}")]
    Io(String),
}

/// Straight-alpha RGBA8 CPU framebuffer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameBuffer {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixel bytes (`width * height * 4`).
    pub rgba: Vec<u8>,
}

impl FrameBuffer {
    /// Creates a solid-filled straight-alpha [`FrameBuffer`].
    pub fn filled(width: u32, height: u32, color: Rgba8) -> Result<Self, PerceptionError> {
        if width == 0 || height == 0 {
            return Err(PerceptionError::InvalidDimensions { width, height });
        }
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or(PerceptionError::InvalidDimensions { width, height })?;
        let mut rgba = Vec::with_capacity(pixels * 4);
        for _ in 0..pixels {
            rgba.extend_from_slice(&[color.r, color.g, color.b, color.a]);
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Encodes the framebuffer as deterministic PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, PerceptionError> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Default);
            encoder.set_filter(png::FilterType::Sub);
            let mut writer = encoder
                .write_header()
                .map_err(|e| PerceptionError::PngEncode(e.to_string()))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| PerceptionError::PngEncode(e.to_string()))?;
        }
        Ok(out)
    }
}

/// Metadata describing a single panel in a contact sheet.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContactSheetPanel {
    /// Zero-based panel index.
    pub panel_index: usize,
    /// Grid column index.
    pub col: u32,
    /// Grid row index.
    pub row: u32,
    /// Top-left pixel X in the composite sheet.
    pub x: u32,
    /// Top-left pixel Y in the composite sheet.
    pub y: u32,
    /// Panel width in pixels.
    pub width: u32,
    /// Panel height in pixels.
    pub height: u32,
    /// Simulation tick rendered in this panel.
    pub tick: Tick,
    /// Hex `BLAKE3` state hash for this tick.
    pub state_hash: String,
    /// Number of active invariant violations in this panel.
    pub violation_count: usize,
}

/// Structured sidecar legend JSON emitted alongside a contact sheet PNG.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContactSheetLegend {
    /// Grid column count.
    pub cols: u32,
    /// Grid row count.
    pub rows: u32,
    /// Single panel width in pixels.
    pub panel_width: u32,
    /// Single panel height in pixels.
    pub panel_height: u32,
    /// Composite sheet width in pixels.
    pub width: u32,
    /// Composite sheet height in pixels.
    pub height: u32,
    /// Per-panel metadata.
    pub panels: Vec<ContactSheetPanel>,
    /// Combined color legend entries.
    pub entries: Vec<LegendEntry>,
}

/// Rendered multi-frame contact sheet PNG plus structured sidecar legend.
#[derive(Clone, Debug)]
pub struct ContactSheet {
    /// Composite RGBA8 framebuffer.
    pub frame: FrameBuffer,
    /// Encoded PNG bytes.
    pub png_bytes: Vec<u8>,
    /// Structured sidecar metadata.
    pub legend: ContactSheetLegend,
}

/// Result of comparing a candidate RGBA frame against a golden baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualDiffReport {
    /// `true` when `diff_pct <= max_diff_pct`.
    pub passed: bool,
    /// Number of pixels exceeding `channel_tolerance`.
    pub diff_pixel_count: u64,
    /// Percentage (`0.0..=100.0`) of differing pixels.
    pub diff_pct: f64,
    /// Tight bounding box `[x, y, w, h]` covering all differing pixels (`None` if identical).
    pub changed_bbox: Option<[u32; 4]>,
    /// Straight-alpha RGBA8 diff heatmap (changed pixels in magenta over dimmed baseline).
    pub diff_rgba: Vec<u8>,
}

#[inline]
fn to_skia_color(c: Rgba8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

#[inline]
fn unpremultiply_pixmap(pixmap: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let a = px.alpha();
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(&[px.red(), px.green(), px.blue(), 255]);
        } else {
            let af = f32::from(a);
            let r = ((f32::from(px.red()) * 255.0) / af + 0.5).min(255.0) as u8;
            let g = ((f32::from(px.green()) * 255.0) / af + 0.5).min(255.0) as u8;
            let b = ((f32::from(px.blue()) * 255.0) / af + 0.5).min(255.0) as u8;
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    out
}

/// Renders a [`DrawList`] into a straight-alpha RGBA8 [`FrameBuffer`] using `tiny-skia`
/// and the embedded deterministic 5×7 ASCII bitmap font.
pub fn render_frame(
    draw_list: &DrawList,
    width: u32,
    height: u32,
) -> Result<FrameBuffer, PerceptionError> {
    if width == 0 || height == 0 {
        return Err(PerceptionError::InvalidDimensions { width, height });
    }
    let mut pixmap =
        Pixmap::new(width, height).ok_or(PerceptionError::InvalidDimensions { width, height })?;
    pixmap.fill(to_skia_color(draw_list.background));

    let vp = draw_list.viewport;
    let vp_w = if vp.w.is_finite() && vp.w > 0.0 {
        vp.w
    } else {
        1.0
    };
    let vp_h = if vp.h.is_finite() && vp.h > 0.0 {
        vp.h
    } else {
        1.0
    };
    let sx = width as f32 / vp_w;
    let sy = height as f32 / vp_h;
    let uniform_scale = sx.min(sy);
    let tx = (width as f32 - vp_w * uniform_scale) * 0.5 - vp.x * uniform_scale;
    let ty = (height as f32 - vp_h * uniform_scale) * 0.5 - vp.y * uniform_scale;

    let map_x = |wx: f32| wx * uniform_scale + tx;
    let map_y = |wy: f32| wy * uniform_scale + ty;
    let map_w = |ww: f32| ww * uniform_scale;

    let mut deferred_labels: Vec<(i32, i32, String, Rgba8, Option<Rgba8>)> = Vec::new();
    let xf = Transform::identity();

    for cmd in &draw_list.commands {
        match &cmd.shape {
            DrawShape::FillRect { rect, color } => {
                let x = map_x(rect.x);
                let y = map_y(rect.y);
                let w = map_w(rect.w);
                let h = map_w(rect.h);
                if let Some(r) = Rect::from_xywh(x, y, w.max(0.0), h.max(0.0)) {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(*color));
                    paint.anti_alias = false;
                    pixmap.fill_rect(r, &paint, xf, None);
                }
            }
            DrawShape::StrokeRect { rect, color, width } => {
                let x = map_x(rect.x);
                let y = map_y(rect.y);
                let w = map_w(rect.w);
                let h = map_w(rect.h);
                if let Some(r) = Rect::from_xywh(x, y, w.max(0.0), h.max(0.0)) {
                    let mut pb = PathBuilder::new();
                    pb.push_rect(r);
                    if let Some(path) = pb.finish() {
                        let mut paint = Paint::default();
                        paint.set_color(to_skia_color(*color));
                        paint.anti_alias = true;
                        let stroke = Stroke {
                            width: map_w(*width).max(1.0),
                            ..Stroke::default()
                        };
                        pixmap.stroke_path(&path, &paint, &stroke, xf, None);
                    }
                }
            }
            DrawShape::FillCircle {
                cx,
                cy,
                radius,
                color,
            } => {
                if let Some(path) =
                    PathBuilder::from_circle(map_x(*cx), map_y(*cy), map_w(*radius).max(0.5))
                {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(*color));
                    paint.anti_alias = true;
                    pixmap.fill_path(&path, &paint, FillRule::Winding, xf, None);
                }
            }
            DrawShape::StrokeCircle {
                cx,
                cy,
                radius,
                color,
                width,
            } => {
                if let Some(path) =
                    PathBuilder::from_circle(map_x(*cx), map_y(*cy), map_w(*radius).max(0.5))
                {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(*color));
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: map_w(*width).max(1.0),
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, xf, None);
                }
            }
            DrawShape::Line {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            } => {
                let mut pb = PathBuilder::new();
                pb.move_to(map_x(*x0), map_y(*y0));
                pb.line_to(map_x(*x1), map_y(*y1));
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(*color));
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: map_w(*width).max(1.0),
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, xf, None);
                }
            }
            DrawShape::Arrow {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            } => {
                let px0 = map_x(*x0);
                let py0 = map_y(*y0);
                let px1 = map_x(*x1);
                let py1 = map_y(*y1);
                let angle = atan2_f32(py1 - py0, px1 - px0);
                let head_len = map_w(4.0).max(4.0);
                let left = angle + 2.5;
                let right = angle - 2.5;

                let mut pb = PathBuilder::new();
                pb.move_to(px0, py0);
                pb.line_to(px1, py1);
                pb.move_to(px1, py1);
                pb.line_to(
                    px1 + cos_f32(left) * head_len,
                    py1 + sin_f32(left) * head_len,
                );
                pb.move_to(px1, py1);
                pb.line_to(
                    px1 + cos_f32(right) * head_len,
                    py1 + sin_f32(right) * head_len,
                );
                if let Some(path) = pb.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(to_skia_color(*color));
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: map_w(*width).max(1.0),
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &stroke, xf, None);
                }
            }
            DrawShape::Label {
                x,
                y,
                text,
                color,
                bg,
            } => {
                deferred_labels.push((
                    map_x(*x) as i32,
                    map_y(*y) as i32,
                    text.clone(),
                    *color,
                    *bg,
                ));
            }
        }
    }

    let mut rgba = unpremultiply_pixmap(&pixmap);
    for (lx, ly, text, color, bg) in deferred_labels {
        blit_text_rgba(&mut rgba, width, height, lx, ly, &text, color, bg);
    }

    Ok(FrameBuffer {
        width,
        height,
        rgba,
    })
}

/// Renders multiple frames into a gridded contact sheet PNG with tick headers and a
/// structured sidecar [`ContactSheetLegend`].
pub fn render_contact_sheet(
    frames: &[(Tick, StateHash, Vec<InvariantViolation>, &DrawList)],
    cols: u32,
    panel_w: u32,
    panel_h: u32,
) -> Result<ContactSheet, PerceptionError> {
    if frames.is_empty() || cols == 0 || panel_w == 0 || panel_h == 0 {
        return Err(PerceptionError::InvalidDimensions {
            width: cols.saturating_mul(panel_w),
            height: panel_h,
        });
    }

    let actual_cols = cols.min(frames.len() as u32);
    let rows = (frames.len() as u32).div_ceil(actual_cols);
    let sheet_w = actual_cols.saturating_mul(panel_w);
    let sheet_h = rows.saturating_mul(panel_h);
    let mut sheet = FrameBuffer::filled(sheet_w, sheet_h, Rgba8::BG_SLATE)?;

    let mut panels = Vec::with_capacity(frames.len());
    let mut legend_entries: Vec<LegendEntry> = Vec::new();
    let mut seen_labels: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for (idx, (tick, hash, violations, draw_list)) in frames.iter().enumerate() {
        let col = (idx as u32) % actual_cols;
        let row = (idx as u32) / actual_cols;
        let dst_x = col * panel_w;
        let dst_y = row * panel_h;

        let mut panel_fb = render_frame(draw_list, panel_w, panel_h)?;
        let header = if violations.is_empty() {
            format!("t={}", tick.as_u64())
        } else {
            format!("t={} !{}", tick.as_u64(), violations.len())
        };
        let header_color = if violations.is_empty() {
            Rgba8::WHITE
        } else {
            Rgba8::VIOLATION
        };
        blit_text_rgba(
            &mut panel_fb.rgba,
            panel_w,
            panel_h,
            4,
            4,
            &header,
            header_color,
            Some(Rgba8::new(0, 0, 0, 210)),
        );

        // Copy panel rows into the composite sheet buffer.
        let row_bytes = (panel_w * 4) as usize;
        for py in 0..panel_h {
            let src_start = (py as usize) * row_bytes;
            let dst_start = (((dst_y + py) * sheet_w + dst_x) * 4) as usize;
            sheet.rgba[dst_start..dst_start + row_bytes]
                .copy_from_slice(&panel_fb.rgba[src_start..src_start + row_bytes]);
        }

        for entry in &draw_list.legend {
            if seen_labels.insert(entry.label.clone()) {
                legend_entries.push(entry.clone());
            }
        }

        panels.push(ContactSheetPanel {
            panel_index: idx,
            col,
            row,
            x: dst_x,
            y: dst_y,
            width: panel_w,
            height: panel_h,
            tick: *tick,
            state_hash: hash.to_hex(),
            violation_count: violations.len(),
        });
    }

    let png_bytes = sheet.encode_png()?;
    Ok(ContactSheet {
        frame: sheet,
        png_bytes,
        legend: ContactSheetLegend {
            cols: actual_cols,
            rows,
            panel_width: panel_w,
            panel_height: panel_h,
            width: sheet_w,
            height: sheet_h,
            panels,
            entries: legend_entries,
        },
    })
}

/// Compares two straight-alpha RGBA8 buffers per ADR-0005 §5: a pixel differs when
/// `max(|dR|, |dG|, |dB|, |dA|) > channel_tolerance`.
pub fn diff_png(
    baseline_rgba: &[u8],
    candidate_rgba: &[u8],
    width: u32,
    height: u32,
    channel_tolerance: u8,
    max_diff_pct: f64,
) -> Result<VisualDiffReport, PerceptionError> {
    if width == 0 || height == 0 {
        return Err(PerceptionError::InvalidDimensions { width, height });
    }
    let total_pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PerceptionError::InvalidDimensions { width, height })?;
    let expected = total_pixels * 4;
    if baseline_rgba.len() != expected {
        return Err(PerceptionError::BufferSizeMismatch {
            expected,
            actual: baseline_rgba.len(),
        });
    }
    if candidate_rgba.len() != expected {
        return Err(PerceptionError::BufferSizeMismatch {
            expected,
            actual: candidate_rgba.len(),
        });
    }

    let mut diff_rgba = vec![0u8; expected];
    let mut diff_count: u64 = 0;
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0u32;
    let mut max_y = 0u32;

    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let dr = baseline_rgba[idx].abs_diff(candidate_rgba[idx]);
            let dg = baseline_rgba[idx + 1].abs_diff(candidate_rgba[idx + 1]);
            let db = baseline_rgba[idx + 2].abs_diff(candidate_rgba[idx + 2]);
            let da = baseline_rgba[idx + 3].abs_diff(candidate_rgba[idx + 3]);
            let max_delta = dr.max(dg).max(db).max(da);

            if max_delta > channel_tolerance {
                diff_count += 1;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                // Highlight differing pixel in bright magenta.
                diff_rgba[idx] = 255;
                diff_rgba[idx + 1] = 0;
                diff_rgba[idx + 2] = 220;
                diff_rgba[idx + 3] = 255;
            } else {
                // Dim matching baseline pixel for contrast.
                diff_rgba[idx] = baseline_rgba[idx] / 3;
                diff_rgba[idx + 1] = baseline_rgba[idx + 1] / 3;
                diff_rgba[idx + 2] = baseline_rgba[idx + 2] / 3;
                diff_rgba[idx + 3] = 255;
            }
        }
    }

    let diff_pct = (diff_count as f64 / total_pixels as f64) * 100.0;
    let changed_bbox = if diff_count > 0 {
        Some([min_x, min_y, max_x - min_x + 1, max_y - min_y + 1])
    } else {
        None
    };

    Ok(VisualDiffReport {
        passed: diff_pct <= max_diff_pct,
        diff_pixel_count: diff_count,
        diff_pct,
        changed_bbox,
        diff_rgba,
    })
}

/// Writes encoded PNG bytes to disk on native targets (gated off on `wasm32`).
#[cfg(not(target_arch = "wasm32"))]
pub fn write_png_artifact(path: &std::path::Path, png_bytes: &[u8]) -> Result<(), PerceptionError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| PerceptionError::Io(e.to_string()))?;
    }
    std::fs::write(path, png_bytes).map_err(|e| PerceptionError::Io(e.to_string()))
}
