use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};

use crate::tween::UiTweenDef;

use super::style::{UiAlignItems, UiAnchor, UiError, UiJustifyContent, UiLayer, UiTextAlign};

/// Top-level `ui/*.toml` screen specification (Horizons 4–7 execution spec §2.3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiScreenSpec {
    /// Screen metadata header (`[screen]`).
    pub screen: UiScreenHeader,
    /// Ordered widget definitions (`[[widget]]`).
    #[serde(default)]
    pub widget: Vec<UiWidgetDef>,
}

/// Screen metadata header (`[screen]`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiScreenHeader {
    /// Unique screen identifier (e.g., `"hud"`, `"pause"`, `"title"`).
    pub id: String,
    /// Screen draw layer.
    #[serde(default)]
    pub layer: UiLayer,
    /// Minimum margin from viewport edges in integer pixels.
    #[serde(default = "default_safe_margin_px")]
    pub safe_margin_px: i32,
    /// Whether this screen blocks gameplay input while active.
    #[serde(default)]
    pub blocks_gameplay_input: bool,
    /// Optional i18n key for screen title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_key: Option<String>,
    /// Optional default focused widget ID when opening the screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_focus: Option<String>,
}

const fn default_safe_margin_px() -> i32 {
    12
}

const fn default_true() -> bool {
    true
}

/// Widget primitive kind (ADR-0009 §5).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiWidgetKind {
    /// Box container / backdrop panel (optionally 9-slice).
    Panel,
    /// Single-line text label.
    Label,
    /// Horizontal progress / meter bar (e.g., HP, stamina).
    Bar,
    /// Sprite / asset icon placeholder.
    Icon,
    /// Interactive focusable button.
    Button,
    /// Grid of inventory / equipment slots.
    SlotGrid,
    /// Clipped scrollable viewport container.
    ScrollView,
    /// Single-line editable text input field.
    TextInput,
    /// Stepped horizontal value slider.
    Slider,
}

/// Layout mode for child widgets referencing a parent container.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiContainerKind {
    /// Children anchored independently inside container content rect.
    #[default]
    Anchor,
    /// Children stacked sequentially along the X axis (left to right).
    Row,
    /// Children stacked sequentially along the Y axis (top to bottom).
    Column,
    /// Children layered directly over the container content rect.
    Stack,
    /// Flex horizontal row supporting `justify`, `align`, `gap_px`, and `flex_grow`.
    FlexRow,
    /// Flex vertical column supporting `justify`, `align`, `gap_px`, and `flex_grow`.
    FlexColumn,
    /// Equal-column grid container supporting `grid_columns`, `grid_gap_px`, `justify`, and `align`.
    Grid,
}

/// Nine-slice panel specification with independent `[top, right, bottom, left]` border insets.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NineSliceDef {
    /// Border slice widths `[top, right, bottom, left]` in pixels.
    pub border_px: [u32; 4],
    /// Optional sprite/texture asset ID backing the nine-slice frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// When `true`, repeat the center patch rather than stretching it.
    #[serde(default)]
    pub tile_center: bool,
}

/// Explicit directional focus graph edges for keyboard/gamepad navigation.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiNavLinks {
    /// Target widget ID when pressing `NavUp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<String>,
    /// Target widget ID when pressing `NavDown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub down: Option<String>,
    /// Target widget ID when pressing `NavLeft`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
    /// Target widget ID when pressing `NavRight`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
}

