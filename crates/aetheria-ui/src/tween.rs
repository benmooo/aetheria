//! Deterministic tick-based UI tween curves and evaluators (fade, slide, scale-pop).
//!
//! All evaluation uses pure integer/rational arithmetic (zero `libm` transcendentals,
//! zero wall-clock time) so animations replay bit-identically across platforms and WASM.

use aetheria_perception::Rgba8;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::layout::IntRect;

/// Basis-point denominator (`10_000 == 1.0`).
pub const TWEEN_UNIT_BP: u32 = 10_000;

/// Deterministic polynomial easing curves evaluated on `t_bp` in `0..=10_000`.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiEasing {
    /// Constant-rate linear interpolation.
    Linear,
    /// Fast start, gentle deceleration (`1 - (1 - t)^2`).
    #[default]
    EaseOutQuad,
    /// Gentle start, accelerating finish (`t^2`).
    EaseInQuad,
    /// Smooth cubic ease-in-out.
    EaseInOutCubic,
    /// Overshooting pop settle (`1 + c3*(t-1)^3 + c1*(t-1)^2`, `c1 = 1.70158`).
    EaseOutBack,
}

impl UiEasing {
    /// Evaluates the easing curve at normalized basis-point progress `t_bp` (`0..=10_000`).
    ///
    /// Returns a signed basis-point factor (normally `0..=10_000`, briefly exceeding `10_000`
    /// during [`UiEasing::EaseOutBack`] overshoot).
    #[inline]
    pub fn eval_bp(self, t_bp: u32) -> i64 {
        let t = t_bp.min(TWEEN_UNIT_BP) as i64;
        let u = TWEEN_UNIT_BP as i64;
        match self {
            UiEasing::Linear => t,
            UiEasing::EaseOutQuad => {
                let inv = u - t;
                u - (inv * inv) / u
            }
            UiEasing::EaseInQuad => (t * t) / u,
            UiEasing::EaseInOutCubic => {
                if t * 2 < u {
                    (4 * t * t * t) / (u * u)
                } else {
                    let inv = 2 * (u - t);
                    u - (inv * inv * inv) / (2 * u * u)
                }
            }
            UiEasing::EaseOutBack => {
                // Standard Robert Penner EaseOutBack constants scaled to 10_000:
                // c1 = 1.70158 -> 17_016, c3 = c1 + 1 -> 27_016.
                let c1: i64 = 17_016;
                let c3: i64 = 27_016;
                let x = t - u; // in [-u, 0]
                let x2 = (x * x) / u;
                let x3 = (x2 * x) / u;
                u + (c3 * x3 + c1 * x2) / u
            }
        }
    }
}

/// Tween channel definition in basis points or integer pixel offsets.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiTweenKind {
    /// Multiplicative opacity fade (`0` = transparent, `10_000` = opaque).
    Fade {
        /// Starting alpha in basis points (`0..=10_000`).
        from_alpha_bp: u16,
        /// Ending alpha in basis points (`0..=10_000`).
        to_alpha_bp: u16,
    },
    /// Additive integer pixel offset slide.
    Slide {
        /// Starting `[dx, dy]` pixel offset.
        from_offset: [i32; 2],
        /// Ending `[dx, dy]` pixel offset.
        to_offset: [i32; 2],
    },
    /// Center-preserving uniform scale pop (`10_000` = `1.0x`).
    ScalePop {
        /// Starting scale in basis points (`0..=30_000`).
        from_scale_bp: u16,
        /// Ending scale in basis points (`0..=30_000`).
        to_scale_bp: u16,
    },
}

/// Serializable tween specification attached to a widget (`[[widget]].tweens`).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct UiTweenDef {
    /// Tween channel and endpoints.
    #[serde(flatten)]
    pub kind: UiTweenKind,
    /// Delay in fixed simulation ticks before the tween starts.
    #[serde(default)]
    pub delay_ticks: u32,
    /// Duration in fixed simulation ticks (`0` snaps immediately after delay).
    #[serde(default = "default_duration_ticks")]
    pub duration_ticks: u32,
    /// Easing curve applied to normalized progress.
    #[serde(default)]
    pub easing: UiEasing,
}

const fn default_duration_ticks() -> u32 {
    12
}

/// Combined deterministic sample of all tweens evaluated at a tick.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct UiTweenSample {
    /// Combined alpha multiplier in basis points (`0..=10_000`).
    pub alpha_bp: u16,
    /// Combined additive pixel offset `[dx, dy]`.
    pub offset_px: [i32; 2],
    /// Combined scale multiplier in basis points (`10_000` = `1.0x`).
    pub scale_bp: u16,
    /// `true` once all contributing tweens have reached their final tick.
    pub complete: bool,
}

impl Default for UiTweenSample {
    fn default() -> Self {
        Self {
            alpha_bp: TWEEN_UNIT_BP as u16,
            offset_px: [0, 0],
            scale_bp: TWEEN_UNIT_BP as u16,
            complete: true,
        }
    }
}

/// Stateful tick-based tween runner tracking `start_tick` for a screen or toast.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct UiTweenState {
    /// Simulation tick when the animation began.
    pub start_tick: u64,
}

impl UiTweenState {
    /// Creates a tween state starting at `start_tick`.
    #[inline]
    pub const fn new(start_tick: u64) -> Self {
        Self { start_tick }
    }

