//! `levels/*.toml` parser supporting Y-down ASCII and RLE tilemaps plus cross-level validation.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col, offset_to_line_col};

/// Layout encoding for `levels/*.toml`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelEncoding {
    /// Raw character grid separated by newlines.
    Ascii,
    /// Run-length encoded `<count><glyph>` runs separated by newlines.
    Rle,
}

/// `[level]` metadata header in `levels/*.toml`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelHeader {
    /// Stable level identifier.
    pub id: String,
    /// Tile side length in world units (`1 tile = 16.0` default).
    pub tile_size: u32,
    /// Visual theme name.
    pub theme: String,
    /// Encoding format of `layout`.
    pub encoding: LevelEncoding,
    /// Named entry spawn marker.
    pub entry: String,
    /// Named exit door marker.
    pub exit: String,
    /// Minimum player corridor clearance multiplier (finite, `> 0.0`).
    pub player_clearance_margin: f32,
}

/// `[[connections]]` link to another level.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LevelConnection {
    /// Local door identifier in this level.
    pub door_id: String,
    /// Target level ID.
    pub target_level: String,
    /// Target entry spawn marker in `target_level`.
    pub target_entry: String,
}

/// Raw `levels/*.toml` document.
///
/// Supports `layout` either at the document root (before `[level]`/`[legend]`) or
/// directly after `[legend]` (which TOML scopes under `[legend]`, matching the
/// canonical example in `docs/specs/file-formats.md` §5).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelFile {
    /// Level metadata header.
    pub level: LevelHeader,
    /// Mapping from single-character tile glyph to semantic tile/spawn tag.
    pub legend: BTreeMap<String, String>,
    /// Encoded rectangular Y-down tilemap layout (optional at root when placed under `[legend]`).
    #[serde(default)]
    pub layout: Option<String>,
    /// Cross-level door connections.
    #[serde(default)]
    pub connections: Vec<LevelConnection>,
}

impl LevelFile {
    /// Extracts the `layout` string and glyph legend, accepting `layout` either at
    /// document root or scoped under `[legend]` (per `docs/specs/file-formats.md` §5).
    pub fn split_legend_and_layout(
        &self,
    ) -> Result<(BTreeMap<String, String>, String), &'static str> {
        let mut legend = self.legend.clone();
        let legend_layout = legend.remove("layout");
        match (&self.layout, legend_layout) {
            (Some(top), None) => Ok((legend, top.clone())),
            (None, Some(scoped)) => Ok((legend, scoped)),
            (Some(_), Some(_)) => Err("Duplicate `layout` defined at both root and [legend]."),
            (None, None) => Err("Missing required field `layout`."),
        }
    }
}

/// Compiled Y-down rectangular level grid (`postcard`-safe).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompiledLevel {
    /// Level identifier.
    pub id: String,
    /// Tile size in world units.
    pub tile_size: u32,
    /// Visual theme name.
    pub theme: String,
    /// Grid width in tiles.
    pub width: u32,
    /// Grid height in tiles.
    pub height: u32,
    /// Decoded legend tags in row-major Y-down order (`row * width + col`).
    pub tiles: Vec<String>,
    /// Original glyph-to-tag legend.
    pub legend: BTreeMap<String, String>,
    /// Entry spawn name.
    pub entry: String,
    /// Exit door name.
    pub exit: String,
    /// Tile coordinates `(col, row)` of entry spawn marker(s).
    pub entry_positions: Vec<(u32, u32)>,
    /// Minimum player clearance margin (normalized finite `f32`).
    pub player_clearance_margin: f32,
    /// Outgoing level connections.
    pub connections: Vec<LevelConnection>,
}

impl CompiledLevel {
    /// Returns the semantic tile tag at `(col, row)` in Y-down grid coordinates.
    #[inline]
    pub fn tile_at(&self, col: u32, row: u32) -> Option<&str> {
        if col >= self.width || row >= self.height {
            return None;
        }
        let idx = (row as usize) * (self.width as usize) + (col as usize);
        self.tiles.get(idx).map(String::as_str)
    }

