//! `asset.ingest` handler (`aetheria_spec::ingest`).

use std::collections::BTreeMap;
use std::path::Path;

use aetheria_spec::ingest::{
    AudioNormMode, DitherMode, IngestConfig, IngestInputFile, NormalHeightMode, PaletteMode,
    ProcessedAsset, SpriteNormalLink, canonicalize_under_root, commit_ingest_outputs_atomic,
    ingest_assets,
};
use aetheria_spec::{AssetManifest, Diagnostic, is_safe_relative_path};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};
use crate::session::decode_base64;

use super::{read_file_bytes, resolve_optional_disk_root};

/// Inline raw file payload supplied to `asset.ingest` (useful for MCP / diskless calls).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestInlineFile {
    /// Optional explicit asset ID (derived from file stem when omitted).
    #[serde(default)]
    pub id: Option<String>,
    /// Project-relative destination path (e.g., `"assets/sprites/hero.png"`).
    pub path: String,
    /// Optional asset kind override (`"spritesheet"`, `"texture"`, `"audio"`, `"normal_map"`).
    #[serde(default)]
    pub kind: Option<String>,
    /// Base64-encoded raw PNG or WAV bytes.
    pub bytes_b64: String,
}

/// Params for `asset.ingest`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestParams {
    /// Project directory root (`ERR_PATH_ESCAPE` enforced on all relative paths).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative input directory to scan for raw `*.png` / `*.wav` files.
    #[serde(default)]
    pub input_dir: Option<String>,
    /// Optional explicit list of project-relative PNG/WAV paths to ingest.
    #[serde(default)]
    pub input_paths: Vec<String>,
    /// Optional inline base64-encoded PNG/WAV inputs.
    #[serde(default)]
    pub inline_files: Option<Vec<AssetIngestInlineFile>>,
    /// Palette mode (`report` default; opt-in `quantize`).
    #[serde(default)]
    pub mode: Option<PaletteMode>,
    /// Dithering kernel when `mode == quantize` (`none` or `bayer4x4`).
    #[serde(default)]
    pub dither: Option<DitherMode>,
    /// Dithering strength in sRGB channel units (`0.0..=64.0`).
    #[serde(default)]
    pub dither_strength: Option<f32>,
    /// Maximum allowed squared CIE76 Lab distance in `report` mode.
    #[serde(default)]
    pub max_palette_distance_sq: Option<f32>,
    /// Minimum alpha (`0..=255`) treating a pixel as opaque.
    #[serde(default)]
    pub alpha_threshold: Option<u8>,
    /// Whether to alpha-trim transparent borders and clear stray semi-transparent pixels.
    #[serde(default)]
    pub alpha_trim: Option<bool>,
    /// Optional sprite grid cell width in pixels.
    #[serde(default)]
    pub cell_w: Option<u32>,
    /// Optional sprite grid cell height in pixels.
    #[serde(default)]
    pub cell_h: Option<u32>,
    /// Whether to synthesize Sobel 2D normal maps (`true` default).
    #[serde(default)]
    pub generate_normals: Option<bool>,
    /// Heightfield source for Sobel normal synthesis (`luminance`, `alpha-bevel`, `hybrid`).
    #[serde(default)]
    pub normal_mode: Option<NormalHeightMode>,
    /// Gradient scale factor controlling normal steepness.
    #[serde(default)]
    pub normal_strength: Option<f32>,
    /// Whether to extract per-frame auto-colliders.
    #[serde(default)]
    pub extract_colliders: Option<bool>,
    /// WAV loudness normalization mode (`none`, `peak`, `rms`).
    #[serde(default)]
    pub audio_norm_mode: Option<AudioNormMode>,
    /// Target peak ceiling in dBFS.
    #[serde(default)]
    pub target_peak_dbfs: Option<f32>,
    /// Target RMS loudness in dBFS (when `audio_norm_mode == rms`).
    #[serde(default)]
    pub target_rms_dbfs: Option<f32>,
    /// Trim leading and trailing silence from WAV files.
    #[serde(default)]
    pub trim_audio_silence: Option<bool>,
    /// Optional inline `assets/manifest.toml` override supplying `[palette]` and existing entries.
    #[serde(default)]
    pub manifest_toml: Option<String>,
    /// When `true`, skip writing outputs atomically to disk.
    #[serde(default)]
    pub dry_run: bool,
}

