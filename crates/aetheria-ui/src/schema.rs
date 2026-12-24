//! Declarative `ui/*.toml` schema and localization (`LocaleTable`) definitions (ADR-0009 §5).

use std::collections::BTreeMap;

use aetheria_perception::Rgba8;
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::tween::UiTweenDef;

/// Errors returned when parsing declarative UI screens or localization tables.
#[derive(Debug, Error)]
pub enum UiError {
    /// Invalid TOML syntax or schema mismatch.
    #[error("failed to parse UI TOML: {0}")]
    TomlParse(#[from] toml::de::Error),
    /// Invalid hexadecimal RGBA color string.
    #[error("invalid hex color `{0}` (expected #RGB, #RGBA, #RRGGBB, or #RRGGBBAA)")]
    InvalidHexColor(String),
    /// Invalid locale table root (expected a TOML table).
    #[error("invalid locale table: expected TOML table of string keys/values")]
    InvalidLocaleTable,
}

/// Top-level `ui/*.toml` screen specification (Horizons 4–7 execution spec §2.3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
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

/// Screen stacking layer.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum UiLayer {
    /// Always-on gameplay HUD.
    #[default]
    Hud,
    /// Non-modal overlay (toasts, hints, objectives).
    Overlay,
    /// Full-screen or primary navigation menu (title, settings, game over).
    Menu,
    /// Modal dialog blocking background interaction.
    Modal,
    /// Diagnostic / debug overlay.
    Debug,
}

/// Nine-point anchor inside parent bounds or viewport.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiAnchor {
    /// Top-left corner.
    #[default]
    TopLeft,
    /// Top edge, horizontally centered.
    TopCenter,
    /// Top-right corner.
    TopRight,
    /// Left edge, vertically centered.
    CenterLeft,
    /// Exact center.
    Center,
    /// Right edge, vertically centered.
    CenterRight,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom edge, horizontally centered.
    BottomCenter,
    /// Bottom-right corner.
    BottomRight,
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

/// Main-axis distribution inside `flex_row`, `flex_column`, or `grid` cell containers.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiJustifyContent {
    /// Pack items at the start of the main axis.
    #[default]
    Start,
    /// Center items along the main axis.
    Center,
    /// Pack items at the end of the main axis.
    End,
    /// Distribute remaining space evenly between items.
    SpaceBetween,
    /// Distribute remaining space evenly around items.
    SpaceAround,
}

/// Cross-axis alignment inside `flex_row`, `flex_column`, or `grid` cell containers.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiAlignItems {
    /// Align items to the cross-axis start edge.
    #[default]
    Start,
    /// Center items along the cross axis.
    Center,
    /// Align items to the cross-axis end edge.
    End,
    /// Stretch items to fill the container cross-axis extent.
    Stretch,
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

/// Horizontal text alignment inside widget bounds.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiTextAlign {
    /// Align left edge of text to left side of widget.
    #[default]
    Left,
    /// Horizontally center text within widget.
    Center,
    /// Align right edge of text to right side of widget.
    Right,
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
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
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
}