    /// Returns the world-space Y-down AABB `(min_x, min_y, max_x, max_y)` for tile `(col, row)`
    /// per ADR-0005 §2.
    #[inline]
    pub fn tile_world_aabb(&self, col: u32, row: u32) -> (f32, f32, f32, f32) {
        let s = self.tile_size as f32;
        let x0 = canonicalize_f32(col as f32 * s);
        let y0 = canonicalize_f32(row as f32 * s);
        let x1 = canonicalize_f32((col + 1) as f32 * s);
        let y1 = canonicalize_f32((row + 1) as f32 * s);
        (x0, y0, x1, y1)
    }
}

/// Decodes a single RLE row (`<count><glyph>` runs) into characters.
pub fn decode_rle_row(row: &str) -> Result<Vec<char>, (usize, String)> {
    let mut chars = Vec::new();
    let bytes = row.as_bytes();
    let mut idx = 0usize;
    let row_chars: Vec<(usize, char)> = row.char_indices().collect();
    let mut ci = 0usize;

    while ci < row_chars.len() {
        let (start_byte, first_ch) = row_chars[ci];
        if !first_ch.is_ascii_digit() {
            return Err((
                start_byte,
                format!("Expected numeric run count before glyph '{first_ch}'."),
            ));
        }

        let mut count_end = start_byte;
        while ci < row_chars.len() && row_chars[ci].1.is_ascii_digit() {
            count_end = row_chars[ci].0 + row_chars[ci].1.len_utf8();
            ci += 1;
        }
        let count_str = &row[start_byte..count_end];
        let count: usize = count_str
            .parse()
            .map_err(|_| (start_byte, format!("Invalid RLE run count `{count_str}`.")))?;
        if count == 0 {
            return Err((
                start_byte,
                "RLE run count must be greater than 0.".to_string(),
            ));
        }

        let Some(&(glyph_byte, glyph)) = row_chars.get(ci) else {
            return Err((
                count_end.min(bytes.len()),
                format!("Missing glyph after RLE count `{count_str}`."),
            ));
        };
        let _ = glyph_byte;
        ci += 1;

        if count > 65_536 {
            return Err((
                start_byte,
                format!("RLE run count {count} exceeds maximum row segment limit (65536)."),
            ));
        }
        for _ in 0..count {
            chars.push(glyph);
        }
        idx = count_end;
    }
    let _ = idx;
    Ok(chars)
}

/// Returns the approximate byte offset of the start of `layout` content inside `source`.
fn layout_base_line_col(source: &str) -> (u32, u32) {
    if let Some(pos) = source.find("layout") {
        let after_eq = &source[pos..];
        if let Some(nl) = after_eq.find('\n') {
            return offset_to_line_col(source, pos + nl + 1);
        }
        return offset_to_line_col(source, pos);
    }
    (1, 1)
}

