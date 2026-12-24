//! Deterministic integer/pixel UI layout solver and `DrawCmd` lowering (ADR-0009 §5).

use std::collections::BTreeMap;

use aetheria_perception::{
    DrawCmd, DrawLayer, DrawShape, FONT_ADVANCE, FONT_HEIGHT, RectF32, Rgba8,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bindings::UiDataContext;
use crate::rich_text::{RICH_TEXT_ICON_GAP_PX, RichTextSpan, parse_rich_text};
use crate::schema::{
    LocaleTable, UiAlignItems, UiAnchor, UiContainerKind, UiJustifyContent, UiLayer, UiScreenSpec,
    UiTextAlign, UiWidgetDef, UiWidgetKind, parse_hex_rgba8,
};
use crate::tween::{apply_tween_to_color, apply_tween_to_rect, evaluate_tweens};

const DEFAULT_FONT_SIZE_PX: u32 = 12;
const DEFAULT_PANEL_SIZE: [i32; 2] = [120, 48];
const DEFAULT_BAR_SIZE: [i32; 2] = [160, 16];
const DEFAULT_ICON_SIZE: [i32; 2] = [24, 24];
const DEFAULT_BUTTON_MIN_HEIGHT: i32 = 24;
const DEFAULT_SLOT_SIZE_PX: [u32; 2] = [24, 24];
const DEFAULT_SLOT_GAP_PX: u32 = 4;

const DEFAULT_PANEL_BG: Rgba8 = Rgba8::new(15, 23, 42, 220);
const DEFAULT_BAR_BG: Rgba8 = Rgba8::new(30, 41, 59, 255);
const DEFAULT_BAR_FG: Rgba8 = Rgba8::new(239, 68, 68, 255);
const DEFAULT_BUTTON_BG: Rgba8 = Rgba8::new(30, 41, 59, 240);
const DEFAULT_SLOT_BG: Rgba8 = Rgba8::new(30, 41, 59, 210);
const DEFAULT_BORDER_COLOR: Rgba8 = Rgba8::new(71, 85, 105, 255);
const DEFAULT_FOCUS_COLOR: Rgba8 = Rgba8::new(56, 189, 248, 255);
const DEFAULT_TEXT_COLOR: Rgba8 = Rgba8::WHITE;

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
            (a.min(total.max(0) as u32) as i32, b.min(total.max(0) as u32) as i32)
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

/// Backend-agnostic UI draw primitive consumed by Tier-1 overlays and Tier-2 MSDF/9-slice passes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum UiDrawShape {
    /// Filled rectangle / panel with optional border and 9-slice hint.
    Panel {
        /// Outer pixel bounds.
        rect: IntRect,
        /// Fill color.
        fill: Rgba8,
        /// Optional border stroke color.
        border: Option<Rgba8>,
        /// Border width in pixels.
        border_px: u32,
        /// Corner radius hint in pixels.
        corner_radius_px: u32,
        /// Optional 9-slice inset hint in pixels.
        nine_slice_px: Option<u32>,
        /// True when the owning widget currently holds focus.
        focused: bool,
    },
    /// Nine-slice panel with independent `[top, right, bottom, left]` border insets.
    NineSlice {
        /// Outer pixel bounds.
        rect: IntRect,
        /// Border slice widths `[top, right, bottom, left]` in pixels.
        border_px: [u32; 4],
        /// Precomputed `[TL, T, TR, L, C, R, BL, B, BR]` sub-rectangles.
        patches: [IntRect; 9],
        /// Optional texture/sprite asset ID.
        texture: Option<String>,
        /// True when the center patch should repeat rather than stretch.
        tile_center: bool,
        /// Center fill color.
        fill: Rgba8,
        /// Optional border / edge tint color.
        border: Option<Rgba8>,
        /// True when the owning widget currently holds focus.
        focused: bool,
    },
    /// Meter / progress bar with integer basis-point fill ratio.
    Bar {
        /// Outer bar rectangle.
        rect: IntRect,
        /// Inner filled portion computed via integer division.
        fill_rect: IntRect,
        /// Foreground fill color.
        fg: Rgba8,
        /// Background track color.
        bg: Rgba8,
        /// Optional border color.
        border: Option<Rgba8>,
        /// Border stroke width in pixels.
        border_px: u32,
        /// Normalized fill ratio in basis points (`0..=10000`).
        ratio_bp: u16,
    },
    /// Single-line localized text run.
    Text {
        /// Anchor left X pixel coordinate of text run.
        x: i32,
        /// Anchor top Y pixel coordinate of text run.
        y: i32,
        /// Clipping / widget bounds rectangle.
        bounds: IntRect,
        /// Resolved UTF-8 text.
        text: String,
        /// Requested font size in pixels.
        font_size_px: u32,
        /// Text color.
        color: Rgba8,
        /// Horizontal alignment.
        align: UiTextAlign,
        /// True when measured text overflows `bounds`.
        clipped: bool,
    },
    /// Single-line inline rich text run with colored/bold spans and icon tags.
    RichText {
        /// Anchor left X pixel coordinate of the run.
        x: i32,
        /// Anchor top Y pixel coordinate of the run.
        y: i32,
        /// Clipping / widget bounds rectangle.
        bounds: IntRect,
        /// Parsed inline spans.
        spans: Vec<RichTextSpan>,
        /// Requested font size in pixels.
        font_size_px: u32,
        /// Default text color for spans without an explicit color override.
        default_color: Rgba8,
        /// Horizontal alignment.
        align: UiTextAlign,
        /// True when measured content overflows `bounds`.
        clipped: bool,
    },
    /// Sprite / asset icon quad.
    Icon {
        /// Icon pixel bounds.
        rect: IntRect,
        /// Asset or sprite identifier.
        icon_id: String,
        /// Multiplicative tint color.
        tint: Rgba8,
    },
    /// Individual cell belonging to a `SlotGrid`.
    Slot {
        /// Slot cell pixel bounds.
        rect: IntRect,
        /// Zero-based row-major slot index.
        slot_index: u32,
        /// Optional occupant item/icon ID.
        item_id: Option<String>,
        /// Optional stack count badge.
        count: Option<u32>,
        /// Cell background color.
        bg: Rgba8,
        /// Optional cell border color.
        border: Option<Rgba8>,
        /// True when this slot cell holds focus.
        focused: bool,
    },
}

/// Ordered backend-agnostic UI draw command.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiDrawCmd {
    /// Owning widget ID.
    pub widget_id: String,
    /// Screen layer.
    pub layer: UiLayer,
    /// Fine draw order within the layer.
    pub z_index: i32,
    /// Monotonic deterministic sequence number.
    pub seq: u64,
    /// Primitive payload.
    pub shape: UiDrawShape,
}