    /// Computes elapsed ticks saturating at zero if `current_tick < start_tick`.
    #[inline]
    pub const fn elapsed(self, current_tick: u64) -> u64 {
        current_tick.saturating_sub(self.start_tick)
    }

    /// Evaluates a single tween definition at `current_tick`.
    #[inline]
    pub fn evaluate_one(self, def: &UiTweenDef, current_tick: u64) -> UiTweenSample {
        evaluate_tween(def, self.elapsed(current_tick))
    }

    /// Evaluates and composes multiple tween definitions at `current_tick`.
    #[inline]
    pub fn evaluate_all(self, defs: &[UiTweenDef], current_tick: u64) -> UiTweenSample {
        evaluate_tweens(defs, self.elapsed(current_tick))
    }
}

#[inline]
fn lerp_bp_i64(from: i64, to: i64, eased_bp: i64) -> i64 {
    let u = TWEEN_UNIT_BP as i64;
    from + ((to - from).saturating_mul(eased_bp)) / u
}

/// Evaluates a single [`UiTweenDef`] at `elapsed_ticks` past animation start.
pub fn evaluate_tween(def: &UiTweenDef, elapsed_ticks: u64) -> UiTweenSample {
    let delay = u64::from(def.delay_ticks);
    let dur = u64::from(def.duration_ticks);

    let (eased_bp, complete) = if elapsed_ticks < delay {
        (0, false)
    } else if dur == 0 {
        (TWEEN_UNIT_BP as i64, true)
    } else {
        let local = elapsed_ticks - delay;
        if local >= dur {
            (TWEEN_UNIT_BP as i64, true)
        } else {
            let t_bp = ((local.saturating_mul(u64::from(TWEEN_UNIT_BP))) / dur) as u32;
            (def.easing.eval_bp(t_bp), false)
        }
    };

    let mut sample = UiTweenSample {
        complete,
        ..UiTweenSample::default()
    };

    match def.kind {
        UiTweenKind::Fade {
            from_alpha_bp,
            to_alpha_bp,
        } => {
            let v = lerp_bp_i64(i64::from(from_alpha_bp), i64::from(to_alpha_bp), eased_bp);
            sample.alpha_bp = v.clamp(0, i64::from(TWEEN_UNIT_BP)) as u16;
        }
        UiTweenKind::Slide {
            from_offset,
            to_offset,
        } => {
            let dx = lerp_bp_i64(i64::from(from_offset[0]), i64::from(to_offset[0]), eased_bp);
            let dy = lerp_bp_i64(i64::from(from_offset[1]), i64::from(to_offset[1]), eased_bp);
            sample.offset_px = [
                dx.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                dy.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            ];
        }
        UiTweenKind::ScalePop {
            from_scale_bp,
            to_scale_bp,
        } => {
            let v = lerp_bp_i64(i64::from(from_scale_bp), i64::from(to_scale_bp), eased_bp);
            sample.scale_bp = v.clamp(0, 30_000) as u16;
        }
    }
    sample
}

/// Evaluates and composes multiple [`UiTweenDef`] entries deterministically.
///
/// Fade and scale compose multiplicatively; slide offsets compose additively.
pub fn evaluate_tweens(defs: &[UiTweenDef], elapsed_ticks: u64) -> UiTweenSample {
    let mut out = UiTweenSample::default();
    if defs.is_empty() {
        return out;
    }
    let u = u64::from(TWEEN_UNIT_BP);
    for def in defs {
        let s = evaluate_tween(def, elapsed_ticks);
        out.alpha_bp = ((u64::from(out.alpha_bp).saturating_mul(u64::from(s.alpha_bp))) / u)
            .min(u) as u16;
        out.offset_px = [
            out.offset_px[0].saturating_add(s.offset_px[0]),
            out.offset_px[1].saturating_add(s.offset_px[1]),
        ];
        out.scale_bp = ((u64::from(out.scale_bp).saturating_mul(u64::from(s.scale_bp))) / u)
            .min(30_000) as u16;
        out.complete &= s.complete;
    }
    out
}

/// Applies slide offset and center-preserving scale-pop from a [`UiTweenSample`] to `rect`.
#[inline]
pub fn apply_tween_to_rect(rect: IntRect, sample: UiTweenSample) -> IntRect {
    let u = i64::from(TWEEN_UNIT_BP);
    let scale = i64::from(sample.scale_bp);
    let new_w = ((i64::from(rect.w.max(0)).saturating_mul(scale)) / u).max(0) as i32;
    let new_h = ((i64::from(rect.h.max(0)).saturating_mul(scale)) / u).max(0) as i32;
    let cx_shift = (rect.w.saturating_sub(new_w)) / 2;
    let cy_shift = (rect.h.saturating_sub(new_h)) / 2;
    IntRect::new(
        rect.x
            .saturating_add(cx_shift)
            .saturating_add(sample.offset_px[0]),
        rect.y
            .saturating_add(cy_shift)
            .saturating_add(sample.offset_px[1]),
        new_w,
        new_h,
    )
}

/// Scales `color.a` by `alpha_bp / 10_000` using integer arithmetic.
#[inline]
pub fn apply_tween_to_color(color: Rgba8, alpha_bp: u16) -> Rgba8 {
    let a = ((u32::from(color.a).saturating_mul(u32::from(alpha_bp.min(10_000))))
        / TWEEN_UNIT_BP) as u8;
    color.with_alpha(a)
}
