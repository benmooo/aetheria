//! Deterministic integer/pixel UI layout solver and `DrawCmd` lowering (ADR-0009 §5).

use std::collections::BTreeMap;

use aetheria_perception::{
    DrawCmd, DrawLayer, DrawShape, FONT_ADVANCE, FONT_HEIGHT, RectF32, Rgba8,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bindings::UiDataContext;
use crate::schema::{
    LocaleTable, UiAnchor, UiContainerKind, UiLayer, UiScreenSpec, UiTextAlign, UiWidgetDef,
    UiWidgetKind, parse_hex_rgba8,
};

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
                .map(|t| measure_text_px_scaled(t, font_size_px))
                .unwrap_or((0, font_size_px));
            let pad = widget.padding_px.max(0).saturating_mul(2);
            [
                (tw as i32).saturating_add(pad),
                (th as i32).saturating_add(pad),
            ]
        }
        UiWidgetKind::Button => {
            let (tw, th) = resolved_text
                .map(|t| measure_text_px_scaled(t, font_size_px))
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

/// Deterministically solves widget rectangles and emits backend-agnostic [`UiDrawCmd`]s.
pub fn solve_layout(
    spec: &UiScreenSpec,
    viewport_w: u32,
    viewport_h: u32,
    opts: LayoutOptions<'_>,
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
                        pr.inset(pdef.padding_px.max(0)),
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
                .map(|t| measure_text_px_scaled(t, font_size_px))
                .unwrap_or((0, 0));
            let text_avail = match widget.kind {
                UiWidgetKind::Label => rect.inset(widget.padding_px.max(0)),
                UiWidgetKind::Button => rect.inset(widget.padding_px.max(0)),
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
    let mut push_cmd = |widget: &UiWidgetDef, shape: UiDrawShape| {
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
                if let Some(text) = &layout.resolved_text {
                    let (tx, ty) = aligned_text_pos(
                        rect,
                        widget.padding_px.max(4),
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
                            color: color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
                            align: widget.text_align,
                            clipped: layout.text_clipped,
                        },
                    );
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
                    push_cmd(
                        widget,
                        UiDrawShape::Text {
                            x: tx,
                            y: ty,
                            bounds: rect,
                            text: text.clone(),
                            font_size_px: layout.font_size_px,
                            color: color_or(widget.fg_hex.as_deref(), DEFAULT_TEXT_COLOR),
                            align: widget.text_align,
                            clipped: layout.text_clipped,
                        },
                    );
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

    UiLayout {
        screen_id: spec.screen.id.clone(),
        layer: spec.screen.layer,
        viewport,
        safe_rect,
        widgets: widgets_out,
        commands,
    }
}