/// Result for `asset.ingest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestResult {
    /// Per-asset processing summaries sorted canonically by asset `id`.
    pub processed: Vec<ProcessedAsset>,
    /// Sprite ↔ normal-map links emitted/preserved.
    pub normal_links: Vec<SpriteNormalLink>,
    /// Structured ingestion diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Lowercase 64-character `BLAKE3` hex digest of the canonical `assets/manifest.toml`.
    pub manifest_hash: String,
    /// Relative paths committed to disk (empty when `dry_run == true`).
    pub files_written: Vec<String>,
    /// `true` when outputs were computed in memory without touching disk.
    pub dry_run: bool,
}

pub fn handle_asset_ingest(p: AssetIngestParams) -> Result<AssetIngestResult, ProtocolError> {
    let canon_root = resolve_optional_disk_root(p.project_path.as_deref())?;

    // Build ingestion config.
    let mut cfg = IngestConfig::default();
    if let Some(m) = p.mode {
        cfg.palette_mode = m;
    }
    if let Some(d) = p.dither {
        cfg.dither_mode = d;
    }
    if let Some(s) = p.dither_strength {
        cfg.dither_strength = s;
    }
    if let Some(d) = p.max_palette_distance_sq {
        cfg.max_palette_distance_sq = d;
    }
    if let Some(t) = p.alpha_threshold {
        cfg.alpha_threshold = t;
    }
    if let Some(a) = p.alpha_trim {
        cfg.alpha_trim = a;
    }
    cfg.cell_w = p.cell_w;
    cfg.cell_h = p.cell_h;
    if let Some(n) = p.generate_normals {
        cfg.generate_normals = n;
    }
    if let Some(nm) = p.normal_mode {
        cfg.normal_mode = nm;
    }
    if let Some(ns) = p.normal_strength {
        cfg.normal_strength = ns;
    }
    if let Some(ec) = p.extract_colliders {
        cfg.extract_colliders = ec;
    }
    if let Some(am) = p.audio_norm_mode {
        cfg.audio_norm_mode = am;
    }
    if let Some(pk) = p.target_peak_dbfs {
        cfg.target_peak_dbfs = pk;
    }
    if let Some(rms) = p.target_rms_dbfs {
        cfg.target_rms_dbfs = rms;
    }
    if let Some(tr) = p.trim_audio_silence {
        cfg.trim_audio_silence = tr;
    }

    // Gather raw inputs either from inline_files or from sandboxed disk paths.
    let mut inputs: Vec<IngestInputFile> = Vec::new();
    if let Some(inline_files) = p.inline_files {
        for f in inline_files {
            if !is_safe_relative_path(&f.path) || f.path.contains('\0') {
                return Err(ProtocolError::path_escape(format!(
                    "ERR_PATH_ESCAPE: unsafe asset path `{}`",
                    f.path
                )));
            }
            let bytes = decode_base64(&f.bytes_b64).map_err(|msg| {
                ProtocolError::invalid_params(format!("invalid base64 for `{}`: {msg}", f.path))
            })?;
            inputs.push(IngestInputFile {
                id: f.id,
                path: f.path,
                kind: f.kind,
                bytes,
            });
        }
    } else if let Some(ref root) = canon_root {
        let mut rel_paths: Vec<String> = Vec::new();
        if !p.input_paths.is_empty() {
            for rel in &p.input_paths {
                let _ = canonicalize_under_root(root, rel).map_err(map_ingest_err)?;
                rel_paths.push(rel.replace('\\', "/"));
            }
        } else {
            let scan_rel = p.input_dir.as_deref().unwrap_or("assets");
            let scan_dir = canonicalize_under_root(root, scan_rel).map_err(map_ingest_err)?;
            if scan_dir.is_dir() {
                collect_asset_files_recursive(root, &scan_dir, &mut rel_paths)?;
            } else {
                return Err(ProtocolError::invalid_params(format!(
                    "asset input directory `{scan_rel}` not found inside `{}`",
                    root.display()
                )));
            }
        }
        rel_paths.sort();
        rel_paths.dedup();
        for rel in rel_paths {
            let resolved = canonicalize_under_root(root, &rel).map_err(map_ingest_err)?;
            let bytes = read_file_bytes(&resolved)?;
            inputs.push(IngestInputFile {
                id: None,
                path: rel,
                kind: None,
                bytes,
            });
        }
    } else {
        return Err(ProtocolError::invalid_params(
            "asset.ingest requires either a disk `project_path` or `inline_files`",
        ));
    }

    // Load existing manifest (inline override or disk).
    let existing_manifest: AssetManifest = if let Some(ref man_src) = p.manifest_toml {
        toml::from_str(man_src).map_err(|e| {
            ProtocolError::new(
                ErrorCode::ErrSpecValidation,
                format!("failed parsing inline manifest_toml: {e}"),
            )
        })?
    } else if let Some(ref root) = canon_root {
        let man_path =
            canonicalize_under_root(root, "assets/manifest.toml").map_err(map_ingest_err)?;
        if man_path.is_file() {
            let raw = std::fs::read_to_string(&man_path).map_err(|e| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("failed reading manifest: {e}"),
                )
            })?;
            toml::from_str(&raw).map_err(|e| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    format!("failed parsing assets/manifest.toml: {e}"),
                )
            })?
        } else {
            AssetManifest::default()
        }
    } else {
        AssetManifest::default()
    };

    // Load existing sprite TOML descriptors so animation clips are preserved.
    let mut existing_sprites = BTreeMap::new();
    if let Some(ref root) = canon_root {
        let sprites_dir =
            canonicalize_under_root(root, "assets/sprites").map_err(map_ingest_err)?;
        if sprites_dir.is_dir() {
            let entries = std::fs::read_dir(&sprites_dir).map_err(|e| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("failed reading assets/sprites: {e}"),
                )
            })?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("toml")
                    && let Ok(rel) = path.strip_prefix(root)
                    && let Ok(content) = std::fs::read_to_string(&path)
                {
                    existing_sprites.insert(rel.to_string_lossy().replace('\\', "/"), content);
                }
            }
        }
    }

    let output = ingest_assets(&inputs, &existing_manifest, &existing_sprites, &cfg)
        .map_err(map_ingest_err)?;

    let mut files_written = Vec::new();
    if !p.dry_run
        && let Some(ref root) = canon_root
    {
        let written_paths = commit_ingest_outputs_atomic(root, &output).map_err(map_ingest_err)?;
        for full in written_paths {
            let rel = full
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| full.display().to_string());
            files_written.push(rel);
        }
        files_written.sort();
    }

    Ok(AssetIngestResult {
        processed: output.processed,
        normal_links: output.normal_links,
        diagnostics: output.diagnostics,
        manifest_hash: output.manifest_hash.to_hex(),
        files_written,
        dry_run: p.dry_run || canon_root.is_none(),
    })
}

pub(super) fn map_ingest_err(err: aetheria_spec::ingest::IngestError) -> ProtocolError {
    match err.code() {
        "ERR_PATH_ESCAPE" => ProtocolError::path_escape(err.to_string()),
        "ERR_INVALID_PNG" | "ERR_INVALID_WAV" | "ERR_INVALID_INGEST_CONFIG" => {
            ProtocolError::invalid_params(err.to_string())
        }
        _ => ProtocolError::new(ErrorCode::ErrInternal, err.to_string()),
    }
}

fn collect_asset_files_recursive(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
) -> Result<(), ProtocolError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir failed: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir entry: {e}")))?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_asset_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
            if matches!(ext.as_deref(), Some("png" | "wav")) {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| ProtocolError::path_escape("asset path escaped root"))?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    Ok(())
}
