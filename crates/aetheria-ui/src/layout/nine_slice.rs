//! Nine-slice panel border clamping and patch rectangle calculation.

use super::geometry::IntRect;

/// Computes the 9 sub-rectangles of a nine-slice panel in row-major order:
/// `[TL, T, TR, L, C, R, BL, B, BR]`, clamping borders gracefully when `rect` is smaller
/// than `left + right` or `top + bottom`.
pub fn compute_nine_slice_patches(rect: IntRect, border_px: [u32; 4]) -> [IntRect; 9] {
    let w = rect.w.max(0);
    let h = rect.h.max(0);
    let [raw_t, raw_r, raw_b, raw_l] = border_px;

    let clamp_pair = |a: u32, b: u32, total: i32| -> (i32, i32) {
        let total_u = total.max(0) as u64;
        let sum = u64::from(a).saturating_add(u64::from(b));
        if sum <= total_u || sum == 0 {
            (
                a.min(total.max(0) as u32) as i32,
                b.min(total.max(0) as u32) as i32,
            )
        } else {
            let scaled_a = (u64::from(a).saturating_mul(total_u) / sum) as i32;
            let scaled_b = total.saturating_sub(scaled_a).max(0);
            (scaled_a, scaled_b)
        }
    };

    let (l, r) = clamp_pair(raw_l, raw_r, w);
    let (t, b) = clamp_pair(raw_t, raw_b, h);
    let cw = w.saturating_sub(l.saturating_add(r)).max(0);
    let ch = h.saturating_sub(t.saturating_add(b)).max(0);

    let x0 = rect.x;
    let x1 = x0.saturating_add(l);
    let x2 = x1.saturating_add(cw);
    let y0 = rect.y;
    let y1 = y0.saturating_add(t);
    let y2 = y1.saturating_add(ch);

    [
        IntRect::new(x0, y0, l, t),
        IntRect::new(x1, y0, cw, t),
        IntRect::new(x2, y0, r, t),
        IntRect::new(x0, y1, l, ch),
        IntRect::new(x1, y1, cw, ch),
        IntRect::new(x2, y1, r, ch),
        IntRect::new(x0, y2, l, b),
        IntRect::new(x1, y2, cw, b),
        IntRect::new(x2, y2, r, b),
    ]
}