/// Resolved layout metadata for a single widget.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiWidgetLayout {
    /// Widget ID.
    pub id: String,
    /// Widget kind.
    pub kind: UiWidgetKind,
    /// Resolved pixel rectangle.
    pub rect: IntRect,
    /// Resolved visibility after combining static flag and `bind_visible`.
    pub visible: bool,
    /// Enabled flag.
    pub enabled: bool,
    /// Effective focusability.
    pub focusable: bool,
    /// Initial tab index hint.
    pub tab_index: Option<i32>,
    /// Logical confirm action ID.
    pub action: Option<String>,
    /// Explicit directional navigation links from spec.
    pub nav: Option<crate::schema::UiNavLinks>,
    /// Resolved display text (when applicable).
    pub resolved_text: Option<String>,
    /// Font size used for text measurement.
    pub font_size_px: u32,
    /// Measured `(width, height)` of `resolved_text`.
    pub measured_text_px: (u32, u32),
    /// Whether `resolved_text` clips outside `rect`.
    pub text_clipped: bool,
    /// Grid dimensions `(columns, rows)` for `SlotGrid`.
    pub grid_dims: Option<(u32, u32)>,
    /// Fine z-index.
    pub z_index: i32,
    /// Stable declaration index.
    pub decl_order: usize,
}

/// Options passed into [`solve_layout`].
#[derive(Clone, Debug, Default)]
pub struct LayoutOptions<'a> {
    /// Active localization table (optional).
    pub locale: Option<&'a LocaleTable>,
    /// Fallback localization table (optional).
    pub fallback_locale: Option<&'a LocaleTable>,
    /// Read-only bound data context (optional).
    pub data: Option<&'a UiDataContext>,
    /// Currently focused widget ID (optional).
    pub focused_widget: Option<&'a str>,
    /// Currently focused slot index when `focused_widget` is a `SlotGrid`.
    pub focused_slot: Option<usize>,
}

/// Complete deterministic layout output for a [`UiScreenSpec`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiLayout {
    /// Screen ID.
    pub screen_id: String,
    /// Screen layer.
    pub layer: UiLayer,
    /// Viewport dimensions in pixels.
    pub viewport: IntRect,
    /// Safe-margin-inset viewport rectangle.
    pub safe_rect: IntRect,
    /// Resolved widgets keyed by widget ID (sorted deterministically).
    pub widgets: BTreeMap<String, UiWidgetLayout>,
    /// Deterministically sorted draw commands.
    pub commands: Vec<UiDrawCmd>,
}

impl UiLayout {
    /// Lowers all [`UiDrawCmd`]s into [`aetheria_perception::DrawCmd`] overlays for Tier-1/Tier-2 parity.
    pub fn to_perception_draw_cmds(&self, start_seq: u64) -> Vec<DrawCmd> {
        let mut out = Vec::with_capacity(self.commands.len().saturating_mul(2));
        let mut seq = start_seq;
        let mut next_seq = || {
            let s = seq;
            seq = seq.saturating_add(1);
            s
        };
        let layer_bias = (self.layer as i32).saturating_mul(1000);

        for cmd in &self.commands {
            let z_order = layer_bias.saturating_add(cmd.z_index);
            match &cmd.shape {
                UiDrawShape::Panel {
                    rect,
                    fill,
                    border,
                    border_px,
                    focused,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *fill,
                        },
                    });
                    if *focused {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: DEFAULT_FOCUS_COLOR,
                                width: (*border_px).max(2) as f32,
                            },
                        });
                    } else if let Some(bcolor) = border
                        && *border_px > 0
                    {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: *bcolor,
                                width: *border_px as f32,
                            },
                        });
                    }
                }
                UiDrawShape::NineSlice {
                    rect,
                    patches,
                    fill,
                    border,
                    focused,
                    ..
                } => {
                    // Draw center fill and edge/corner strips so Tier-1 renders crisp nine-slice frames.
                    let center = patches[4];
                    if center.is_non_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order,
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: center.to_rect_f32(),
                                color: *fill,
                            },
                        });
                    }
                    let frame_color = if *focused {
                        DEFAULT_FOCUS_COLOR
                    } else {
                        border.unwrap_or(fill.with_alpha(fill.a.saturating_add(24)))
                    };
                    for (idx, patch) in patches.iter().enumerate() {
                        if idx == 4 || !patch.is_non_empty() {
                            continue;
                        }
                        let is_corner = matches!(idx, 0 | 2 | 6 | 8);
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: patch.to_rect_f32(),
                                color: if is_corner {
                                    frame_color
                                } else {
                                    fill.with_alpha(frame_color.a.min(fill.a.saturating_add(16)))
                                },
                            },
                        });
                    }
                    if *focused || border.is_some() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: frame_color,
                                width: if *focused { 2.0 } else { 1.0 },
                            },
                        });
                    }
                }
                UiDrawShape::Bar {
                    rect,
                    fill_rect,
                    fg,
                    bg,
                    border,
                    border_px,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *bg,
                        },
                    });
                    if fill_rect.is_non_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::FillRect {
                                rect: fill_rect.to_rect_f32(),
                                color: *fg,
                            },
                        });
                    }
                    if let Some(bcolor) = border
                        && *border_px > 0
                    {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: *bcolor,
                                width: *border_px as f32,
                            },
                        });
                    }
                }
                UiDrawShape::Text {
                    x, y, text, color, ..
                } => {
                    if !text.is_empty() {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(3),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: *x as f32,
                                y: *y as f32,
                                text: text.clone(),
                                color: *color,
                                bg: None,
                            },
                        });
                    }
                }
                UiDrawShape::RichText {
                    x,
                    y,
                    spans,
                    font_size_px,
                    default_color,
                    ..
                } => {
                    let mut cursor_x = *x;
                    for span in spans {
                        match span {
                            RichTextSpan::Text { text, color, bold } => {
                                if text.is_empty() {
                                    continue;
                                }
                                let c = color.unwrap_or(*default_color);
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(3),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::Label {
                                        x: cursor_x as f32,
                                        y: *y as f32,
                                        text: text.clone(),
                                        color: c,
                                        bg: None,
                                    },
                                });
                                if *bold {
                                    // Deterministic +1px faux-bold pass for Tier-1 rasterizers.
                                    out.push(DrawCmd {
                                        layer: DrawLayer::Ids,
                                        z_order: z_order.saturating_add(4),
                                        entity_id: None,
                                        seq: next_seq(),
                                        shape: DrawShape::Label {
                                            x: (cursor_x.saturating_add(1)) as f32,
                                            y: *y as f32,
                                            text: text.clone(),
                                            color: c,
                                            bg: None,
                                        },
                                    });
                                }
                                let (sw, _) = measure_text_px_scaled(text, *font_size_px);
                                cursor_x = cursor_x.saturating_add(sw as i32);
                                if *bold {
                                    cursor_x = cursor_x.saturating_add(1);
                                }
                            }
                            RichTextSpan::Icon { icon_id, tint } => {
                                let icon_sz = (*font_size_px).max(1) as i32;
                                let icon_rect = IntRect::new(cursor_x, *y, icon_sz, icon_sz);
                                let c = tint.unwrap_or(*default_color);
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(3),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::FillRect {
                                        rect: icon_rect.to_rect_f32(),
                                        color: c.with_alpha(96),
                                    },
                                });
                                out.push(DrawCmd {
                                    layer: DrawLayer::Ids,
                                    z_order: z_order.saturating_add(4),
                                    entity_id: None,
                                    seq: next_seq(),
                                    shape: DrawShape::StrokeRect {
                                        rect: icon_rect.to_rect_f32(),
                                        color: c,
                                        width: 1.0,
                                    },
                                });
                                if !icon_id.is_empty() {
                                    let glyph: String = icon_id.chars().take(1).collect();
                                    out.push(DrawCmd {
                                        layer: DrawLayer::Ids,
                                        z_order: z_order.saturating_add(5),
                                        entity_id: None,
                                        seq: next_seq(),
                                        shape: DrawShape::Label {
                                            x: (icon_rect.x.saturating_add(1)) as f32,
                                            y: (icon_rect.y.saturating_add(1)) as f32,
                                            text: glyph,
                                            color: Rgba8::WHITE,
                                            bg: None,
                                        },
                                    });
                                }
                                cursor_x = cursor_x
                                    .saturating_add(icon_sz)
                                    .saturating_add(RICH_TEXT_ICON_GAP_PX as i32);
                            }
                        }
                    }
                }
                UiDrawShape::Icon {
                    rect,
                    icon_id,
                    tint,
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: tint.with_alpha(96),
                        },
                    });
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order: z_order.saturating_add(1),
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::StrokeRect {
                            rect: rect.to_rect_f32(),
                            color: *tint,
                            width: 1.0,
                        },
                    });
                    if !icon_id.is_empty() {
                        let glyph: String = icon_id.chars().take(2).collect();
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: (rect.x + 2) as f32,
                                y: (rect.y + 2) as f32,
                                text: glyph,
                                color: Rgba8::WHITE,
                                bg: None,
                            },
                        });
                    }
                }
                UiDrawShape::Slot {
                    rect,
                    item_id,
                    count,
                    bg,
                    border,
                    focused,
                    ..
                } => {
                    out.push(DrawCmd {
                        layer: DrawLayer::Ids,
                        z_order,
                        entity_id: None,
                        seq: next_seq(),
                        shape: DrawShape::FillRect {
                            rect: rect.to_rect_f32(),
                            color: *bg,
                        },
                    });
                    let stroke_color = if *focused {
                        Some(DEFAULT_FOCUS_COLOR)
                    } else {
                        *border
                    };
                    if let Some(sc) = stroke_color {
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(1),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::StrokeRect {
                                rect: rect.to_rect_f32(),
                                color: sc,
                                width: if *focused { 2.0 } else { 1.0 },
                            },
                        });
                    }
                    if let Some(id) = item_id {
                        let badge = match count {
                            Some(c) if *c > 1 => format!("{c}"),
                            _ => id.chars().take(2).collect(),
                        };
                        out.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: z_order.saturating_add(2),
                            entity_id: None,
                            seq: next_seq(),
                            shape: DrawShape::Label {
                                x: (rect.x + 2) as f32,
                                y: (rect.y + 2) as f32,
                                text: badge,
                                color: Rgba8::WHITE,
                                bg: None,
                            },
                        });
                    }
                }
            }
        }
        out
    }
}

