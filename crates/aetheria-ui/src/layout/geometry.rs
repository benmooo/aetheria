//! Integer pixel rectangle geometry and scaled embedded bitmap text metrics.

use aetheria_perception::{FONT_ADVANCE, FONT_HEIGHT, RectF32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Axis-aligned integer pixel rectangle (Y-down screen space).
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct IntRect {
    /// Left X pixel coordinate.
    pub x: i32,
    /// Top Y pixel coordinate.
    pub y: i32,
    /// Width in pixels.
    pub w: i32,
    /// Height in pixels.
    pub h: i32,
}

impl IntRect {
    /// Creates a new integer pixel rectangle.
    #[inline]
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge `x + w`.
    #[inline]
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    /// Bottom edge `y + h`.
    #[inline]
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    /// Center pixel coordinate `(cx, cy)`.
    #[inline]
    pub const fn center(self) -> (i32, i32) {
        (
            self.x.saturating_add(self.w / 2),
            self.y.saturating_add(self.h / 2),
        )
    }

    /// Returns `true` if `w > 0 && h > 0`.
    #[inline]
    pub const fn is_non_empty(self) -> bool {
        self.w > 0 && self.h > 0
    }

    /// Returns this rectangle inset on all four sides by `margin`.
    #[inline]
    pub fn inset(self, margin: i32) -> Self {
        Self {
            x: self.x.saturating_add(margin),
            y: self.y.saturating_add(margin),
            w: self.w.saturating_sub(margin.saturating_mul(2)).max(0),
            h: self.h.saturating_sub(margin.saturating_mul(2)).max(0),
        }
    }

    /// Returns this rectangle inset by `[top, right, bottom, left]` pixel margins.
    #[inline]
    pub fn inset_sides(self, sides: [i32; 4]) -> Self {
        let [t, r, b, l] = [
            sides[0].max(0),
            sides[1].max(0),
            sides[2].max(0),
            sides[3].max(0),
        ];
        Self {
            x: self.x.saturating_add(l),
            y: self.y.saturating_add(t),
            w: self.w.saturating_sub(l.saturating_add(r)).max(0),
            h: self.h.saturating_sub(t.saturating_add(b)).max(0),
        }
    }

    /// Returns the intersection rectangle, or `None` if disjoint.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 && y1 > y0 {
            Some(Self::new(x0, y0, x1 - x0, y1 - y0))
        } else {
            None
        }
    }

    /// Returns `true` when `self` lies completely inside `outer`.
    #[inline]
    pub const fn is_contained_in(self, outer: Self) -> bool {
        self.x >= outer.x
            && self.y >= outer.y
            && self.right() <= outer.right()
            && self.bottom() <= outer.bottom()
    }

    /// Returns `true` when `self` and `other` share positive area.
    #[inline]
    pub fn overlaps(self, other: Self) -> bool {
        self.intersect(other).is_some()
    }

    /// Converts to [`RectF32`] for `aetheria-perception` draw commands.
    #[inline]
    pub fn to_rect_f32(self) -> RectF32 {
        RectF32::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32)
    }
}

/// Returns `true` for East Asian / CJK / fullwidth characters that occupy ~2× ASCII advance.
fn is_wide_glyph(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
    )
}

/// Deterministically measures single-line text pixel bounds scaled from the embedded 5×7 font.
///
/// Uses integer arithmetic exclusively; for printable ASCII at `font_size_px == 7` this matches
/// `aetheria_perception::measure_text_px` exactly.
pub fn measure_text_px_scaled(text: &str, font_size_px: u32) -> (u32, u32) {
    if text.is_empty() || font_size_px == 0 {
        return (0, 0);
    }
    let mut base_advance: u32 = 0;
    for ch in text.chars() {
        let adv = if is_wide_glyph(ch) {
            FONT_ADVANCE * 2
        } else {
            FONT_ADVANCE
        };
        base_advance = base_advance.saturating_add(adv);
    }
    let base_w = base_advance.saturating_sub(1);
    let scaled_w = base_w.saturating_mul(font_size_px).div_ceil(FONT_HEIGHT);
    (scaled_w, font_size_px)
}
