//! In-memory deterministic asset ingestion pipeline orchestration.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{StateHash, canonicalize_f32};

use crate::assets::{AssetEntry, AssetManifest};
use crate::diagnostic::{Diagnostic, DiagnosticSeverity};
use crate::guardrails::decode_png_rgba;
use crate::sprites::{SpriteDef, SpriteSheetSpec, canonicalize_sprite_sheet, parse_sprite_sheet};

use super::audio::{RIFF_TAG, WAVE_TAG, decode_wav, encode_wav_pcm16, process_wav};
use super::collider::extract_frame_colliders;
use super::config::{
    IngestConfig, IngestError, IngestInputFile, IngestOutput, PaletteMode, ProcessedAsset,
    SpriteNormalLink, validate_path_safe,
};
use super::image_ops::{alpha_trim_and_slice, encode_png_rgba};
use super::normal_map::synthesize_normal_map;
use super::palette::check_or_quantize_palette;

/// PNG file signature bytes.
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn derive_asset_id(path: &str) -> String {
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
    let mut id = String::with_capacity(stem.len());
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            id.push(ch.to_ascii_lowercase());
        } else {
            id.push('_');
        }
    }
    if id.is_empty() {
        "asset".to_string()
    } else {
        id
    }
}

fn is_normal_override_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with("_n.png")
}

fn normal_path_for(albedo_path: &str) -> String {
    if let Some(stem) = albedo_path.strip_suffix(".png") {
        format!("{stem}_n.png")
    } else if let Some(stem) = albedo_path.strip_suffix(".PNG") {
        format!("{stem}_n.png")
    } else {
        format!("{albedo_path}_n.png")
    }
}

fn is_wav_bytes(path: &str, bytes: &[u8]) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".wav")
        || (bytes.len() >= 12 && &bytes[0..4] == RIFF_TAG && &bytes[8..12] == WAVE_TAG)
}

fn is_png_bytes(path: &str, bytes: &[u8]) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png") || bytes.starts_with(PNG_MAGIC)
}

