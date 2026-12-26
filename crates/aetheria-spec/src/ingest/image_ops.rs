//! Canonical RGBA8 PNG encoding, alpha-trimming, and row-major grid slicing.

use crate::guardrails::RgbaImage;

use super::config::IngestError;

/// Deterministic canonical encoder for straight-alpha 8-bit RGBA PNG images.
///
/// Uses fixed compression and filter settings with no timestamps or metadata chunks so
/// identical pixel buffers always serialize to byte-identical PNG output.
pub fn encode_png_rgba(image: &RgbaImage) -> Result<Vec<u8>, IngestError> {
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| IngestError::InvalidPng("image dimensions overflow".to_string()))?;
    if image.rgba.len() != expected {
        return Err(IngestError::InvalidPng(format!(
            "RGBA buffer length mismatch: got {}, expected {expected}",
            image.rgba.len()
        )));
    }
    if image.width == 0 || image.height == 0 {
        return Err(IngestError::InvalidPng(
            "image dimensions must be non-zero".to_string(),
        ));
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Default);
        encoder.set_filter(png::FilterType::NoFilter);
        let mut writer = encoder
            .write_header()
            .map_err(|e| IngestError::InvalidPng(format!("failed to write PNG header: {e}")))?;
        writer
            .write_image_data(&image.rgba)
            .map_err(|e| IngestError::InvalidPng(format!("failed to write PNG pixels: {e}")))?;
    }
    Ok(out)
}

/// A single sliced sprite cell produced by [`alpha_trim_and_slice`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameSlice {
    /// Row-major 0-based frame index.
    pub index: u32,
    /// Origin X inside the trimmed sheet.
    pub x: u32,
    /// Origin Y inside the trimmed sheet.
    pub y: u32,
    /// Cell width in pixels.
    pub width: u32,
    /// Cell height in pixels.
    pub height: u32,
    /// Horizontal pixels trimmed from the left edge of the original image.
    pub trim_offset_x: u32,
    /// Vertical pixels trimmed from the top edge of the original image.
    pub trim_offset_y: u32,
    /// Cell RGBA8 pixel buffer.
    pub image: RgbaImage,
}

/// Output of [`alpha_trim_and_slice`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrimmedSheet {
    /// Canonical sheet after alpha-cleanup (and optional trim).
    pub image: RgbaImage,
    /// Number of grid columns (`>= 1`).
    pub cols: u32,
    /// Number of grid rows (`>= 1`).
    pub rows: u32,
    /// Cell width in pixels.
    pub cell_w: u32,
    /// Cell height in pixels.
    pub cell_h: u32,
    /// Row-major frame slices.
    pub frames: Vec<FrameSlice>,
    /// Pixels trimmed from original left edge.
    pub trim_left: u32,
    /// Pixels trimmed from original top edge.
    pub trim_top: u32,
    /// Count of stray pixels cleared to `(0, 0, 0, 0)` because `alpha < alpha_threshold`.
    pub cleared_stray_pixels: u64,
}