fn anchor_position(
    parent: IntRect,
    size: [i32; 2],
    anchor: UiAnchor,
    offset: [i32; 2],
) -> (i32, i32) {
    let [ww, wh] = size;
    let [ox, oy] = offset;
    let x = match anchor {
        UiAnchor::TopLeft | UiAnchor::CenterLeft | UiAnchor::BottomLeft => parent.x,
        UiAnchor::TopCenter | UiAnchor::Center | UiAnchor::BottomCenter => {
            parent.x.saturating_add(parent.w.saturating_sub(ww) / 2)
        }
        UiAnchor::TopRight | UiAnchor::CenterRight | UiAnchor::BottomRight => {
            parent.x.saturating_add(parent.w.saturating_sub(ww))
        }
    };
    let y = match anchor {
        UiAnchor::TopLeft | UiAnchor::TopCenter | UiAnchor::TopRight => parent.y,
        UiAnchor::CenterLeft | UiAnchor::Center | UiAnchor::CenterRight => {
            parent.y.saturating_add(parent.h.saturating_sub(wh) / 2)
        }
        UiAnchor::BottomLeft | UiAnchor::BottomCenter | UiAnchor::BottomRight => {
            parent.y.saturating_add(parent.h.saturating_sub(wh))
        }
    };
    (x.saturating_add(ox), y.saturating_add(oy))
}

fn resolve_widget_text(widget: &UiWidgetDef, opts: &LayoutOptions<'_>) -> Option<String> {
    if let Some(bind_path) = &widget.bind_text
        && let Some(data) = opts.data
        && let Some(val) = data.get_text(bind_path)
    {
        return Some(val);
    }
    let key = match widget.kind {
        UiWidgetKind::Label | UiWidgetKind::Button => {
            widget.text_key.as_deref().or(widget.label_key.as_deref())
        }
        _ => widget.label_key.as_deref().or(widget.text_key.as_deref()),
    };
    if let Some(k) = key {
        if let Some(locale) = opts.locale {
            return Some(locale.resolve(k, opts.fallback_locale).0);
        }
        if let Some(fb) = opts.fallback_locale {
            return Some(fb.resolve(k, None).0);
        }
        return Some(widget.text.clone().unwrap_or_else(|| k.to_string()));
    }
    widget.text.clone()
}

fn measure_widget_text(widget: &UiWidgetDef, text: &str, font_size_px: u32) -> (u32, u32) {
    if widget.rich_text {
        parse_rich_text(text).measure_px(font_size_px)
    } else {
        measure_text_px_scaled(text, font_size_px)
    }
}

