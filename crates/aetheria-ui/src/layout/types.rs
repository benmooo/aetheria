//! Backend-agnostic UI draw command, widget layout, and solver option types.

use std::collections::BTreeMap;

use aetheria_perception::Rgba8;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bindings::UiDataContext;
use crate::rich_text::RichTextSpan;
use crate::schema::{LocaleTable, UiLayer, UiTextAlign, UiWidgetKind};

use super::geometry::IntRect;

pub(super) const DEFAULT_FONT_SIZE_PX: u32 = 12;
pub(super) const DEFAULT_PANEL_SIZE: [i32; 2] = [120, 48];
pub(super) const DEFAULT_BAR_SIZE: [i32; 2] = [160, 16];
pub(super) const DEFAULT_ICON_SIZE: [i32; 2] = [24, 24];
pub(super) const DEFAULT_BUTTON_MIN_HEIGHT: i32 = 24;
pub(super) const DEFAULT_SLOT_SIZE_PX: [u32; 2] = [24, 24];
pub(super) const DEFAULT_SLOT_GAP_PX: u32 = 4;
pub(super) const DEFAULT_SCROLL_VIEW_SIZE: [i32; 2] = [160, 120];
pub(super) const DEFAULT_TEXT_INPUT_SIZE: [i32; 2] = [160, 24];
pub(super) const DEFAULT_SLIDER_SIZE: [i32; 2] = [160, 16];

pub(super) const DEFAULT_PANEL_BG: Rgba8 = Rgba8::new(15, 23, 42, 220);
pub(super) const DEFAULT_BAR_BG: Rgba8 = Rgba8::new(30, 41, 59, 255);
pub(super) const DEFAULT_BAR_FG: Rgba8 = Rgba8::new(239, 68, 68, 255);
pub(super) const DEFAULT_BUTTON_BG: Rgba8 = Rgba8::new(30, 41, 59, 240);
pub(super) const DEFAULT_SLOT_BG: Rgba8 = Rgba8::new(30, 41, 59, 210);
pub(super) const DEFAULT_BORDER_COLOR: Rgba8 = Rgba8::new(71, 85, 105, 255);
pub(super) const DEFAULT_FOCUS_COLOR: Rgba8 = Rgba8::new(56, 189, 248, 255);
pub(super) const DEFAULT_TEXT_COLOR: Rgba8 = Rgba8::WHITE;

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