/// Clears stray pixels below `alpha_threshold`, optionally trims transparent outer borders,
/// and slices the resulting image into row-major cells.
///
/// When `cell_w` and `cell_h` are both specified, trimming preserves exact grid alignment
/// (trim offsets snap outward to frame boundaries and partial edge cells are zero-padded so
/// `width % cell_w == 0` and `height % cell_h == 0`).
pub fn alpha_trim_and_slice(
    src: &RgbaImage,
    alpha_threshold: u8,
    trim: bool,
    cell_w: Option<u32>,
    cell_h: Option<u32>,
) -> Result<TrimmedSheet, IngestError> {
    if src.width == 0 || src.height == 0 {
        return Err(IngestError::InvalidPng(
            "source image must have non-zero dimensions".to_string(),
        ));
    }
    let expected = (src.width as usize)
        .checked_mul(src.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| IngestError::InvalidPng("image dimensions overflow".to_string()))?;
    if src.rgba.len() != expected {
        return Err(IngestError::InvalidPng(format!(
            "RGBA length mismatch: got {}, expected {expected}",
            src.rgba.len()
        )));
    }
    if matches!((cell_w, cell_h), (Some(0), _) | (_, Some(0))) {
        return Err(IngestError::InvalidConfig(
            "cell_w and cell_h must be > 0 when provided".to_string(),
        ));
    }

    // 1. Clean stray pixels below alpha_threshold and detect tight opaque bounds.
    let mut cleaned = src.rgba.clone();
    let mut cleared_stray_pixels: u64 = 0;
    let mut min_x = src.width;
    let mut min_y = src.height;
    let mut max_x: Option<u32> = None;
    let mut max_y: Option<u32> = None;

    for y in 0..src.height {
        for x in 0..src.width {
            let idx = ((y * src.width + x) * 4) as usize;
            let a = cleaned[idx + 3];
            if a < alpha_threshold {
                if cleaned[idx] != 0 || cleaned[idx + 1] != 0 || cleaned[idx + 2] != 0 || a != 0 {
                    cleaned[idx] = 0;
                    cleaned[idx + 1] = 0;
                    cleaned[idx + 2] = 0;
                    cleaned[idx + 3] = 0;
                    cleared_stray_pixels = cleared_stray_pixels.saturating_add(1);
                }
            } else {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = Some(max_x.map_or(x, |m| m.max(x)));
                max_y = Some(max_y.map_or(y, |m| m.max(y)));
            }
        }
    }

    let (trim_left, trim_top, crop_w, crop_h) = match (trim, max_x, max_y) {
        (true, Some(mx), Some(my)) => {
            if let (Some(cw), Some(ch)) = (cell_w, cell_h) {
                // Align trim bounds outward to grid cell boundaries to preserve animation pivots.
                let tl = (min_x / cw) * cw;
                let tt = (min_y / ch) * ch;
                let br_x = ((mx / cw) + 1) * cw;
                let br_y = ((my / ch) + 1) * ch;
                (tl, tt, br_x - tl, br_y - tt)
            } else {
                (min_x, min_y, mx - min_x + 1, my - min_y + 1)
            }
        }
        (false, _, _) | (true, None, _) | (true, _, None) => (0, 0, src.width, src.height),
    };

    // Resolve final cell dimensions & grid padding.
    let (resolved_cw, resolved_ch) = match (cell_w, cell_h) {
        (Some(cw), Some(ch)) => (cw, ch),
        (Some(cw), None) => (cw, crop_h),
        (None, Some(ch)) => (crop_w, ch),
        (None, None) => (crop_w, crop_h),
    };

    let cols = crop_w.div_ceil(resolved_cw).max(1);
    let rows = crop_h.div_ceil(resolved_ch).max(1);
    let out_w = cols
        .checked_mul(resolved_cw)
        .ok_or_else(|| IngestError::InvalidPng("sheet width overflow".to_string()))?;
    let out_h = rows
        .checked_mul(resolved_ch)
        .ok_or_else(|| IngestError::InvalidPng("sheet height overflow".to_string()))?;

    let mut out_rgba = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
    for y in 0..crop_h {
        let sy = trim_top + y;
        if sy >= src.height {
            break;
        }
        for x in 0..crop_w {
            let sx = trim_left + x;
            if sx >= src.width {
                break;
            }
            let src_idx = ((sy * src.width + sx) * 4) as usize;
            let dst_idx = ((y * out_w + x) * 4) as usize;
            out_rgba[dst_idx..dst_idx + 4].copy_from_slice(&cleaned[src_idx..src_idx + 4]);
        }
    }

    let sheet_img = RgbaImage {
        width: out_w,
        height: out_h,
        rgba: out_rgba,
    };

    // 2. Slice into row-major cell frames.
    let mut frames = Vec::with_capacity((cols * rows) as usize);
    let mut index: u32 = 0;
    for r in 0..rows {
        for c in 0..cols {
            let fx = c * resolved_cw;
            let fy = r * resolved_ch;
            let mut cell_rgba = vec![0u8; (resolved_cw as usize) * (resolved_ch as usize) * 4];
            for y in 0..resolved_ch {
                let src_start = (((fy + y) * out_w + fx) * 4) as usize;
                let dst_start = ((y * resolved_cw) * 4) as usize;
                let row_bytes = (resolved_cw as usize) * 4;
                cell_rgba[dst_start..dst_start + row_bytes]
                    .copy_from_slice(&sheet_img.rgba[src_start..src_start + row_bytes]);
            }
            frames.push(FrameSlice {
                index,
                x: fx,
                y: fy,
                width: resolved_cw,
                height: resolved_ch,
                trim_offset_x: trim_left,
                trim_offset_y: trim_top,
                image: RgbaImage {
                    width: resolved_cw,
                    height: resolved_ch,
                    rgba: cell_rgba,
                },
            });
            index = index.saturating_add(1);
        }
    }

    Ok(TrimmedSheet {
        image: sheet_img,
        cols,
        rows,
        cell_w: resolved_cw,
        cell_h: resolved_ch,
        frames,
        trim_left,
        trim_top,
        cleared_stray_pixels,
    })
}