impl UiWidgetDef {
    /// Returns whether this widget accepts focus according to explicit override or widget kind.
    #[inline]
    pub fn is_focusable(&self) -> bool {
        self.focusable.unwrap_or(matches!(
            self.kind,
            UiWidgetKind::Button | UiWidgetKind::SlotGrid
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
    Ok(spec)
}

/// Generates the `schemars` 1.0 JSON Schema (Draft 2020-12) for [`UiScreenSpec`].
pub fn ui_screen_json_schema() -> serde_json::Value {
    let schema = schema_for!(UiScreenSpec);
    serde_json::to_value(schema).unwrap_or(serde_json::Value::Null)
}

/// Parses `#RGB`, `#RGBA`, `#RRGGBB`, or `#RRGGBBAA` hex color strings into [`Rgba8`].
pub fn parse_hex_rgba8(hex: &str) -> Result<Rgba8, UiError> {
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    let parse_nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let parse_byte =
        |hi: u8, lo: u8| -> Option<u8> { Some((parse_nibble(hi)? << 4) | parse_nibble(lo)?) };
    let bytes = digits.as_bytes();
    match bytes.len() {
        3 => {
            let r =
                parse_nibble(bytes[0]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let g =
                parse_nibble(bytes[1]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let b =
                parse_nibble(bytes[2]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            Ok(Rgba8::new(r * 17, g * 17, b * 17, 255))
        }
        4 => {
            let r =
                parse_nibble(bytes[0]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let g =
                parse_nibble(bytes[1]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let b =
                parse_nibble(bytes[2]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let a =
                parse_nibble(bytes[3]).ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            Ok(Rgba8::new(r * 17, g * 17, b * 17, a * 17))
        }
        6 => {
            let r = parse_byte(bytes[0], bytes[1])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let g = parse_byte(bytes[2], bytes[3])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let b = parse_byte(bytes[4], bytes[5])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            Ok(Rgba8::new(r, g, b, 255))
        }
        8 => {
            let r = parse_byte(bytes[0], bytes[1])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let g = parse_byte(bytes[2], bytes[3])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let b = parse_byte(bytes[4], bytes[5])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            let a = parse_byte(bytes[6], bytes[7])
                .ok_or_else(|| UiError::InvalidHexColor(hex.to_string()))?;
            Ok(Rgba8::new(r, g, b, a))
        }
        _ => Err(UiError::InvalidHexColor(hex.to_string())),
    }
}

/// Deterministic key-value localization table parsed from `i18n/<locale>.toml`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LocaleTable {
    /// Flattened dot-delimited translation entries (e.g., `"hud.hp" => "HP"`).
    pub entries: BTreeMap<String, String>,
}

impl LocaleTable {
    /// Creates an empty locale table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a locale table from an existing sorted map.
    pub fn from_entries(entries: BTreeMap<String, String>) -> Self {
        Self { entries }
    }

    /// Parses a TOML string (flat keys or nested tables) into a flattened [`LocaleTable`].
    pub fn from_toml_str(toml_src: &str) -> Result<Self, UiError> {
        let value: toml::Value = toml::from_str(toml_src)?;
        let Some(root) = value.as_table() else {
            return Err(UiError::InvalidLocaleTable);
        };
        let mut entries = BTreeMap::new();
        flatten_toml_table("", root, &mut entries)?;
        Ok(Self { entries })
    }

    /// Inserts or updates a translation entry.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.entries.insert(key.into(), value.into());
    }

    /// Looks up an exact key in this table.
    #[inline]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// Looks up `key` in `self`, falling back to `fallback`, and finally returning `key`.
    ///
    /// Returns `(resolved_text, found)` where `found` is `false` only when missing from both tables.
    pub fn resolve(&self, key: &str, fallback: Option<&LocaleTable>) -> (String, bool) {
        if let Some(val) = self.get(key) {
            return (val.to_string(), true);
        }
        if let Some(fb) = fallback
            && let Some(val) = fb.get(key)
        {
            return (val.to_string(), true);
        }
        (key.to_string(), false)
    }

    /// Resolves `key` with fallback and substitutes `{placeholder}` tokens from `args`.
    pub fn resolve_with_args(
        &self,
        key: &str,
        args: &BTreeMap<String, String>,
        fallback: Option<&LocaleTable>,
    ) -> (String, bool) {
        let (mut text, found) = self.resolve(key, fallback);
        if !args.is_empty() {
            for (name, val) in args {
                let needle = format!("{{{name}}}");
                if text.contains(&needle) {
                    text = text.replace(&needle, val);
                }
            }
        }
        (text, found)
    }
}

fn flatten_toml_table(
    prefix: &str,
    table: &toml::map::Map<String, toml::Value>,
    out: &mut BTreeMap<String, String>,
) -> Result<(), UiError> {
    for (k, v) in table {
        let full_key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            toml::Value::String(s) => {
                out.insert(full_key, s.clone());
            }
            toml::Value::Integer(i) => {
                out.insert(full_key, i.to_string());
            }
            toml::Value::Float(f) => {
                out.insert(full_key, f.to_string());
            }
            toml::Value::Boolean(b) => {
                out.insert(full_key, b.to_string());
            }
            toml::Value::Table(sub) => {
                flatten_toml_table(&full_key, sub, out)?;
            }
            _ => {
                return Err(UiError::InvalidLocaleTable);
            }
        }
    }
    Ok(())
}

/// Multi-locale catalog managing an active locale and deterministic fallback locale.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LocaleCatalog {
    /// Active locale identifier (e.g., `"zh-CN"`).
    pub primary_locale: String,
    /// Fallback locale identifier (e.g., `"en"`).
    pub fallback_locale: String,
    /// Loaded locale tables keyed by locale tag.
    pub tables: BTreeMap<String, LocaleTable>,
}

impl LocaleCatalog {
    /// Creates a new catalog with primary and fallback locale identifiers.
    pub fn new(primary_locale: impl Into<String>, fallback_locale: impl Into<String>) -> Self {
        Self {
            primary_locale: primary_locale.into(),
            fallback_locale: fallback_locale.into(),
            tables: BTreeMap::new(),
        }
    }

    /// Registers or replaces a locale table.
    pub fn insert_table(&mut self, locale: impl Into<String>, table: LocaleTable) {
        self.tables.insert(locale.into(), table);
    }

    /// Returns the active primary locale table, if loaded.
    pub fn primary(&self) -> Option<&LocaleTable> {
        self.tables.get(&self.primary_locale)
    }

    /// Returns the fallback locale table, if loaded.
    pub fn fallback(&self) -> Option<&LocaleTable> {
        self.tables.get(&self.fallback_locale)
    }

    /// Resolves a key through primary -> fallback -> literal key.
    pub fn resolve(&self, key: &str) -> (String, bool) {
        let primary = self.primary();
        let fallback = if self.primary_locale == self.fallback_locale {
            None
        } else {
            self.fallback()
        };
        match primary {
            Some(p) => p.resolve(key, fallback),
            None => match fallback {
                Some(fb) => fb.resolve(key, None),
                None => (key.to_string(), false),
            },
        }
    }
}