/// Single declarative widget entry (`[[widget]]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiWidgetDef {
    /// Unique widget identifier within this screen.
    pub id: String,
    /// Primitive kind.
    pub kind: UiWidgetKind,
    /// Anchor point inside parent container or viewport.
    #[serde(default)]
    pub anchor: UiAnchor,
    /// Pixel offset `[x, y]` relative to the resolved anchor point.
    #[serde(default)]
    pub offset: [i32; 2],
    /// Optional explicit pixel dimensions `[width, height]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[i32; 2]>,
    /// Optional parent container widget ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Container layout rule applied to children of this widget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<UiContainerKind>,
    /// Inner padding in pixels for container children / widget content.
    #[serde(default)]
    pub padding_px: i32,
    /// Spacing in pixels between sequential children (`row` / `column`).
    #[serde(default)]
    pub gap_px: i32,
    /// Visibility flag (false omits widget from draw output and occlusion).
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Enabled flag (false prevents focus activation).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Explicit focusability override (`None` defaults to `true` for `Button` / `SlotGrid`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focusable: Option<bool>,
    /// Deterministic initial focus ordering hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_index: Option<i32>,
    /// Fine draw ordering within the screen layer.
    #[serde(default)]
    pub z_index: i32,
    /// Logical action identifier emitted on `Confirm` (e.g., `"menu.resume"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Read-only data binding path for numeric value (e.g., `"player.hp_bp"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_value: Option<String>,
    /// Read-only data binding path for maximum numeric value (e.g., `"player.max_hp_bp"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_max: Option<String>,
    /// Read-only data binding path for dynamic display text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_text: Option<String>,
    /// Read-only data binding path for dynamic boolean visibility.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_visible: Option<String>,
    /// Read-only data binding path for slot grid items array.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_items: Option<String>,
    /// Localization key for primary text (`Label`, `Button`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_key: Option<String>,
    /// Localization key for auxiliary label (`Bar`, `SlotGrid`, `Panel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_key: Option<String>,
    /// Optional literal fallback text when no i18n key or binding is supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Font size in pixels (defaults to `12`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_px: Option<u32>,
    /// Horizontal text alignment.
    #[serde(default)]
    pub text_align: UiTextAlign,
    /// Foreground color as hex string (e.g., `"#EF4444"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg_hex: Option<String>,
    /// Background color as hex string (e.g., `"#1E293B"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_hex: Option<String>,
    /// Border color as hex string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_hex: Option<String>,
    /// Focused outline color as hex string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_hex: Option<String>,
    /// Border stroke width in pixels.
    #[serde(default)]
    pub border_px: u32,
    /// Corner radius in pixels (metadata for Tier-2 rounded rects).
    #[serde(default)]
    pub corner_radius_px: u32,
    /// Optional 9-slice border inset in pixels (metadata for Tier-2 panels).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nine_slice_px: Option<u32>,
    /// Optional full 9-slice panel definition with `[top, right, bottom, left]` border insets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nine_slice: Option<NineSliceDef>,
    /// Main-axis distribution for `flex_row`, `flex_column`, or `grid` containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<UiJustifyContent>,
    /// Cross-axis alignment for `flex_row`, `flex_column`, or `grid` containers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<UiAlignItems>,
    /// Number of columns for a `grid` container (falls back to `columns` when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_columns: Option<u32>,
    /// Optional explicit row count for a `grid` container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_rows: Option<u32>,
    /// Optional `[col_gap_px, row_gap_px]` spacing for a `grid` container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_gap_px: Option<[i32; 2]>,
    /// Optional per-side padding `[top, right, bottom, left]` overriding scalar `padding_px`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding_sides_px: Option<[i32; 4]>,
    /// Optional flex grow weight inside a `flex_row` or `flex_column` parent.
    #[serde(default)]
    pub flex_grow: u32,
    /// Optional deterministic tick-based tweens (fade, slide, scale-pop).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tweens: Vec<UiTweenDef>,
    /// When `true`, parse inline rich text markup (`[color=#HEX]`, `[b]`, `[icon=ID]`).
    #[serde(default)]
    pub rich_text: bool,
    /// Optional icon / sprite asset ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Number of columns for `SlotGrid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// Number of rows for `SlotGrid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u32>,
    /// Size of each slot `[w, h]` in pixels for `SlotGrid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_size_px: Option<[u32; 2]>,
    /// Gap between slots in pixels for `SlotGrid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_gap_px: Option<u32>,
    /// Explicit directional focus navigation overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav: Option<UiNavLinks>,
    /// Minimum slider value (defaults to `0.0` when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_value: Option<f32>,
    /// Maximum slider value (defaults to `100.0` when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_value: Option<f32>,
    /// Initial / current slider value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f32>,
    /// Slider snap increment (`> 0.0` when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f32>,
    /// Placeholder text shown when a `TextInput` has no literal text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Maximum character count for a `TextInput` (`> 0` when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    /// Initial `[x, y]` scroll offset in pixels for a `ScrollView`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_offset: Option<[i32; 2]>,
    /// Scrollable `[width, height]` content size in pixels for a `ScrollView`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_size: Option<[u32; 2]>,
}

impl UiWidgetDef {
    /// Returns whether this widget accepts focus according to explicit override or widget kind.
    #[inline]
    pub fn is_focusable(&self) -> bool {
        self.focusable.unwrap_or(matches!(
            self.kind,
            UiWidgetKind::Button
                | UiWidgetKind::SlotGrid
                | UiWidgetKind::ScrollView
                | UiWidgetKind::TextInput
                | UiWidgetKind::Slider
        ))
    }

    /// Returns whether this widget represents an interactive button.
    #[inline]
    pub fn is_interactive_button(&self) -> bool {
        self.kind == UiWidgetKind::Button && self.enabled && self.visible
    }

    /// Returns resolved `[top, right, bottom, left]` padding in non-negative pixels.
    #[inline]
    pub fn effective_padding_sides(&self) -> [i32; 4] {
        match self.padding_sides_px {
            Some([t, r, b, l]) => [t.max(0), r.max(0), b.max(0), l.max(0)],
            None => {
                let p = self.padding_px.max(0);
                [p, p, p, p]
            }
        }
    }

    /// Returns `[top, right, bottom, left]` nine-slice border insets when configured via either
    /// `nine_slice` or legacy scalar `nine_slice_px`.
    #[inline]
    pub fn effective_nine_slice_border(&self) -> Option<[u32; 4]> {
        self.nine_slice
            .as_ref()
            .map(|ns| ns.border_px)
            .or_else(|| self.nine_slice_px.map(|p| [p, p, p, p]))
    }
}

/// Parses a `ui/*.toml` screen specification with strict unknown-field rejection.
pub fn parse_ui_screen_toml(toml_src: &str) -> Result<UiScreenSpec, UiError> {
    let spec: UiScreenSpec = toml::from_str(toml_src)?;
    for w in &spec.widget {
        for (field, value) in [
            ("min_value", w.min_value),
            ("max_value", w.max_value),
            ("value", w.value),
            ("step", w.step),
        ] {
            if let Some(v) = value
                && !v.is_finite()
            {
                return Err(UiError::InvalidField(format!(
                    "widget `{}` {field} must be finite",
                    w.id
                )));
            }
        }
    }
    Ok(spec)
}

/// Generates the `schemars` 1.0 JSON Schema (Draft 2020-12) for [`UiScreenSpec`].
pub fn ui_screen_json_schema() -> serde_json::Value {
    let schema = schema_for!(UiScreenSpec);
    serde_json::to_value(schema).unwrap_or(serde_json::Value::Null)
}