/// Runs the deterministic offline CPU ingestion pipeline in memory (`wasm32`-clean).
///
/// - `inputs`: raw PNG/WAV files (may include artist-authored `*_n.png` overrides).
/// - `existing_manifest`: starting `assets/manifest.toml` (supplies `[palette]` and existing entries).
/// - `existing_sprites`: optional existing `assets/sprites/*.toml` contents keyed by relative path
///   so existing animation clips are preserved when normal-map links are updated.
/// - `config`: pipeline flags and project budgets.
pub fn ingest_assets(
    inputs: &[IngestInputFile],
    existing_manifest: &AssetManifest,
    existing_sprites: &BTreeMap<String, String>,
    config: &IngestConfig,
) -> Result<IngestOutput, IngestError> {
    if config.budgets.max_texture_px == 0 {
        return Err(IngestError::InvalidConfig(
            "budgets.max_texture_px must be > 0".to_string(),
        ));
    }
    if config.budgets.max_asset_memory_bytes == 0 {
        return Err(IngestError::InvalidConfig(
            "budgets.max_asset_memory_bytes must be > 0".to_string(),
        ));
    }

    // Validate all input paths up front (fail-closed ERR_PATH_ESCAPE).
    for input in inputs {
        validate_path_safe(&input.path)?;
    }
    for sprite_path in existing_sprites.keys() {
        validate_path_safe(sprite_path)?;
    }

    // Sort inputs canonically by destination path for order-independent determinism.
    let mut ordered: Vec<&IngestInputFile> = inputs.iter().collect();
    ordered.sort_by(|a, b| a.path.cmp(&b.path));

    // Index artist-authored `*_n.png` overrides by normalized path.
    let mut normal_overrides: BTreeMap<String, &IngestInputFile> = BTreeMap::new();
    for &inp in &ordered {
        if is_normal_override_path(&inp.path) {
            normal_overrides.insert(inp.path.clone(), inp);
        }
    }

    let mut manifest = existing_manifest.clone();
    let mut out_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut processed: Vec<ProcessedAsset> = Vec::new();
    let mut normal_links: Vec<SpriteNormalLink> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut consumed_overrides: BTreeSet<String> = BTreeSet::new();

    for &inp in &ordered {
        if is_normal_override_path(&inp.path) {
            // Overrides are processed alongside their matching albedo sprite below.
            continue;
        }

        let id = inp.id.clone().unwrap_or_else(|| derive_asset_id(&inp.path));

        if is_png_bytes(&inp.path, &inp.bytes) {
            let decoded = decode_png_rgba(&inp.bytes).map_err(IngestError::InvalidPng)?;

            // 1. Alpha-trim & grid slice.
            let mut sheet = alpha_trim_and_slice(
                &decoded,
                config.alpha_threshold,
                config.alpha_trim,
                config.cell_w,
                config.cell_h,
            )?;

            // 2. CIE76 Lab palette check / quantization.
            let palette_stats = manifest.palette.as_ref().map(|pal| {
                check_or_quantize_palette(
                    &inp.path,
                    &id,
                    &mut sheet.image,
                    pal,
                    config.alpha_threshold,
                    config.max_palette_distance_sq,
                    config.palette_mode,
                    config.dither_mode,
                    config.dither_strength,
                    &mut diagnostics,
                )
            });

            // Refresh sliced frames if quantization modified sheet pixels.
            if matches!(config.palette_mode, PaletteMode::Quantize) {
                for frame in &mut sheet.frames {
                    for y in 0..frame.height {
                        let src_start =
                            (((frame.y + y) * sheet.image.width + frame.x) * 4) as usize;
                        let dst_start = ((y * frame.width) * 4) as usize;
                        let row_bytes = (frame.width as usize) * 4;
                        frame.image.rgba[dst_start..dst_start + row_bytes]
                            .copy_from_slice(&sheet.image.rgba[src_start..src_start + row_bytes]);
                    }
                }
            }

            // Enforce dimension budget.
            if sheet.image.width > config.budgets.max_texture_px
                || sheet.image.height > config.budgets.max_texture_px
            {
                diagnostics.push(Diagnostic::new(
                    inp.path.clone(),
                    1,
                    1,
                    "asset_dimension_budget_exceeded",
                    DiagnosticSeverity::Error,
                    format!(
                        "Asset `{id}` dimensions {}x{} exceed max_texture_px = {}.",
                        sheet.image.width, sheet.image.height, config.budgets.max_texture_px
                    ),
                    "Resize the image or raise [budgets].max_texture_px in game.toml.",
                ));
            }

            let png_bytes = encode_png_rgba(&sheet.image)?;
            let hash_hex = StateHash::from(blake3::hash(&png_bytes)).to_hex();
            let frame_count = sheet.frames.len() as u32;
            let kind = inp.kind.clone().unwrap_or_else(|| {
                if frame_count > 1 {
                    "spritesheet".to_string()
                } else {
                    "texture".to_string()
                }
            });

            manifest.upsert_entry(AssetEntry {
                id: id.clone(),
                path: inp.path.clone(),
                kind: kind.clone(),
                blake3: hash_hex.clone(),
                width_px: sheet.image.width,
                height_px: sheet.image.height,
                frame_count,
                bytes: png_bytes.len() as u64,
            });
            out_files.insert(inp.path.clone(), png_bytes.clone());

            // 3. Extract per-frame auto-colliders.
            let colliders = if config.extract_colliders {
                extract_frame_colliders(
                    &id,
                    &sheet,
                    config.alpha_threshold,
                    config.budgets.max_collider_vertices as usize,
                )
            } else {
                Vec::new()
            };

            // 4. Normal-map override or Sobel synthesis + sprite TOML linking.
            let norm_path = normal_path_for(&inp.path);
            let mut linked_normal_id: Option<String> = None;
            let mut normal_overridden = false;

            if let Some(&override_inp) = normal_overrides.get(&norm_path) {
                consumed_overrides.insert(norm_path.clone());
                let ov_img =
                    decode_png_rgba(&override_inp.bytes).map_err(IngestError::InvalidPng)?;
                if ov_img.width != sheet.image.width || ov_img.height != sheet.image.height {
                    diagnostics.push(Diagnostic::new(
                        norm_path.clone(),
                        1,
                        1,
                        "sprite_map_dimension_mismatch",
                        DiagnosticSeverity::Error,
                        format!(
                            "Artist normal override `{norm_path}` ({}x{}) does not match albedo `{}` ({}x{}).",
                            ov_img.width, ov_img.height, id, sheet.image.width, sheet.image.height
                        ),
                        "Export the artist *_n.png normal map at the same dimensions as the trimmed albedo sheet.",
                    ));
                }
                let ov_bytes = encode_png_rgba(&ov_img)?;
                let ov_hash = StateHash::from(blake3::hash(&ov_bytes)).to_hex();
                let ov_id = override_inp
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("{id}_normal"));
                manifest.upsert_entry(AssetEntry {
                    id: ov_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: ov_hash.clone(),
                    width_px: ov_img.width,
                    height_px: ov_img.height,
                    frame_count,
                    bytes: ov_bytes.len() as u64,
                });
                out_files.insert(norm_path.clone(), ov_bytes.clone());
                processed.push(ProcessedAsset {
                    id: ov_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: ov_hash,
                    bytes: ov_bytes.len() as u64,
                    width_px: ov_img.width,
                    height_px: ov_img.height,
                    frame_count,
                    normal_map_id: None,
                    normal_overridden: true,
                    cleared_stray_pixels: 0,
                    palette_stats: None,
                    colliders: Vec::new(),
                    audio_stats: None,
                });
                linked_normal_id = Some(ov_id);
                normal_overridden = true;
            } else if config.generate_normals {
                let norm_img = synthesize_normal_map(
                    &sheet.image,
                    config.normal_mode,
                    config.normal_strength,
                    config.alpha_threshold,
                    config.bevel_weight,
                    config.bevel_radius,
                );
                let norm_bytes = encode_png_rgba(&norm_img)?;
                let norm_hash = StateHash::from(blake3::hash(&norm_bytes)).to_hex();
                let norm_id = format!("{id}_normal");
                manifest.upsert_entry(AssetEntry {
                    id: norm_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: norm_hash.clone(),
                    width_px: norm_img.width,
                    height_px: norm_img.height,
                    frame_count,
                    bytes: norm_bytes.len() as u64,
                });
                out_files.insert(norm_path.clone(), norm_bytes.clone());
                processed.push(ProcessedAsset {
                    id: norm_id.clone(),
                    path: norm_path.clone(),
                    kind: "normal_map".to_string(),
                    blake3: norm_hash,
                    bytes: norm_bytes.len() as u64,
                    width_px: norm_img.width,
                    height_px: norm_img.height,
                    frame_count,
                    normal_map_id: None,
                    normal_overridden: false,
                    cleared_stray_pixels: 0,
                    palette_stats: None,
                    colliders: Vec::new(),
                    audio_stats: None,
                });
                linked_normal_id = Some(norm_id);
            }

            if let Some(ref norm_id) = linked_normal_id {
                let sprite_spec_path = format!("assets/sprites/{id}.toml");
                validate_path_safe(&sprite_spec_path)?;

                let mut sprite_spec = existing_sprites
                    .get(&sprite_spec_path)
                    .and_then(|src| parse_sprite_sheet(src).ok())
                    .unwrap_or_else(|| SpriteSheetSpec {
                        sprite: SpriteDef {
                            id: id.clone(),
                            texture: id.clone(),
                            normal_map: Some(norm_id.clone()),
                            emissive_map: None,
                            cell_w: sheet.cell_w,
                            cell_h: sheet.cell_h,
                            pivot_x: canonicalize_f32((sheet.cell_w as f32) * 0.5),
                            pivot_y: canonicalize_f32((sheet.cell_h as f32) * 0.5),
                        },
                        clips: BTreeMap::new(),
                    });
                sprite_spec.sprite.texture = id.clone();
                sprite_spec.sprite.normal_map = Some(norm_id.clone());
                sprite_spec.sprite.cell_w = sheet.cell_w;
                sprite_spec.sprite.cell_h = sheet.cell_h;
                canonicalize_sprite_sheet(&mut sprite_spec);

                let sprite_toml = toml::to_string_pretty(&sprite_spec)
                    .map_err(|e| IngestError::Serialize(e.to_string()))?;
                out_files.insert(sprite_spec_path.clone(), sprite_toml.into_bytes());

                normal_links.push(SpriteNormalLink {
                    sprite_id: id.clone(),
                    texture_id: id.clone(),
                    normal_map_id: norm_id.clone(),
                    normal_map_path: norm_path,
                    sprite_spec_path,
                    synthesized: !normal_overridden,
                });
            }

            processed.push(ProcessedAsset {
                id,
                path: inp.path.clone(),
                kind,
                blake3: hash_hex,
                bytes: png_bytes.len() as u64,
                width_px: sheet.image.width,
                height_px: sheet.image.height,
                frame_count,
                normal_map_id: linked_normal_id,
                normal_overridden,
                cleared_stray_pixels: sheet.cleared_stray_pixels,
                palette_stats,
                colliders,
                audio_stats: None,
            });
        } else if is_wav_bytes(&inp.path, &inp.bytes) {
            let decoded = decode_wav(&inp.bytes)?;
            let (norm_wav, audio_stats) = process_wav(
                &decoded,
                config.trim_audio_silence,
                config.silence_threshold,
                config.silence_pad_frames,
                config.audio_norm_mode,
                config.target_peak_dbfs,
                config.target_rms_dbfs,
            );
            if audio_stats.frames_after == 0 {
                diagnostics.push(Diagnostic::new(
                    inp.path.clone(),
                    1,
                    1,
                    "audio_all_silent",
                    DiagnosticSeverity::Warn,
                    format!("Audio asset `{id}` contained only samples below silence threshold."),
                    "Check source recording or lower silence_threshold.",
                ));
            }
            let wav_bytes = encode_wav_pcm16(&norm_wav)?;
            let hash_hex = StateHash::from(blake3::hash(&wav_bytes)).to_hex();
            let kind = inp.kind.clone().unwrap_or_else(|| "audio".to_string());

            manifest.upsert_entry(AssetEntry {
                id: id.clone(),
                path: inp.path.clone(),
                kind: kind.clone(),
                blake3: hash_hex.clone(),
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                bytes: wav_bytes.len() as u64,
            });
            out_files.insert(inp.path.clone(), wav_bytes.clone());
            processed.push(ProcessedAsset {
                id,
                path: inp.path.clone(),
                kind,
                blake3: hash_hex,
                bytes: wav_bytes.len() as u64,
                width_px: 0,
                height_px: 0,
                frame_count: 1,
                normal_map_id: None,
                normal_overridden: false,
                cleared_stray_pixels: 0,
                palette_stats: None,
                colliders: Vec::new(),
                audio_stats: Some(audio_stats),
            });
        } else {
            diagnostics.push(Diagnostic::new(
                inp.path.clone(),
                1,
                1,
                "unsupported_asset_format",
                DiagnosticSeverity::Error,
                format!(
                    "Unsupported asset format at `{}` (expected PNG or WAV).",
                    inp.path
                ),
                "Provide 8-bit PNG images or PCM/float RIFF/WAVE audio files.",
            ));
        }
    }

    // Preserve any standalone artist `*_n.png` overrides that had no matching albedo in this batch.
    for (ov_path, &ov_inp) in &normal_overrides {
        if consumed_overrides.contains(ov_path) {
            continue;
        }
        let ov_img = decode_png_rgba(&ov_inp.bytes).map_err(IngestError::InvalidPng)?;
        let ov_bytes = encode_png_rgba(&ov_img)?;
        let ov_hash = StateHash::from(blake3::hash(&ov_bytes)).to_hex();
        let ov_id = ov_inp
            .id
            .clone()
            .unwrap_or_else(|| derive_asset_id(ov_path));
        manifest.upsert_entry(AssetEntry {
            id: ov_id.clone(),
            path: ov_path.clone(),
            kind: "normal_map".to_string(),
            blake3: ov_hash.clone(),
            width_px: ov_img.width,
            height_px: ov_img.height,
            frame_count: 1,
            bytes: ov_bytes.len() as u64,
        });
        out_files.insert(ov_path.clone(), ov_bytes.clone());
        processed.push(ProcessedAsset {
            id: ov_id,
            path: ov_path.clone(),
            kind: "normal_map".to_string(),
            blake3: ov_hash,
            bytes: ov_bytes.len() as u64,
            width_px: ov_img.width,
            height_px: ov_img.height,
            frame_count: 1,
            normal_map_id: None,
            normal_overridden: true,
            cleared_stray_pixels: 0,
            palette_stats: None,
            colliders: Vec::new(),
            audio_stats: None,
        });
    }

    // Enforce aggregate asset memory budget from game.toml.
    let total_bytes: u64 = manifest
        .asset
        .iter()
        .fold(0u64, |acc, e| acc.saturating_add(e.bytes));
    if total_bytes > config.budgets.max_asset_memory_bytes {
        diagnostics.push(Diagnostic::new(
            "assets/manifest.toml",
            1,
            1,
            "asset_memory_budget_exceeded",
            DiagnosticSeverity::Error,
            format!(
                "Total asset bytes {total_bytes} exceed max_asset_memory_bytes = {}.",
                config.budgets.max_asset_memory_bytes
            ),
            "Optimize asset sizes or raise [budgets].max_asset_memory_bytes in game.toml.",
        ));
    }

    manifest.sort_canonical();
    processed.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.path.cmp(&b.path)));
    normal_links.sort_by(|a, b| a.sprite_id.cmp(&b.sprite_id));
    diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

    let manifest_toml = manifest
        .to_canonical_toml()
        .map_err(|e| IngestError::Serialize(e.to_string()))?;
    let manifest_hash = StateHash::from(blake3::hash(manifest_toml.as_bytes()));
    out_files.insert(
        "assets/manifest.toml".to_string(),
        manifest_toml.as_bytes().to_vec(),
    );

    Ok(IngestOutput {
        files: out_files,
        processed,
        normal_links,
        manifest,
        manifest_toml,
        manifest_hash,
        diagnostics,
    })
}