/// Compiles and validates a single [`LevelFile`], returning `Some(CompiledLevel)` when valid.
pub fn compile_level(
    file: &str,
    source: &str,
    raw: &LevelFile,
    out: &mut Vec<Diagnostic>,
) -> Option<CompiledLevel> {
    let mut has_error = false;
    let (hdr_line, hdr_col) = find_line_col(source, &raw.level.id);

    if raw.level.id.trim().is_empty() {
        out.push(Diagnostic::new(
            file,
            hdr_line,
            hdr_col,
            "invalid_level_id",
            DiagnosticSeverity::Error,
            "Level id must not be empty.",
            "Set [level].id to a non-empty identifier.",
        ));
        has_error = true;
    }

    if raw.level.tile_size == 0 {
        let (l, c) = find_line_col(source, "tile_size");
        out.push(Diagnostic::new(
            file,
            l,
            c,
            "invalid_tile_size",
            DiagnosticSeverity::Error,
            "tile_size must be greater than 0.",
            "Set [level].tile_size to a positive integer (default 16).",
        ));
        has_error = true;
    }

    if !raw.level.player_clearance_margin.is_finite() || raw.level.player_clearance_margin <= 0.0 {
        let (l, c) = find_line_col(source, "player_clearance_margin");
        out.push(Diagnostic::new(
            file,
            l,
            c,
            "invalid_clearance_margin",
            DiagnosticSeverity::Error,
            format!(
                "player_clearance_margin ({}) must be finite and > 0.",
                raw.level.player_clearance_margin
            ),
            "Set player_clearance_margin to a positive number such as 1.25.",
        ));
        has_error = true;
    }

    let (legend, layout) = match raw.split_legend_and_layout() {
        Ok(pair) => pair,
        Err(msg) => {
            out.push(Diagnostic::new(
                file,
                hdr_line,
                hdr_col,
                "invalid_level_layout",
                DiagnosticSeverity::Error,
                msg,
                "Define `layout = \"\"\"...\"\"\"` once at root or under [legend].",
            ));
            return None;
        }
    };

    // Validate legend keys are single characters.
    for key in legend.keys() {
        if key.chars().count() != 1 {
            let (l, c) = find_line_col(source, key);
            out.push(Diagnostic::new(
                file,
                l,
                c,
                "invalid_legend_key",
                DiagnosticSeverity::Error,
                format!("Legend key `{key}` must be exactly one character."),
                "Use single-character glyphs in [legend].",
            ));
            has_error = true;
        }
    }

    let (base_line, _) = layout_base_line_col(source);
    let rows_raw: Vec<&str> = layout
        .lines()
        .map(|r| r.strip_suffix('\r').unwrap_or(r))
        .collect();

    // Trim trailing empty lines produced by closing triple-quoted TOML strings.
    let mut rows_slice = rows_raw.as_slice();
    while let Some(last) = rows_slice.last() {
        if last.is_empty() {
            rows_slice = &rows_slice[..rows_slice.len() - 1];
        } else {
            break;
        }
    }

    if rows_slice.is_empty() {
        out.push(Diagnostic::new(
            file,
            base_line,
            1,
            "empty_layout",
            DiagnosticSeverity::Error,
            "Level layout is empty.",
            "Provide at least one row of tiles in `layout`.",
        ));
        return None;
    }

    let mut decoded_rows: Vec<Vec<char>> = Vec::with_capacity(rows_slice.len());
    let mut expected_width: Option<usize> = None;

    for (row_idx, row_str) in rows_slice.iter().enumerate() {
        let line_no = base_line.saturating_add(row_idx as u32);
        let decoded = match raw.level.encoding {
            LevelEncoding::Ascii => row_str.chars().collect::<Vec<char>>(),
            LevelEncoding::Rle => match decode_rle_row(row_str) {
                Ok(chars) => chars,
                Err((byte_col, msg)) => {
                    out.push(Diagnostic::new(
                        file,
                        line_no,
                        (byte_col as u32).saturating_add(1),
                        "invalid_rle_row",
                        DiagnosticSeverity::Error,
                        msg,
                        "Encode each row as `<count><glyph>` runs, e.g., `16#`.",
                    ));
                    has_error = true;
                    continue;
                }
            },
        };

        if let Some(w) = expected_width {
            if decoded.len() != w {
                out.push(Diagnostic::new(
                    file,
                    line_no,
                    1,
                    "non_rectangular_layout",
                    DiagnosticSeverity::Error,
                    format!(
                        "Row {} has width {}, expected {} (rectangular grid required).",
                        row_idx + 1,
                        decoded.len(),
                        w
                    ),
                    "Ensure every row in `layout` decodes to the same number of tiles.",
                ));
                has_error = true;
            }
        } else if decoded.is_empty() {
            out.push(Diagnostic::new(
                file,
                line_no,
                1,
                "non_rectangular_layout",
                DiagnosticSeverity::Error,
                "Layout row cannot be empty.",
                "Remove blank rows from `layout`.",
            ));
            has_error = true;
        } else {
            expected_width = Some(decoded.len());
        }

        decoded_rows.push(decoded);
    }

    let width = expected_width.unwrap_or(0) as u32;
    let height = decoded_rows.len() as u32;

    let mut tiles = Vec::with_capacity((width as usize) * (height as usize));
    let mut entry_positions = Vec::new();
    let named_spawn = format!("spawn:{}", raw.level.entry);
    let mut named_matches = Vec::new();
    let mut player_matches = Vec::new();

    for (row_idx, row_chars) in decoded_rows.iter().enumerate() {
        let line_no = base_line.saturating_add(row_idx as u32);
        for (col_idx, &ch) in row_chars.iter().enumerate() {
            let mut key_buf = [0u8; 4];
            let key = ch.encode_utf8(&mut key_buf);
            let Some(tag) = legend.get(key) else {
                let col_no = (col_idx as u32).saturating_add(1);
                out.push(Diagnostic::new(
                    file,
                    line_no,
                    col_no,
                    "unknown_legend_glyph",
                    DiagnosticSeverity::Error,
                    format!("Glyph '{ch}' is not defined in [legend]."),
                    format!("Add '\"{ch}\" = \"<prefab_or_tile>\"' under [legend] or replace '{ch}' in layout."),
                ));
                has_error = true;
                tiles.push(String::new());
                continue;
            };
            if tag == &named_spawn {
                named_matches.push((col_idx as u32, row_idx as u32));
            }
            if tag == "spawn:player" {
                player_matches.push((col_idx as u32, row_idx as u32));
            }
            tiles.push(tag.clone());
        }
    }

    if !named_matches.is_empty() {
        entry_positions = named_matches;
    } else if raw.level.entry == "spawn_main" {
        entry_positions = player_matches;
    }

    if entry_positions.len() != 1 {
        let (l, c) = find_line_col(source, "entry");
        out.push(Diagnostic::new(
            file,
            l,
            c,
            "invalid_entry_count",
            DiagnosticSeverity::Error,
            format!(
                "Level `{}` must have exactly 1 entry marker for `{}`, found {}.",
                raw.level.id,
                raw.level.entry,
                entry_positions.len()
            ),
            "Place exactly one player/entry spawn glyph matching [level].entry in `layout`.",
        ));
        has_error = true;
    }

    if has_error {
        return None;
    }

    Some(CompiledLevel {
        id: raw.level.id.clone(),
        tile_size: raw.level.tile_size,
        theme: raw.level.theme.clone(),
        width,
        height,
        tiles,
        legend,
        entry: raw.level.entry.clone(),
        exit: raw.level.exit.clone(),
        entry_positions,
        player_clearance_margin: canonicalize_f32(raw.level.player_clearance_margin),
        connections: raw.connections.clone(),
    })
}

/// Validates cross-level `[[connections]]` targets across all compiled levels.
pub(crate) fn validate_level_connections(
    level_sources: &BTreeMap<String, (String, String)>,
    levels: &BTreeMap<String, CompiledLevel>,
    out: &mut Vec<Diagnostic>,
) {
    for (level_id, level) in levels {
        let (file, source) = level_sources
            .get(level_id)
            .map(|(f, s)| (f.as_str(), s.as_str()))
            .unwrap_or(("levels", ""));
        for conn in &level.connections {
            if !levels.contains_key(&conn.target_level) {
                let (line, col) = find_line_col(source, &conn.target_level);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "missing_level_ref",
                    DiagnosticSeverity::Error,
                    format!(
                        "Level `{level_id}` connection `{}` targets unknown level `{}`.",
                        conn.door_id, conn.target_level
                    ),
                    format!(
                        "Add a level file defining id = \"{}\" or update target_level.",
                        conn.target_level
                    ),
                ));
            }
        }
    }
}