fn infer_widget_size(
    widget: &UiWidgetDef,
    resolved_text: Option<&str>,
    font_size_px: u32,
) -> [i32; 2] {
    if let Some(size) = widget.size {
        return size;
    }
    match widget.kind {
        UiWidgetKind::Panel => DEFAULT_PANEL_SIZE,
        UiWidgetKind::Bar => DEFAULT_BAR_SIZE,
        UiWidgetKind::Icon => DEFAULT_ICON_SIZE,
        UiWidgetKind::Label => {
            let (tw, th) = resolved_text
                .map(|t| measure_widget_text(widget, t, font_size_px))
                .unwrap_or((0, font_size_px));
            let [pt, pr, pb, pl] = widget.effective_padding_sides();
            [
                (tw as i32).saturating_add(pl).saturating_add(pr),
                (th as i32).saturating_add(pt).saturating_add(pb),
            ]
        }
        UiWidgetKind::Button => {
            let (tw, th) = resolved_text
                .map(|t| measure_widget_text(widget, t, font_size_px))
                .unwrap_or((48, font_size_px));
            let pad_x = widget.padding_px.max(8).saturating_mul(2);
            let pad_y = widget.padding_px.max(4).saturating_mul(2);
            [
                (tw as i32).saturating_add(pad_x).max(64),
                (th as i32)
                    .saturating_add(pad_y)
                    .max(DEFAULT_BUTTON_MIN_HEIGHT),
            ]
        }
        UiWidgetKind::SlotGrid => {
            let cols = widget.columns.unwrap_or(1).max(1);
            let rows = widget.rows.unwrap_or(1).max(1);
            let [sw, sh] = widget.slot_size_px.unwrap_or(DEFAULT_SLOT_SIZE_PX);
            let gap = widget.slot_gap_px.unwrap_or(DEFAULT_SLOT_GAP_PX);
            let pad = widget.padding_px.max(0).saturating_mul(2);
            let w = cols
                .saturating_mul(sw)
                .saturating_add(cols.saturating_sub(1).saturating_mul(gap))
                as i32;
            let h = rows
                .saturating_mul(sh)
                .saturating_add(rows.saturating_sub(1).saturating_mul(gap))
                as i32;
            [w.saturating_add(pad), h.saturating_add(pad)]
        }
    }
}

fn color_or(hex: Option<&str>, default: Rgba8) -> Rgba8 {
    hex.and_then(|s| parse_hex_rgba8(s).ok()).unwrap_or(default)
}

fn aligned_text_pos(
    rect: IntRect,
    padding_px: i32,
    tw: u32,
    th: u32,
    align: UiTextAlign,
) -> (i32, i32) {
    let inner = rect.inset(padding_px.max(0));
    let x = match align {
        UiTextAlign::Left => inner.x,
        UiTextAlign::Center => inner
            .x
            .saturating_add(inner.w.saturating_sub(tw as i32) / 2),
        UiTextAlign::Right => inner.right().saturating_sub(tw as i32),
    };
    let y = inner
        .y
        .saturating_add(inner.h.saturating_sub(th as i32) / 2);
    (x, y)
}

fn compute_ratio_bp(widget: &UiWidgetDef, data: Option<&UiDataContext>) -> u16 {
    let (Some(data), Some(val_path)) = (data, widget.bind_value.as_deref()) else {
        return 10_000;
    };
    let val = data.get_i64(val_path).unwrap_or(0).max(0) as u128;
    let max = widget
        .bind_max
        .as_deref()
        .and_then(|p| data.get_i64(p))
        .unwrap_or(10_000)
        .max(0) as u128;
    if max == 0 {
        return 0;
    }
    ((val.saturating_mul(10_000)) / max).min(10_000) as u16
}

fn compute_visibility(
    widget: &UiWidgetDef,
    parent_visible: bool,
    data: Option<&UiDataContext>,
) -> bool {
    if !parent_visible || !widget.visible {
        return false;
    }
    if let (Some(data), Some(path)) = (data, widget.bind_visible.as_deref())
        && let Some(vis) = data.get_bool(path)
    {
        return vis;
    }
    true
}

