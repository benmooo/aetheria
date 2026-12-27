use std::collections::BTreeMap;

use aetheria_perception::Rgba8;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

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
    /// Invalid widget field value (e.g., non-finite numeric config).
    #[error("invalid UI widget field: {0}")]
    InvalidField(String),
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
