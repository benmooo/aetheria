//! Deterministic 3×3 Sobel 2D tangent-space normal-map synthesis.

use aetheria_math::canonicalize_f64;

use crate::guardrails::RgbaImage;

use super::config::NormalHeightMode;

#[inline]
fn round_clamp_u8(v: f64) -> u8 {
    let r = if v >= 0.0 {
        (v + 0.5).floor()
    } else {
        (v - 0.5).ceil()
    };
    r.clamp(0.0, 255.0) as u8
}

/// Computes a deterministic bounded chamfer-style alpha bevel heightfield in `[0.0, 1.0]`.
fn compute_alpha_bevel_field(image: &RgbaImage, alpha_threshold: u8, radius: u32) -> Vec<f64> {
    let w = image.width as usize;
    let h = image.height as usize;
    let max_d = radius.max(1) as f64;
    let mut dist = vec![0.0_f64; w * h];

    // Initialize interior pixels to max_d, transparent pixels to 0.0.
    for y in 0..h {
        for x in 0..w {
            let a = image.rgba[(y * w + x) * 4 + 3];
            dist[y * w + x] = if a >= alpha_threshold { max_d } else { 0.0 };
        }
    }

    // Forward chamfer distance pass (exact deterministic two-pass transform).
    const DIAG: f64 = core::f64::consts::SQRT_2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut d = dist[i];
            if d == 0.0 {
                continue;
            }
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                d = d.min(1.0);
            }
            if x > 0 {
                d = d.min(dist[i - 1] + 1.0);
            }
            if y > 0 {
                d = d.min(dist[i - w] + 1.0);
                if x > 0 {
                    d = d.min(dist[i - w - 1] + DIAG);
                }
                if x + 1 < w {
                    d = d.min(dist[i - w + 1] + DIAG);
                }
            }
            dist[i] = d;
        }
    }

    // Backward chamfer distance pass.
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut d = dist[i];
            if d == 0.0 {
                continue;
            }
            if x + 1 < w {
                d = d.min(dist[i + 1] + 1.0);
            }
            if y + 1 < h {
                d = d.min(dist[i + w] + 1.0);
                if x + 1 < w {
                    d = d.min(dist[i + w + 1] + DIAG);
                }
                if x > 0 {
                    d = d.min(dist[i + w - 1] + DIAG);
                }
            }
            dist[i] = d;
        }
    }

    for v in &mut dist {
        *v = canonicalize_f64((*v / max_d).clamp(0.0, 1.0));
    }
    dist
}

/// Synthesizes a deterministic tangent-space `Normal2D` RGBA8 map using a 3×3 Sobel kernel.
///
/// Encoding convention matches `crates/aetheria-render/shaders/lighting_2d.wgsl` and
/// `sdf_primitives.wgsl`: `+X` right, `+Y` up, `+Z` out of screen, with flat normals
/// encoded as `(128, 128, 255)` and source alpha preserved in `.a`.
pub fn synthesize_normal_map(
    image: &RgbaImage,
    mode: NormalHeightMode,
    strength: f32,
    alpha_threshold: u8,
    bevel_weight: f32,
    bevel_radius: u32,
) -> RgbaImage {
    let w = image.width as usize;
    let h = image.height as usize;
    let count = w * h;

    let luma = |idx: usize| -> f64 {
        let a = image.rgba[idx + 3];
        if a < alpha_threshold {
            return 0.0;
        }
        let r = image.rgba[idx] as f64 / 255.0;
        let g = image.rgba[idx + 1] as f64 / 255.0;
        let b = image.rgba[idx + 2] as f64 / 255.0;
        canonicalize_f64(0.2126 * r + 0.7152 * g + 0.0722 * b)
    };

    let bevel = match mode {
        NormalHeightMode::Luminance => Vec::new(),
        NormalHeightMode::AlphaBevel | NormalHeightMode::Hybrid => {
            compute_alpha_bevel_field(image, alpha_threshold, bevel_radius)
        }
    };

    let bw = if bevel_weight.is_finite() {
        bevel_weight.clamp(0.0, 1.0) as f64
    } else {
        0.5
    };
    let mut height = vec![0.0_f64; count];
    for i in 0..count {
        let px_idx = i * 4;
        if image.rgba[px_idx + 3] < alpha_threshold {
            height[i] = 0.0;
            continue;
        }
        height[i] = match mode {
            NormalHeightMode::Luminance => luma(px_idx),
            NormalHeightMode::AlphaBevel => bevel[i],
            NormalHeightMode::Hybrid => canonicalize_f64((1.0 - bw) * luma(px_idx) + bw * bevel[i]),
        };
    }

    let sample_h = |sx: isize, sy: isize| -> f64 {
        if sx < 0 || sy < 0 || sx >= w as isize || sy >= h as isize {
            return 0.0;
        }
        height[(sy as usize) * w + (sx as usize)]
    };

    let s = if strength.is_finite() && strength >= 0.0 {
        strength as f64
    } else {
        2.0
    };

    let mut out_rgba = vec![0u8; count * 4];
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let xi = x as isize;
            let idx = (y * w + x) * 4;
            let src_a = image.rgba[idx + 3];
            if src_a < alpha_threshold {
                out_rgba[idx] = 128;
                out_rgba[idx + 1] = 128;
                out_rgba[idx + 2] = 255;
                out_rgba[idx + 3] = 0;
                continue;
            }

            let h00 = sample_h(xi - 1, yi - 1);
            let h10 = sample_h(xi, yi - 1);
            let h20 = sample_h(xi + 1, yi - 1);
            let h01 = sample_h(xi - 1, yi);
            let h21 = sample_h(xi + 1, yi);
            let h02 = sample_h(xi - 1, yi + 1);
            let h12 = sample_h(xi, yi + 1);
            let h22 = sample_h(xi + 1, yi + 1);

            // 3x3 Sobel gradients in image space (+X right, +Y down).
            let gx = (h20 + 2.0 * h21 + h22) - (h00 + 2.0 * h01 + h02);
            let gy = (h02 + 2.0 * h12 + h22) - (h00 + 2.0 * h10 + h20);

            // OpenGL tangent space (+X right, +Y up, +Z out of screen).
            let raw_nx = -gx * s;
            let raw_ny = gy * s;
            let raw_nz = 1.0_f64;

            let len_sq = raw_nx * raw_nx + raw_ny * raw_ny + raw_nz * raw_nz;
            let (nx, ny, nz) = if len_sq.is_finite() && len_sq > 0.0 {
                let inv = 1.0 / len_sq.sqrt();
                (
                    canonicalize_f64(raw_nx * inv),
                    canonicalize_f64(raw_ny * inv),
                    canonicalize_f64(raw_nz * inv),
                )
            } else {
                (0.0, 0.0, 1.0)
            };

            out_rgba[idx] = round_clamp_u8((nx * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 1] = round_clamp_u8((ny * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 2] = round_clamp_u8((nz * 0.5 + 0.5) * 255.0);
            out_rgba[idx + 3] = src_a;
        }
    }

    RgbaImage {
        width: image.width,
        height: image.height,
        rgba: out_rgba,
    }
}