fn apply_flex_or_grid_layout(
    spec: &UiScreenSpec,
    defs_by_id: &BTreeMap<&str, (usize, &UiWidgetDef)>,
    resolved_rects: &mut BTreeMap<String, IntRect>,
    widgets_out: &mut BTreeMap<String, UiWidgetLayout>,
) {
    // Collect direct children per container in deterministic `(decl_order, id)` order.
    let mut children_by_parent: BTreeMap<&str, Vec<(usize, &UiWidgetDef)>> = BTreeMap::new();
    for (idx, w) in spec.widget.iter().enumerate() {
        if let Some(pid) = w.parent.as_deref()
            && let Some((_, pdef)) = defs_by_id.get(pid)
            && matches!(
                pdef.container,
                Some(
                    UiContainerKind::FlexRow | UiContainerKind::FlexColumn | UiContainerKind::Grid
                )
            )
        {
            children_by_parent
                .entry(pid)
                .or_default()
                .push((idx, w));
        }
    }
    if children_by_parent.is_empty() {
        return;
    }

    // Solve containers top-down by ancestor depth so nested Flex/Grid containers compose cleanly.
    let max_d = spec.widget.len().saturating_add(1);
    let mut ordered_parents: Vec<(usize, &str)> = children_by_parent
        .keys()
        .map(|&pid| {
            let mut cur = pid;
            let mut depth = 0usize;
            while depth < max_d {
                let Some(&(_, def)) = defs_by_id.get(cur) else {
                    break;
                };
                let Some(next_pid) = def.parent.as_deref() else {
                    break;
                };
                cur = next_pid;
                depth += 1;
            }
            (depth, pid)
        })
        .collect();
    ordered_parents.sort();

    for (_, pid) in ordered_parents {
        let Some(&(_, pdef)) = defs_by_id.get(pid) else {
            continue;
        };
        let Some(outer) = resolved_rects.get(pid).copied() else {
            continue;
        };
        let inner = outer.inset_sides(pdef.effective_padding_sides());
        let mode = pdef.container.unwrap_or(UiContainerKind::Anchor);
        let justify = pdef.justify.unwrap_or(UiJustifyContent::Start);
        let align = pdef.align.unwrap_or(UiAlignItems::Start);

        let mut visible_children: Vec<(usize, &UiWidgetDef)> = children_by_parent
            .get(pid)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, cw)| {
                widgets_out
                    .get(&cw.id)
                    .is_some_and(|wl| wl.visible)
            })
            .collect();
        visible_children.sort_by_key(|(idx, cw)| (*idx, cw.id.as_str()));

        let count = visible_children.len();
        if count == 0 {
            continue;
        }

        match mode {
            UiContainerKind::FlexRow | UiContainerKind::FlexColumn => {
                let is_row = mode == UiContainerKind::FlexRow;
                let base_gap = pdef.gap_px.max(0);
                let main_avail = if is_row { inner.w } else { inner.h }.max(0);
                let cross_avail = if is_row { inner.h } else { inner.w }.max(0);

                let mut base_sizes: Vec<(i32, i32)> = visible_children
                    .iter()
                    .map(|(_, cw)| {
                        let r = resolved_rects.get(&cw.id).copied().unwrap_or_default();
                        if is_row { (r.w, r.h) } else { (r.h, r.w) }
                    })
                    .collect();

                let total_gap = base_gap.saturating_mul((count.saturating_sub(1)) as i32);
                let total_base: i32 = base_sizes.iter().map(|(m, _)| (*m).max(0)).sum();
                let mut free_space = main_avail
                    .saturating_sub(total_base)
                    .saturating_sub(total_gap);

                // Distribute remaining main-axis space across children with flex_grow > 0.
                let total_grow: u64 = visible_children
                    .iter()
                    .map(|(_, cw)| u64::from(cw.flex_grow))
                    .sum();
                if free_space > 0 && total_grow > 0 {
                    let mut distributed = 0i32;
                    let mut grow_indices: Vec<usize> = visible_children
                        .iter()
                        .enumerate()
                        .filter(|(_, (_, cw))| cw.flex_grow > 0)
                        .map(|(i, _)| i)
                        .collect();
                    for &i in &grow_indices {
                        let weight = u64::from(visible_children[i].1.flex_grow);
                        let share =
                            ((u64::from(free_space as u32).saturating_mul(weight)) / total_grow)
                                as i32;
                        base_sizes[i].0 = base_sizes[i].0.saturating_add(share);
                        distributed = distributed.saturating_add(share);
                    }
                    let mut rem = free_space.saturating_sub(distributed);
                    grow_indices.sort_unstable();
                    for &i in &grow_indices {
                        if rem <= 0 {
                            break;
                        }
                        base_sizes[i].0 = base_sizes[i].0.saturating_add(1);
                        rem -= 1;
                    }
                    free_space = 0;
                }

                let (mut main_cursor, step_gap, extra_rem) = if free_space > 0 {
                    match justify {
                        UiJustifyContent::Start => (0, base_gap, 0),
                        UiJustifyContent::Center => (free_space / 2, base_gap, 0),
                        UiJustifyContent::End => (free_space, base_gap, 0),
                        UiJustifyContent::SpaceBetween if count > 1 => {
                            let slots = (count - 1) as i32;
                            (0, base_gap.saturating_add(free_space / slots), free_space % slots)
                        }
                        UiJustifyContent::SpaceBetween => (0, base_gap, 0),
                        UiJustifyContent::SpaceAround => {
                            let slot = free_space / (count as i32);
                            let rem = free_space % (count as i32);
                            (slot / 2, base_gap.saturating_add(slot), rem)
                        }
                    }
                } else {
                    (0, base_gap, 0)
                };

                let mut rem_left = extra_rem;
                for (idx, (_, cw)) in visible_children.iter().enumerate() {
                    let (mut main_sz, mut cross_sz) = base_sizes[idx];
                    main_sz = main_sz.max(0);
                    cross_sz = match align {
                        UiAlignItems::Stretch => cross_avail,
                        _ => cross_sz.max(0),
                    };
                    let cross_off = match align {
                        UiAlignItems::Start | UiAlignItems::Stretch => 0,
                        UiAlignItems::Center => cross_avail.saturating_sub(cross_sz) / 2,
                        UiAlignItems::End => cross_avail.saturating_sub(cross_sz),
                    };
                    let new_rect = if is_row {
                        IntRect::new(
                            inner.x.saturating_add(main_cursor).saturating_add(cw.offset[0]),
                            inner.y.saturating_add(cross_off).saturating_add(cw.offset[1]),
                            main_sz,
                            cross_sz,
                        )
                    } else {
                        IntRect::new(
                            inner.x.saturating_add(cross_off).saturating_add(cw.offset[0]),
                            inner.y.saturating_add(main_cursor).saturating_add(cw.offset[1]),
                            cross_sz,
                            main_sz,
                        )
                    };
                    resolved_rects.insert(cw.id.clone(), new_rect);
                    if let Some(wl) = widgets_out.get_mut(&cw.id) {
                        wl.rect = new_rect;
                        update_text_clipped(cw, wl);
                    }
                    let bonus = if rem_left > 0 {
                        rem_left -= 1;
                        1
                    } else {
                        0
                    };
                    main_cursor = main_cursor
                        .saturating_add(main_sz)
                        .saturating_add(step_gap)
                        .saturating_add(bonus);
                }
            }
            UiContainerKind::Grid => {
                let cols = pdef
                    .grid_columns
                    .or(pdef.columns)
                    .unwrap_or(count as u32)
                    .max(1) as usize;
                let rows = pdef
                    .grid_rows
                    .or(pdef.rows)
                    .map(|r| r.max(1) as usize)
                    .unwrap_or_else(|| count.div_ceil(cols))
                    .max(1);
                let [col_gap, row_gap] = pdef
                    .grid_gap_px
                    .map(|[cg, rg]| [cg.max(0), rg.max(0)])
                    .unwrap_or([pdef.gap_px.max(0), pdef.gap_px.max(0)]);

                let total_col_gap = col_gap.saturating_mul((cols.saturating_sub(1)) as i32);
                let total_row_gap = row_gap.saturating_mul((rows.saturating_sub(1)) as i32);
                let avail_w = inner.w.saturating_sub(total_col_gap).max(0);
                let avail_h = inner.h.saturating_sub(total_row_gap).max(0);
                let base_cw = avail_w / (cols as i32);
                let rem_cw = avail_w % (cols as i32);
                let base_ch = avail_h / (rows as i32);
                let rem_ch = avail_h % (rows as i32);

                let mut col_x = vec![inner.x; cols];
                let mut col_w = vec![base_cw; cols];
                let mut cx = inner.x;
                for c in 0..cols {
                    let w = base_cw.saturating_add(i32::from((c as i32) < rem_cw));
                    col_x[c] = cx;
                    col_w[c] = w;
                    cx = cx.saturating_add(w).saturating_add(col_gap);
                }

                let mut row_y = vec![inner.y; rows];
                let mut row_h = vec![base_ch; rows];
                let mut ry = inner.y;
                for r in 0..rows {
                    let h = base_ch.saturating_add(i32::from((r as i32) < rem_ch));
                    row_y[r] = ry;
                    row_h[r] = h;
                    ry = ry.saturating_add(h).saturating_add(row_gap);
                }

                for (idx, (_, cw)) in visible_children.iter().enumerate() {
                    let r = idx / cols;
                    let c = idx % cols;
                    if r >= rows {
                        break;
                    }
                    let cell = IntRect::new(col_x[c], row_y[r], col_w[c], row_h[r]);
                    let old_rect = resolved_rects.get(&cw.id).copied().unwrap_or_default();
                    let w = if cw.size.is_some() {
                        old_rect.w.max(0)
                    } else if align == UiAlignItems::Stretch {
                        cell.w
                    } else {
                        old_rect.w.max(0).min(cell.w)
                    };
                    let h = if align == UiAlignItems::Stretch {
                        cell.h
                    } else {
                        old_rect.h.max(0).min(cell.h)
                    };
                    let ox = match justify {
                        UiJustifyContent::Start | UiJustifyContent::SpaceBetween => 0,
                        UiJustifyContent::Center | UiJustifyContent::SpaceAround => {
                            cell.w.saturating_sub(w) / 2
                        }
                        UiJustifyContent::End => cell.w.saturating_sub(w),
                    };
                    let oy = match align {
                        UiAlignItems::Start | UiAlignItems::Stretch => 0,
                        UiAlignItems::Center => cell.h.saturating_sub(h) / 2,
                        UiAlignItems::End => cell.h.saturating_sub(h),
                    };
                    let new_rect = IntRect::new(
                        cell.x.saturating_add(ox).saturating_add(cw.offset[0]),
                        cell.y.saturating_add(oy).saturating_add(cw.offset[1]),
                        w,
                        h,
                    );
                    resolved_rects.insert(cw.id.clone(), new_rect);
                    if let Some(wl) = widgets_out.get_mut(&cw.id) {
                        wl.rect = new_rect;
                        update_text_clipped(cw, wl);
                    }
                }
            }
            _ => {}
        }
    }
}

