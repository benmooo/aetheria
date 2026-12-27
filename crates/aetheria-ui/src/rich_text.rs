//! Deterministic inline Rich Text span parser and pixel measurer.
//!
//! Supported inline markup (opt-in via `rich_text = true` on `[[widget]]`):
//! - `[color=#RRGGBB]text[/color]` (supports `#RGB`, `#RGBA`, `#RRGGBB`, `#RRGGBBAA`)
//! - `[b]bold text[/b]`
//! - `[icon=icon_id]` or `[icon:icon_id]` (inline square icon tag)
//! - Escaped literal brackets: `[[` -> `[` and `]]` -> `]`
//!
//! Unknown or malformed tags are preserved verbatim as literal text so parsing never fails
//! or panics on untrusted localization strings.

use aetheria_perception::Rgba8;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::schema::parse_hex_rgba8;
use crate::shaping::TextShaper;

/// Spacing in pixels inserted around an inline icon inside a rich text run.
pub const RICH_TEXT_ICON_GAP_PX: u32 = 2;

/// Single styled segment emitted by [`parse_rich_text`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RichTextSpan {
    /// Inline text segment with optional color override and bold flag.
    Text {
        /// UTF-8 literal text content.
        text: String,
        /// Optional foreground color override (falls back to widget text color).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<Rgba8>,
        /// True when rendered with bold emphasis.
        #[serde(default)]
        bold: bool,
    },
    /// Inline sprite/icon tag rendered at line height (`font_size_px × font_size_px`).
    Icon {
        /// Logical icon/sprite identifier.
        icon_id: String,
        /// Optional tint color inherited from enclosing `[color=...]` tag.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tint: Option<Rgba8>,
    },
}

/// Parsed sequence of inline [`RichTextSpan`] segments.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RichText {
    /// Ordered inline segments.
    pub spans: Vec<RichTextSpan>,
}

impl RichText {
    /// Parses inline rich text markup into deterministic spans.
    #[inline]
    pub fn parse(input: &str) -> Self {
        parse_rich_text(input)
    }

    /// Concatenates literal text across text spans (omitting inline icons).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            if let RichTextSpan::Text { text, .. } = span {
                out.push_str(text);
            }
        }
        out
    }

    /// Deterministically measures `(width_px, height_px)` for this rich text run at `font_size_px`.
    pub fn measure_px(&self, font_size_px: u32) -> (u32, u32) {
        if self.spans.is_empty() || font_size_px == 0 {
            return (0, 0);
        }
        let shaper = TextShaper::default();
        let mut total_w: u32 = 0;
        let mut max_h: u32 = font_size_px;
        for span in &self.spans {
            match span {
                RichTextSpan::Text { text, bold, .. } => {
                    if text.is_empty() {
                        continue;
                    }
                    let dir = TextShaper::detect_direction(text);
                    let shaped = shaper.shape(text, font_size_px, None, dir);
                    total_w = total_w.saturating_add(shaped.width_px);
                    max_h = max_h.max(shaped.height_px);
                    if *bold {
                        total_w = total_w.saturating_add(1);
                    }
                }
                RichTextSpan::Icon { .. } => {
                    total_w = total_w
                        .saturating_add(font_size_px)
                        .saturating_add(RICH_TEXT_ICON_GAP_PX);
                }
            }
        }
        (total_w, max_h)
    }
}

fn flush_text(buf: &mut String, color: Option<Rgba8>, bold: bool, out: &mut Vec<RichTextSpan>) {
    if !buf.is_empty() {
        out.push(RichTextSpan::Text {
            text: std::mem::take(buf),
            color,
            bold,
        });
    }
}

/// Parses inline rich text markup (`[color=#HEX]...[/color]`, `[b]...[/b]`, `[icon=ID]`).
pub fn parse_rich_text(input: &str) -> RichText {
    let mut spans = Vec::new();
    let mut color_stack: Vec<Option<Rgba8>> = Vec::new();
    let mut bold_depth: usize = 0;
    let mut buf = String::new();

    let mut rest = input;
    while !rest.is_empty() {
        let Some(open_idx) = rest.find(['[', ']']) else {
            buf.push_str(rest);
            break;
        };

        if open_idx > 0 {
            buf.push_str(&rest[..open_idx]);
        }
        let ch = rest.as_bytes()[open_idx];
        rest = &rest[open_idx + 1..];

        if ch == b']' {
            if let Some(after) = rest.strip_prefix(']') {
                buf.push(']');
                rest = after;
            } else {
                buf.push(']');
            }
            continue;
        }

        // Escaped literal `[` written as `[[`.
        if let Some(after) = rest.strip_prefix('[') {
            buf.push('[');
            rest = after;
            continue;
        }

        let Some(close_idx) = rest.find(']') else {
            buf.push('[');
            buf.push_str(rest);
            break;
        };

        let tag = rest[..close_idx].trim();
        let after_tag = &rest[close_idx + 1..];
        let cur_color = color_stack.last().copied().flatten();
        let cur_bold = bold_depth > 0;

        if tag.eq_ignore_ascii_case("b") {
            flush_text(&mut buf, cur_color, cur_bold, &mut spans);
            bold_depth = bold_depth.saturating_add(1);
            rest = after_tag;
        } else if tag.eq_ignore_ascii_case("/b") {
            if bold_depth > 0 {
                flush_text(&mut buf, cur_color, cur_bold, &mut spans);
                bold_depth -= 1;
            } else {
                buf.push('[');
                buf.push_str(&rest[..close_idx]);
                buf.push(']');
            }
            rest = after_tag;
        } else if let Some(hex) = tag
            .strip_prefix("color=")
            .or_else(|| tag.strip_prefix("COLOR="))
        {
            if let Ok(parsed) = parse_hex_rgba8(hex.trim()) {
                flush_text(&mut buf, cur_color, cur_bold, &mut spans);
                color_stack.push(Some(parsed));
                rest = after_tag;
            } else {
                buf.push('[');
                buf.push_str(&rest[..close_idx]);
                buf.push(']');
                rest = after_tag;
            }
        } else if tag.eq_ignore_ascii_case("/color") {
            if !color_stack.is_empty() {
                flush_text(&mut buf, cur_color, cur_bold, &mut spans);
                color_stack.pop();
            } else {
                buf.push('[');
                buf.push_str(&rest[..close_idx]);
                buf.push(']');
            }
            rest = after_tag;
        } else if let Some(icon_id) = tag
            .strip_prefix("icon=")
            .or_else(|| tag.strip_prefix("icon:"))
            .or_else(|| tag.strip_prefix("ICON="))
            .or_else(|| tag.strip_prefix("ICON:"))
        {
            let trimmed_id = icon_id.trim();
            if !trimmed_id.is_empty() {
                flush_text(&mut buf, cur_color, cur_bold, &mut spans);
                spans.push(RichTextSpan::Icon {
                    icon_id: trimmed_id.to_string(),
                    tint: cur_color,
                });
            } else {
                buf.push('[');
                buf.push_str(&rest[..close_idx]);
                buf.push(']');
            }
            rest = after_tag;
        } else {
            // Unrecognized tag: keep verbatim so plain labels like `[ESC]` survive safely.
            buf.push('[');
            buf.push_str(&rest[..close_idx]);
            buf.push(']');
            rest = after_tag;
        }
    }

    let final_color = color_stack.last().copied().flatten();
    flush_text(&mut buf, final_color, bold_depth > 0, &mut spans);
    RichText { spans }
}
