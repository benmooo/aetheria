//! `assets/manifest.toml` content-addressed asset registry and budget validator.

use std::collections::BTreeMap;

use aetheria_math::StateHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col, is_safe_relative_path};
use crate::manifest::ProjectBudgets;

fn default_frame_count() -> u32 {
    1
}

/// Asset manifest (`assets/manifest.toml`).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetManifest {
    /// Optional project color palette constraint.
    #[serde(default)]
    pub palette: Option<PaletteDef>,
    /// Registered assets.
    #[serde(default)]
    pub asset: Vec<AssetEntry>,
}

/// `[palette]` definition inside `assets/manifest.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaletteDef {
    /// Maximum allowed palette color count.
    pub max_colors: u32,
    /// Allowed hexadecimal RGB/RGBA color strings (`#RRGGBB` or `#RRGGBBAA`).
    #[serde(default)]
    pub allowed_hex: Vec<String>,
}

/// `[[asset]]` entry inside `assets/manifest.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetEntry {
    /// Stable asset identifier.
    pub id: String,
    /// Project-relative file path.
    pub path: String,
    /// Asset kind (e.g., `"spritesheet"`, `"texture"`, `"audio"`, `"font"`).
    pub kind: String,
    /// Expected 64-character lowercase `BLAKE3` hex digest.
    pub blake3: String,
    /// Pixel width (0 for non-image assets).
    pub width_px: u32,
    /// Pixel height (0 for non-image assets).
    pub height_px: u32,
    /// Sprite frame count (default `1`).
    #[serde(default = "default_frame_count")]
    pub frame_count: u32,
    /// Expected raw payload byte size.
    pub bytes: u64,
}

impl AssetManifest {
    /// Looks up an [`AssetEntry`] by its stable `id`.
    #[must_use]
    pub fn find_by_id(&self, id: &str) -> Option<&AssetEntry> {
        self.asset.iter().find(|entry| entry.id == id)
    }

    /// Looks up an [`AssetEntry`] by its project-relative `path`.
    #[must_use]
    pub fn find_by_path(&self, path: &str) -> Option<&AssetEntry> {
        self.asset.iter().find(|entry| entry.path == path)
    }

    /// Inserts or replaces an [`AssetEntry`] matched by `id`, then keeps entries sorted canonically.
    pub fn upsert_entry(&mut self, entry: AssetEntry) {
        if let Some(existing) = self.asset.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.asset.push(entry);
        }
        self.sort_canonical();
    }

    /// Sorts `asset` entries deterministically by `(id, path)`.
    pub fn sort_canonical(&mut self) {
        self.asset
            .sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
    }

    /// Serializes this manifest into deterministic canonical TOML (`LF` line endings, sorted entries).
    pub fn to_canonical_toml(&self) -> Result<String, toml::ser::Error> {
        let mut canonical = self.clone();
        canonical.sort_canonical();
        toml::to_string_pretty(&canonical)
    }
}

pub(crate) fn is_valid_hex_color(s: &str) -> bool {
    let Some(hex) = s.strip_prefix('#') else {
        return false;
    };
    (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validates an [`AssetManifest`] against project budgets.
pub fn validate_asset_manifest(
    file: &str,
    source: &str,
    manifest: &AssetManifest,
    budgets: &ProjectBudgets,
    out: &mut Vec<Diagnostic>,
) {
    if let Some(palette) = &manifest.palette {
        if (palette.allowed_hex.len() as u32) > palette.max_colors {
            let (line, col) = find_line_col(source, "allowed_hex");
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "palette_budget_exceeded",
                DiagnosticSeverity::Error,
                format!(
                    "Palette lists {} colors, exceeding max_colors = {}.",
                    palette.allowed_hex.len(),
                    palette.max_colors
                ),
                "Remove extra entries from allowed_hex or increase max_colors.",
            ));
        }
        for hex in &palette.allowed_hex {
            if !is_valid_hex_color(hex) {
                let (line, col) = find_line_col(source, hex);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "invalid_palette_hex",
                    DiagnosticSeverity::Error,
                    format!("Invalid hex color `{hex}` in [palette].allowed_hex."),
                    "Use #RRGGBB or #RRGGBBAA format.",
                ));
            }
        }
    }

    let mut total_bytes: u64 = 0;
    for entry in &manifest.asset {
        let (line, col) = find_line_col(source, &entry.id);
        if !is_safe_relative_path(&entry.path) {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "ERR_PATH_ESCAPE",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` path `{}` escapes the project root.",
                    entry.id, entry.path
                ),
                "Use a relative path within the project root.",
            ));
        }
        if StateHash::from_hex(&entry.blake3).is_err() {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_asset_blake3",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` has invalid BLAKE3 hex digest `{}`.",
                    entry.id, entry.blake3
                ),
                "Provide a 64-character hexadecimal BLAKE3 digest.",
            ));
        }
        if entry.width_px > budgets.max_texture_px || entry.height_px > budgets.max_texture_px {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "asset_dimension_budget_exceeded",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` dimensions {}x{} exceed max_texture_px = {}.",
                    entry.id, entry.width_px, entry.height_px, budgets.max_texture_px
                ),
                "Resize the asset or raise [budgets].max_texture_px in game.toml.",
            ));
        }
        total_bytes = total_bytes.saturating_add(entry.bytes);
    }

    if total_bytes > budgets.max_asset_memory_bytes {
        let (line, col) = find_line_col(source, "bytes");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "asset_memory_budget_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Total asset bytes {total_bytes} exceed max_asset_memory_bytes = {}.",
                budgets.max_asset_memory_bytes
            ),
            "Shrink assets or raise [budgets].max_asset_memory_bytes in game.toml.",
        ));
    }
}

/// Optional content verifier comparing raw asset byte slices passed by a host against
/// declared `blake3` digests and `bytes` lengths in `manifest`.
pub fn verify_asset_bytes(
    manifest: &AssetManifest,
    contents: &BTreeMap<String, Vec<u8>>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for entry in &manifest.asset {
        let Some(bytes) = contents.get(&entry.path) else {
            continue;
        };
        let actual_hash = StateHash::from(blake3::hash(bytes)).to_hex();
        if actual_hash != entry.blake3.to_ascii_lowercase() {
            diagnostics.push(Diagnostic::new(
                "assets/manifest.toml",
                1,
                1,
                "asset_blake3_mismatch",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` digest mismatch: expected {}, got {actual_hash}.",
                    entry.id, entry.blake3
                ),
                "Update blake3 in assets/manifest.toml or restore the expected asset file.",
            ));
        }
        if (bytes.len() as u64) != entry.bytes {
            diagnostics.push(Diagnostic::new(
                "assets/manifest.toml",
                1,
                1,
                "asset_bytes_mismatch",
                DiagnosticSeverity::Error,
                format!(
                    "Asset `{}` size mismatch: expected {} bytes, got {}.",
                    entry.id,
                    entry.bytes,
                    bytes.len()
                ),
                "Update bytes in assets/manifest.toml to match the file size.",
            ));
        }
    }
    diagnostics
}