fn update_text_clipped(widget: &UiWidgetDef, wl: &mut UiWidgetLayout) {
    let text_avail = match widget.kind {
        UiWidgetKind::Label | UiWidgetKind::Button => wl.rect.inset_sides(widget.effective_padding_sides()),
        _ => wl.rect,
    };
    wl.text_clipped = wl.resolved_text.is_some()
        && (wl.measured_text_px.0 as i32 > text_avail.w
            || (widget.kind != UiWidgetKind::Bar
                && wl.measured_text_px.1 as i32 > text_avail.h));
}

fn apply_tween_to_shape(shape: &mut UiDrawShape, rect_sample: crate::tween::UiTweenSample) {
    let alpha = rect_sample.alpha_bp;
    match shape {
        UiDrawShape::Panel {
            rect, fill, border, ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *fill = apply_tween_to_color(*fill, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::NineSlice {
            rect,
            border_px,
            patches,
            fill,
            border,
            ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *patches = compute_nine_slice_patches(*rect, *border_px);
            *fill = apply_tween_to_color(*fill, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::Bar {
            rect,
            fill_rect,
            fg,
            bg,
            border,
            ratio_bp,
            ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            let inner_w = rect.w.max(0) as u64;
            let fill_w = ((inner_w.saturating_mul(u64::from(*ratio_bp))) / 10_000) as i32;
            *fill_rect = IntRect::new(rect.x, rect.y, fill_w, rect.h);
            *fg = apply_tween_to_color(*fg, alpha);
            *bg = apply_tween_to_color(*bg, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
        UiDrawShape::Text {
            x,
            y,
            bounds,
            color,
            ..
        } => {
            *x = x.saturating_add(rect_sample.offset_px[0]);
            *y = y.saturating_add(rect_sample.offset_px[1]);
            *bounds = apply_tween_to_rect(*bounds, rect_sample);
            *color = apply_tween_to_color(*color, alpha);
        }
        UiDrawShape::RichText {
            x,
            y,
            bounds,
            spans,
            default_color,
            ..
        } => {
            *x = x.saturating_add(rect_sample.offset_px[0]);
            *y = y.saturating_add(rect_sample.offset_px[1]);
            *bounds = apply_tween_to_rect(*bounds, rect_sample);
            *default_color = apply_tween_to_color(*default_color, alpha);
            for span in spans {
                match span {
                    RichTextSpan::Text {
                        color: Some(c), ..
                    } => *c = apply_tween_to_color(*c, alpha),
                    RichTextSpan::Icon {
                        tint: Some(c), ..
                    } => *c = apply_tween_to_color(*c, alpha),
                    _ => {}
                }
            }
        }
        UiDrawShape::Icon { rect, tint, .. } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *tint = apply_tween_to_color(*tint, alpha);
        }
        UiDrawShape::Slot {
            rect, bg, border, ..
        } => {
            *rect = apply_tween_to_rect(*rect, rect_sample);
            *bg = apply_tween_to_color(*bg, alpha);
            if let Some(b) = border {
                *b = apply_tween_to_color(*b, alpha);
            }
        }
    }
}

/// Deterministically solves widget rectangles and emits backend-agnostic [`UiDrawCmd`]s.
pub fn solve_layout(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
) -> UiLayout {
    solve_layout_inner(spec, viewport_w, viewport_h, opts, None)
}

/// Deterministically solves widget rectangles and applies tick-based `tweens` evaluated at
/// `elapsed_ticks` past screen open.
pub fn solve_layout_at_tick(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
    elapsed_ticks: u64,
) -> UiLayout {
    solve_layout_inner(spec, viewport_w, viewport_h, opts, Some(elapsed_ticks))
}

fn solve_layout_inner(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
    elapsed_ticks: Option<u64>,
) -> UiLayout {
    let viewport = IntRect::new(0, 0, viewport_w as i32, viewport_h as i32);
    let safe_rect = viewport.inset(spec.screen.safe_margin_px.max(0));

    let mut defs_by_id: BTreeMap<&str, (usize, &UiWidgetDef)> = BTreeMap::new();
    for (idx, w) in spec.widget.iter().enumerate() {
        defs_by_id.entry(w.id.as_str()).or_insert((idx, w));
    }

    // Track row/column sequential flow cursor per parent container.
    let mut flow_cursors: BTreeMap<&str, (i32, i32)> = BTreeMap::new();
    let mut resolved_rects: BTreeMap<String, IntRect> = BTreeMap::new();
    let mut resolved_vis: BTreeMap<String, bool> = BTreeMap::new();
    let mut widgets_out: BTreeMap<String, UiWidgetLayout> = BTreeMap::new();

    // First resolve root widgets, then nested children in passes to guarantee parent-before-child
    // regardless of declaration order (bounded by widget count to guard against cycles).
    let mut pending: Vec<(usize, &UiWidgetDef)> = spec.widget.iter().enumerate().collect();
    let max_passes = pending.len().saturating_add(1);
    for _pass in 0..max_passes {
        if pending.is_empty() {
            break;
        }
        let mut next_pending = Vec::new();
        let mut progressed = false;

        for (decl_order, widget) in pending {
            let parent_ready = match widget.parent.as_deref() {
                None => true,
                Some(pid) => resolved_rects.contains_key(pid) || !defs_by_id.contains_key(pid),
            };
            if !parent_ready && _pass + 1 < max_passes {
                next_pending.push((decl_order, widget));
                continue;
            }
            progressed = true;

            let font_size_px = widget.font_size_px.unwrap_or(DEFAULT_FONT_SIZE_PX).max(1);
            let resolved_text = resolve_widget_text(widget, &opts);
            let size = infer_widget_size(widget, resolved_text.as_deref(), font_size_px);

            let (parent_rect, parent_container, parent_gap, parent_vis, parent_key) =
                match widget.parent.as_deref().and_then(|pid| {
                    let pr = resolved_rects.get(pid)?;
                    let (_, pdef) = defs_by_id.get(pid)?;
                    let pv = resolved_vis.get(pid).copied().unwrap_or(true);
                    Some((
                        pr.inset_sides(pdef.effective_padding_sides()),
                        pdef.container.unwrap_or(UiContainerKind::Anchor),
                        pdef.gap_px.max(0),
                        pv,
                        pdef.id.as_str(),
                    ))
                }) {
                    Some(tuple) => tuple,
                    None => (viewport, UiContainerKind::Anchor, 0, true, ""),
                };

            let (x, y) = if !parent_key.is_empty()
                && matches!(
                    parent_container,
                    UiContainerKind::Row | UiContainerKind::Column
                ) {
                let cursor = flow_cursors
                    .entry(parent_key)
                    .or_insert((parent_rect.x, parent_rect.y));
                let pos = (
                    cursor.0.saturating_add(widget.offset[0]),
                    cursor.1.saturating_add(widget.offset[1]),
                );
                match parent_container {
                    UiContainerKind::Row => {
                        cursor.0 = cursor.0.saturating_add(size[0]).saturating_add(parent_gap);
                    }
                    UiContainerKind::Column => {
                        cursor.1 = cursor.1.saturating_add(size[1]).saturating_add(parent_gap);
                    }
                    _ => {}
                }
                pos
            } else {
                anchor_position(parent_rect, size, widget.anchor, widget.offset)
            };

            let rect = IntRect::new(x, y, size[0], size[1]);
            let visible = compute_visibility(widget, parent_vis, opts.data);
            let measured_text_px = resolved_text
                .as_deref()
                .map(|t| measure_widget_text(widget, t, font_size_px))
                .unwrap_or((0, 0));
            let text_avail = match widget.kind {
                UiWidgetKind::Label | UiWidgetKind::Button => {
                    rect.inset_sides(widget.effective_padding_sides())
                }
                _ => rect,
            };
            let text_clipped = resolved_text.is_some()
                && (measured_text_px.0 as i32 > text_avail.w
                    || (widget.kind != UiWidgetKind::Bar
                        && measured_text_px.1 as i32 > text_avail.h));

            let grid_dims = if widget.kind == UiWidgetKind::SlotGrid {
                Some((
                    widget.columns.unwrap_or(1).max(1),
                    widget.rows.unwrap_or(1).max(1),
                ))
            } else {
                None
            };

            resolved_rects.insert(widget.id.clone(), rect);
            resolved_vis.insert(widget.id.clone(), visible);
            widgets_out.insert(
                widget.id.clone(),
                UiWidgetLayout {
                    id: widget.id.clone(),
                    kind: widget.kind,
                    rect,
                    visible,
                    enabled: widget.enabled,
                    focusable: widget.is_focusable(),
                    tab_index: widget.tab_index,
                    action: widget.action.clone(),
                    nav: widget.nav.clone(),
                    resolved_text,
                    font_size_px,
                    measured_text_px,
                    text_clipped,
                    grid_dims,
                    z_index: widget.z_index,
                    decl_order,
                },
            );
        }

        pending = next_pending;
        if !progressed {
            // Cyclic parent reference: remaining items are placed on the next final pass.
            continue;
        }
    }

    // Two-phase layout refinement for FlexRow, FlexColumn, and Grid containers.
    apply_flex_or_grid_layout(spec, &defs_by_id, &mut resolved_rects, &mut widgets_out);

    // Emit commands in deterministic `(z_index, decl_order)` order.
    let mut emit_order: Vec<&UiWidgetDef> = spec.widget.iter().collect();
    let decl_map: BTreeMap<&str, usize> = widgets_out
        .values()
        .map(|w| (w.id.as_str(), w.decl_order))
        .collect();
    emit_order.sort_by_key(|w| {
        (
            w.z_index,
            decl_map.get(w.id.as_str()).copied().unwrap_or(usize::MAX),
            w.id.as_str(),
        )
    });

    let mut commands = Vec::new();
    let mut seq: u64 = 0;
    let mut tween_rect_updates: Vec<(String, IntRect)> = Vec::new();
    let mut push_cmd = |widget: &UiWidgetDef, mut shape: UiDrawShape| {
        if let Some(ticks) = elapsed_ticks
            && !widget.tweens.is_empty()
        {
            let sample = evaluate_tweens(&widget.tweens, ticks);
            apply_tween_to_shape(&mut shape, sample);
        }
        commands.push(UiDrawCmd {
            widget_id: widget.id.clone(),
            layer: spec.screen.layer,
            z_index: widget.z_index,
            seq,
            shape,
        });
        seq = seq.saturating_add(1);
    };

    for widget in emit_order {
        let Some(layout) = widgets_out.get(&widget.id) else {
            continue;
        };
        if !layout.visible {
            continue;
        }
        let is_focused = opts.focused_widget == Some(widget.id.as_str());
        let rect = layout.rect;
        if let Some(ticks) = elapsed_ticks
            && !widget.tweens.is_empty()
        {
            let sample = evaluate_tweens(&widget.tweens, ticks);
            tween_rect_updates.push((widget.id.clone(), apply_tween_to_rect(rect, sample)));
        }

        match widget.kind {
            UiWidgetKind::Panel => {
                let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_PANEL_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(if widget.border_px > 0 {
                        Some(DEFAULT_BORDER_COLOR)
                    } else {
                        None
                    });
                if let Some(ns) = &widget.nine_slice {
                    push_cmd(
                        widget,
                        UiDrawShape::NineSlice {
                            rect,
                            border_px: ns.border_px,
                            patches: compute_nine_slice_patches(rect, ns.border_px),
                            texture: ns.texture.clone(),
                            tile_center: ns.tile_center,
                            fill,
                            border,
                            focused: is_focused,
                        },
                    );
                } else {
                    push_cmd(
                        widget,
                        UiDrawShape::Panel {
                            rect,
                            fill,
                            border,
                            border_px: widget.border_px,
                            corner_radius_px: widget.corner_radius_px,
                            nine_slice_px: widget.nine_slice_px,
                            focused: is_focused,
                        },
                    );
                }
                if let Some(text) = &layout.resolved_text {
                    let (tx, ty) = aligned_text_pos(
                        rect,
                        widget.padding_px.max(4),
                        layout.measured_text_px.0,
                        layout.measured_text_px.1,
                        widget.text_align,
                    );
                    let default_color = color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR);
                    if widget.rich_text {
                        push_cmd(
                            widget,
                            UiDrawShape::RichText {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                spans: parse_rich_text(text).spans,
                                font_size_px: layout.font_size_px,
                                default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    } else {
                        push_cmd(
                            widget,
                            UiDrawShape::Text {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                text: text.clone(),
                                font_size_px: layout.font_size_px,
                                color: default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    }
                }
            }
            UiWidgetKind::Label => {
                if let Some(text) = &layout.resolved_text {
                    let (tx, ty) = aligned_text_pos(
                        rect,
                        widget.padding_px,
                        layout.measured_text_px.0,
                        layout.measured_text_px.1,
                        widget.text_align,
                    );
                    let default_color = color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR);
                    if widget.rich_text {
                        push_cmd(
                            widget,
                            UiDrawShape::RichText {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                spans: parse_rich_text(text).spans,
                                font_size_px: layout.font_size_px,
                                default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    } else {
                        push_cmd(
                            widget,
                            UiDrawShape::Text {
                                x: tx,
                                y: ty,
                                bounds: rect,
                                text: text.clone(),
                                font_size_px: layout.font_size_px,
                                color: default_color,
                                align: widget.text_align,
                                clipped: layout.text_clipped,
                            },
                        );
                    }
                }
            }
            UiWidgetKind::Bar => {
                let ratio_bp = compute_ratio_bp(widget, opts.data);
                let inner_w = rect.w.max(0) as u64;
                let fill_w = ((inner_w.saturating_mul(u64::from(ratio_bp))) / 10_000) as i32;
                let fill_rect = IntRect::new(rect.x, rect.y, fill_w, rect.h);
                let fg = color_or(widget.fg_hex.as_deref(), DEFAULT_BAR_FG);
                let bg = color_or(widget.bg_hex.as_deref(), DEFAULT_BAR_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(if widget.border_px > 0 {
                        Some(DEFAULT_BORDER_COLOR)
                    } else {
                        None
                    });
                push_cmd(
                    widget,
                    UiDrawShape::Bar {
                        rect,
                        fill_rect,
                        fg,
                        bg,
                        border,
                        border_px: widget.border_px,
                        ratio_bp,
                    },
                );
                if let Some(text) = &layout.resolved_text {
                    let (tx, ty) = aligned_text_pos(
                        rect,
                        2,
                        layout.measured_text_px.0,
                        layout.measured_text_px.1,
                        widget.text_align,
                    );
                    push_cmd(
                        widget,
                        UiDrawShape::Text {
                            x: tx,
                            y: ty,
                            bounds: rect,
                            text: text.clone(),
                            font_size_px: layout.font_size_px,
                            color: DEFAULT_TEXT_COLOR,
                            align: widget.text_align,
                            clipped: layout.text_clipped,
                        },
                    );
                }
            }
            UiWidgetKind::Icon => {
                let icon_id = widget.icon.clone().unwrap_or_default();
                let tint = color_or(widget.fg_hex.as_deref(), Rgba8::WHITE);
                push_cmd(
                    widget,
                    UiDrawShape::Icon {
                        rect,
                        icon_id,
                        tint,
                    },
                );
            }
            UiWidgetKind::Button => {
                let fill = color_or(widget.bg_hex.as_deref(), DEFAULT_BUTTON_BG);
                let border = if is_focused {
                    Some(color_or(widget.focus_hex.as_deref(), DEFAULT_FOCUS_COLOR))
                } else {
                    widget
                        .border_hex
                        .as_deref()
                        .and_then(|s| parse_hex_rgba8(s).ok())
                        .or(Some(DEFAULT_BORDER_COLOR))
                };
                push_cmd(
                    widget,
                    UiDrawShape::Panel {
                        rect,
                        fill,
                        border,
                        border_px: widget.border_px.max(1),
                        corner_radius_px: widget.corner_radius_px,
                        nine_slice_px: widget.nine_slice_px,
                        focused: is_focused,
                    },
                );
                if let Some(text) = &layout.resolved_text {
                    let (tx, ty) = aligned_text_pos(
                        rect,
                        widget.padding_px,
                        layout.measured_text_px.0,
                        layout.measured_text_px.1,
                        UiTextAlign::Center,
                    );
                    push_cmd(
                        widget,
                        UiDrawShape::Text {
                            x: tx,
                            y: ty,
                            bounds: rect,
                            text: text.clone(),
                            font_size_px: layout.font_size_px,
                            color: color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
                            align: UiTextAlign::Center,
                            clipped: layout.text_clipped,
                        },
                    );
                }
            }
            UiWidgetKind::SlotGrid => {
                let (cols, rows) = layout.grid_dims.unwrap_or((1, 1));
                let [sw, sh] = widget.slot_size_px.unwrap_or(DEFAULT_SLOT_SIZE_PX);
                let gap = widget.slot_gap_px.unwrap_or(DEFAULT_SLOT_GAP_PX) as i32;
                let pad = widget.padding_px.max(0);
                let bg = color_or(widget.bg_hex.as_deref(), DEFAULT_SLOT_BG);
                let border = widget
                    .border_hex
                    .as_deref()
                    .and_then(|s| parse_hex_rgba8(s).ok())
                    .or(Some(DEFAULT_BORDER_COLOR));
                let items = widget
                    .bind_items
                    .as_deref()
                    .and_then(|p| opts.data.and_then(|d| d.get_slot_items(p)));

                let mut slot_index: u32 = 0;
                for r in 0..rows {
                    for c in 0..cols {
                        let sx = rect.x.saturating_add(pad).saturating_add(
                            (c as i32).saturating_mul((sw as i32).saturating_add(gap)),
                        );
                        let sy = rect.y.saturating_add(pad).saturating_add(
                            (r as i32).saturating_mul((sh as i32).saturating_add(gap)),
                        );
                        let slot_rect = IntRect::new(sx, sy, sw as i32, sh as i32);
                        let item = items
                            .as_ref()
                            .and_then(|list| list.get(slot_index as usize))
                            .and_then(|entry| entry.as_ref());
                        let slot_focused =
                            is_focused && opts.focused_slot == Some(slot_index as usize);
                        push_cmd(
                            widget,
                            UiDrawShape::Slot {
                                rect: slot_rect,
                                slot_index,
                                item_id: item.map(|i| i.item_id.clone()),
                                count: item.and_then(|i| i.count),
                                bg,
                                border,
                                focused: slot_focused,
                            },
                        );
                        slot_index = slot_index.saturating_add(1);
                    }
                }
            }
        }
    }

    for (id, rect) in tween_rect_updates {
        if let Some(wl) = widgets_out.get_mut(&id) {
            wl.rect = rect;
        }
    }

    UiLayout {
        screen_id: spec.screen.id.clone(),
        layer: spec.screen.layer,
        viewport,
        safe_rect,
        widgets: widgets_out,
        commands,
    }
}
