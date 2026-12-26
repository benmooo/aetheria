//! Unit and integration tests for the deterministic H6 asset ingestion pipeline (`asset.ingest`).

use std::collections::BTreeMap;

use aetheria_math::sin_f64;
use schemars::schema_for;

use crate::assets::{AssetManifest, PaletteDef};
use crate::guardrails::{Rgb8, RgbaImage, decode_png_rgba};
use crate::ingest::{
    AudioNormMode, DitherMode, IngestConfig, IngestError, IngestInputFile, NormalHeightMode,
    PaletteMode, WavData, alpha_trim_and_slice, check_or_quantize_palette, cie76_delta_e,
    decode_wav, encode_png_rgba, encode_wav_pcm16, extract_frame_colliders, ingest_assets,
    process_wav, rgb_to_lab, synthesize_normal_map,
};
use crate::manifest::ProjectBudgets;
use crate::sprites::parse_sprite_sheet;

fn sample_palette() -> PaletteDef {
    PaletteDef {
        max_colors: 8,
        allowed_hex: vec![
            "#0f172a".to_string(),
            "#334155".to_string(),
            "#e2e8f0".to_string(),
            "#ef4444".to_string(),
            "#22c55e".to_string(),
            "#38bdf8".to_string(),
        ],
    }
}

fn make_circle_sprite(w: u32, h: u32, cx: i32, cy: i32, r: i32, fill: [u8; 4]) -> RgbaImage {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let dx = x - cx;
            let dy = y - cy;
            if dx * dx + dy * dy <= r * r {
                let idx = ((y as u32 * w + x as u32) * 4) as usize;
                rgba[idx..idx + 4].copy_from_slice(&fill);
            }
        }
    }
    RgbaImage {
        width: w,
        height: h,
        rgba,
    }
}

fn make_sine_wav(
    sample_rate: u32,
    lead_silence: usize,
    tone_len: usize,
    trail_silence: usize,
    amp: f32,
) -> Vec<u8> {
    let mut samples = Vec::with_capacity(lead_silence + tone_len + trail_silence);
    samples.extend(std::iter::repeat_n(0.0_f32, lead_silence));
    let two_pi = core::f64::consts::TAU;
    for i in 0..tone_len {
        let t = i as f64 / sample_rate as f64;
        samples.push((sin_f64(two_pi * 440.0 * t) * amp as f64) as f32);
    }
    samples.extend(std::iter::repeat_n(0.0_f32, trail_silence));
    let wav = WavData {
        sample_rate,
        channels: 1,
        samples,
    };
    encode_wav_pcm16(&wav).expect("encode sine wav")
}

fn make_raw_wav_pcm8(sample_rate: u32, samples: &[u8]) -> Vec<u8> {
    let data_bytes = samples.len() as u32;
    let riff_size = 36 + data_bytes;
    let mut out = Vec::with_capacity(44 + samples.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.extend_from_slice(samples);
    out
}

fn make_raw_wav_pcm24(sample_rate: u32, samples_i24: &[i32]) -> Vec<u8> {
    let data_bytes = (samples_i24.len() * 3) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 3;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples_i24 {
        let le = s.to_le_bytes();
        out.extend_from_slice(&le[..3]);
    }
    out
}

fn make_raw_wav_float32(sample_rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 4) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 4;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[test]
fn cie76_lab_reference_values_and_distance() {
    let black = rgb_to_lab(Rgb8::new(0, 0, 0));
    let white = rgb_to_lab(Rgb8::new(255, 255, 255));
    assert!(black.l.abs() < 1e-4);
    assert!((white.l - 100.0).abs() < 1e-2);
    assert!(white.a.abs() < 1e-2);
    assert!(white.b.abs() < 1e-2);
    assert!((cie76_delta_e(black, white) - 100.0).abs() < 1e-2);
    assert_eq!(cie76_delta_e(white, white), 0.0);

    // Pure red has high +a, pure green has negative -a.
    let red = rgb_to_lab(Rgb8::new(255, 0, 0));
    let green = rgb_to_lab(Rgb8::new(0, 255, 0));
    assert!(red.a > 70.0);
    assert!(green.a < -70.0);
    assert!(cie76_delta_e(red, green) > 150.0);
}

#[test]
fn alpha_trim_cleans_stray_pixels_and_slices_grid() {
    // 16x8 sheet containing 2 cells (8x8 each), with stray semi-transparent pixels.
    let mut rgba = vec![0u8; 16 * 8 * 4];
    // Stray low-alpha pixel with nonzero RGB (alpha = 5 < 16).
    rgba[0..4].copy_from_slice(&[255, 128, 64, 5]);
    // Solid pixel in cell 0 at (3, 3).
    let i0 = ((3 * 16 + 3) * 4) as usize;
    rgba[i0..i0 + 4].copy_from_slice(&[56, 189, 248, 255]);
    // Solid pixel in cell 1 at (12, 4).
    let i1 = ((4 * 16 + 12) * 4) as usize;
    rgba[i1..i1 + 4].copy_from_slice(&[239, 68, 68, 255]);

    let src = RgbaImage {
        width: 16,
        height: 8,
        rgba,
    };
    let sheet = alpha_trim_and_slice(&src, 16, true, Some(8), Some(8)).expect("slice sheet");
    assert_eq!(sheet.cols, 2);
    assert_eq!(sheet.rows, 1);
    assert_eq!(sheet.frames.len(), 2);
    assert_eq!(sheet.cleared_stray_pixels, 1);
    assert_eq!(&sheet.image.rgba[0..4], &[0, 0, 0, 0]);

    // Extract tight AABB colliders for both frames.
    let colliders = extract_frame_colliders("hero", &sheet, 16, 16);
    assert_eq!(colliders.len(), 2);
    assert!(
        colliders[0]
            .toml_snippet
            .contains("[colliders.hero.frame_0]")
    );
    assert!(
        colliders[1]
            .toml_snippet
            .contains("[colliders.hero.frame_1]")
    );
    // Each TOML snippet must be valid parseable TOML.
    for fc in &colliders {
        let parsed: toml::Value = toml::from_str(&fc.toml_snippet).expect("valid collider TOML");
        assert!(parsed.get("colliders").is_some());
    }

    // Without grid slicing, tight trim crops around the two solid pixels (x: 3..=12, y: 3..=4).
    let tight = alpha_trim_and_slice(&src, 16, true, None, None).expect("tight trim");
    assert_eq!(tight.image.width, 10);
    assert_eq!(tight.image.height, 2);
    assert_eq!(tight.trim_left, 3);
    assert_eq!(tight.trim_top, 3);
}

#[test]
fn palette_report_is_non_destructive_and_quantize_snaps_with_and_without_dither() {
    let palette = sample_palette();
    // 4x4 gradient with off-palette mid-tone blue/slate colors.
    let mut img_rgba = Vec::with_capacity(4 * 4 * 4);
    for y in 0..4u8 {
        for x in 0..4u8 {
            img_rgba.extend_from_slice(&[40 + x * 40, 80 + y * 30, 180, 255]);
        }
    }
    let original = RgbaImage {
        width: 4,
        height: 4,
        rgba: img_rgba,
    };

    // Report mode: non-destructive + emits Lab outlier warnings.
    let mut report_img = original.clone();
    let mut diags = Vec::new();
    let stats_r = check_or_quantize_palette(
        "sprite.png",
        "sprite",
        &mut report_img,
        &palette,
        16,
        1.0,
        PaletteMode::Report,
        DitherMode::None,
        16.0,
        &mut diags,
    );
    assert_eq!(report_img, original);
    assert!(stats_r.outlier_pixels > 0);
    assert_eq!(stats_r.quantized_pixels, 0);
    assert!(diags.iter().any(|d| d.rule_id == "palette_lab_outlier"));

    let allowed_set: Vec<Rgb8> = palette
        .allowed_hex
        .iter()
        .filter_map(|s| Rgb8::parse_hex(s))
        .collect();

    // Quantize without dithering: every opaque pixel must match an allowed swatch exactly.
    let mut q_none = original.clone();
    let mut d_none = Vec::new();
    let stats_qn = check_or_quantize_palette(
        "sprite.png",
        "sprite",
        &mut q_none,
        &palette,
        16,
        0.0,
        PaletteMode::Quantize,
        DitherMode::None,
        16.0,
        &mut d_none,
    );
    assert!(stats_qn.quantized_pixels > 0);
    for px in q_none.rgba.as_chunks::<4>().0 {
        assert!(allowed_set.contains(&Rgb8::new(px[0], px[1], px[2])));
    }

    // Quantize with deterministic Bayer 4x4 dithering.
    let mut q_bayer_a = original.clone();
    let mut q_bayer_b = original;
    let mut d_ba = Vec::new();
    let mut d_bb = Vec::new();
    check_or_quantize_palette(
        "sprite.png",
        "sprite",
        &mut q_bayer_a,
        &palette,
        16,
        0.0,
        PaletteMode::Quantize,
        DitherMode::Bayer4x4,
        24.0,
        &mut d_ba,
    );
    check_or_quantize_palette(
        "sprite.png",
        "sprite",
        &mut q_bayer_b,
        &palette,
        16,
        0.0,
        PaletteMode::Quantize,
        DitherMode::Bayer4x4,
        24.0,
        &mut d_bb,
    );
    assert_eq!(q_bayer_a, q_bayer_b);
    for px in q_bayer_a.rgba.as_chunks::<4>().0 {
        assert!(allowed_set.contains(&Rgb8::new(px[0], px[1], px[2])));
    }
}

#[test]
fn sobel_normal_map_modes_and_tangent_orientation_match_lighting_2d() {
    let disc = make_circle_sprite(17, 17, 8, 8, 6, [180, 180, 180, 255]);

    for mode in [
        NormalHeightMode::Luminance,
        NormalHeightMode::AlphaBevel,
        NormalHeightMode::Hybrid,
    ] {
        let norm = synthesize_normal_map(&disc, mode, 2.0, 16, 0.5, 4);
        assert_eq!(norm.width, 17);
        assert_eq!(norm.height, 17);

        // Center of flat-colored disc has neutral normal (128, 128, 255).
        let center_idx = ((8 * 17 + 8) * 4) as usize;
        assert_eq!(
            &norm.rgba[center_idx..center_idx + 4],
            &[128, 128, 255, 255]
        );

        // Transparent corner stays neutral with alpha 0.
        assert_eq!(&norm.rgba[0..4], &[128, 128, 255, 0]);

        // Left edge of disc tilts LEFT (nx < 0 => R < 128).
        let left_idx = ((8 * 17 + 2) * 4) as usize;
        assert!(
            norm.rgba[left_idx] < 128,
            "mode={mode:?} left R={}",
            norm.rgba[left_idx]
        );

        // Right edge of disc tilts RIGHT (nx > 0 => R > 128).
        let right_idx = ((8 * 17 + 14) * 4) as usize;
        assert!(
            norm.rgba[right_idx] > 128,
            "mode={mode:?} right R={}",
            norm.rgba[right_idx]
        );

        // Top edge of disc tilts UP (+Y up => G > 128, matching lighting_2d.wgsl).
        let top_idx = ((2 * 17 + 8) * 4) as usize;
        assert!(
            norm.rgba[top_idx + 1] > 128,
            "mode={mode:?} top G={}",
            norm.rgba[top_idx + 1]
        );

        // Bottom edge of disc tilts DOWN (-Y up => G < 128).
        let bot_idx = ((14 * 17 + 8) * 4) as usize;
        assert!(
            norm.rgba[bot_idx + 1] < 128,
            "mode={mode:?} bot G={}",
            norm.rgba[bot_idx + 1]
        );
    }
}

#[test]
fn wav_decodes_all_pcm_formats_trims_silence_and_normalizes_peak_and_rms() {
    // Decode PCM 8-bit, 24-bit, and float32.
    let pcm8 = decode_wav(&make_raw_wav_pcm8(16_000, &[128, 255, 0])).expect("pcm8");
    assert_eq!(pcm8.samples.len(), 3);
    assert!(pcm8.samples[0].abs() < 1e-3);
    assert!(pcm8.samples[1] > 0.98);
    assert!(pcm8.samples[2] <= -0.99);

    let pcm24 =
        decode_wav(&make_raw_wav_pcm24(16_000, &[0, 4_194_304, -4_194_304])).expect("pcm24");
    assert!((pcm24.samples[1] - 0.5).abs() < 1e-4);
    assert!((pcm24.samples[2] + 0.5).abs() < 1e-4);

    let f32w = decode_wav(&make_raw_wav_float32(16_000, &[0.0, 0.25, -0.5])).expect("float32");
    assert!((f32w.samples[2] + 0.5).abs() < 1e-6);

    // Malformed WAV rejected cleanly.
    assert!(matches!(
        decode_wav(b"not a wav"),
        Err(IngestError::InvalidWav(_))
    ));

    // Trim silence + peak normalize.
    let raw_bytes = make_sine_wav(16_000, 120, 400, 80, 0.2);
    let wav = decode_wav(&raw_bytes).expect("decode sine");
    let (peak_wav, peak_stats) =
        process_wav(&wav, true, 0.005, 0, AudioNormMode::Peak, -1.0, -18.0);
    assert_eq!(peak_stats.frames_before, 600);
    assert!(peak_stats.trimmed_leading_frames >= 119);
    assert!(peak_stats.trimmed_trailing_frames >= 79);
    assert!((peak_stats.peak_dbfs_after + 1.0).abs() < 0.2);
    assert_eq!(peak_wav.sample_rate, 16_000);

    // RMS normalize boosts quiet signal while respecting peak ceiling.
    let (rms_wav, rms_stats) = process_wav(&wav, true, 0.005, 0, AudioNormMode::Rms, -1.0, -6.0);
    assert!(rms_stats.gain_applied > 1.0);
    assert!(rms_stats.peak_dbfs_after <= -0.95);
    let roundtrip = decode_wav(&encode_wav_pcm16(&rms_wav).expect("re-encode")).expect("re-decode");
    assert_eq!(roundtrip.samples.len(), rms_wav.samples.len());
}

#[test]
fn ingest_assets_is_byte_identical_across_double_runs_and_respects_overrides_and_budgets() {
    let manifest = AssetManifest {
        palette: Some(sample_palette()),
        asset: Vec::new(),
    };

    // Build a 16x8 two-frame spritesheet.
    let mut sheet_rgba = vec![0u8; 16 * 8 * 4];
    for y in 2..6u32 {
        for x in 2..6u32 {
            let i0 = ((y * 16 + x) * 4) as usize;
            sheet_rgba[i0..i0 + 4].copy_from_slice(&[56, 189, 248, 255]);
            let i1 = ((y * 16 + (x + 8)) * 4) as usize;
            sheet_rgba[i1..i1 + 4].copy_from_slice(&[239, 68, 68, 255]);
        }
    }
    let hero_png = encode_png_rgba(&RgbaImage {
        width: 16,
        height: 8,
        rgba: sheet_rgba,
    })
    .expect("encode hero png");

    // Artist-authored normal override for a second sprite `knight`.
    let knight_img = make_circle_sprite(8, 8, 4, 4, 3, [226, 232, 240, 255]);
    let knight_png = encode_png_rgba(&knight_img).expect("encode knight png");
    let custom_norm_img = RgbaImage {
        width: 8,
        height: 8,
        rgba: [100u8, 150, 240, 255].repeat(64),
    };
    let custom_norm_png = encode_png_rgba(&custom_norm_img).expect("encode custom normal png");

    let hit_wav = make_sine_wav(16_000, 32, 256, 32, 0.25);

    let inputs = vec![
        IngestInputFile {
            id: Some("hero".to_string()),
            path: "assets/sprites/hero.png".to_string(),
            kind: None,
            bytes: hero_png,
        },
        IngestInputFile {
            id: Some("knight".to_string()),
            path: "assets/sprites/knight.png".to_string(),
            kind: None,
            bytes: knight_png,
        },
        IngestInputFile {
            id: None,
            path: "assets/sprites/knight_n.png".to_string(),
            kind: None,
            bytes: custom_norm_png,
        },
        IngestInputFile {
            id: Some("sfx_hit".to_string()),
            path: "assets/audio/hit.wav".to_string(),
            kind: Some("audio".to_string()),
            bytes: hit_wav,
        },
    ];

    let mut existing_sprites = BTreeMap::new();
    existing_sprites.insert(
        "assets/sprites/hero.toml".to_string(),
        r#"
[sprite]
id = "hero"
texture = "hero"
cell_w = 8
cell_h = 8
pivot_x = 4.0
pivot_y = 4.0

[clips.idle]
frames = [0, 1]
fps = 6.0
looping = true
"#
        .to_string(),
    );

    let cfg = IngestConfig {
        cell_w: Some(8),
        cell_h: Some(8),
        palette_mode: PaletteMode::Quantize,
        dither_mode: DitherMode::Bayer4x4,
        ..IngestConfig::default()
    };

    let run1 = ingest_assets(&inputs, &manifest, &existing_sprites, &cfg).expect("run 1");
    let run2 = ingest_assets(&inputs, &manifest, &existing_sprites, &cfg).expect("run 2");

    // Double-run byte-identical files and identical BLAKE3 hashes.
    assert_eq!(run1.manifest_hash, run2.manifest_hash);
    assert_eq!(run1.manifest_toml, run2.manifest_toml);
    assert_eq!(run1.files, run2.files);
    for (path, bytes1) in &run1.files {
        let bytes2 = &run2.files[path];
        assert_eq!(
            blake3::hash(bytes1),
            blake3::hash(bytes2),
            "hash drift on {path}"
        );
    }

    // Reversed input order must also yield identical output!
    let mut rev_inputs = inputs.clone();
    rev_inputs.reverse();
    let run_rev = ingest_assets(&rev_inputs, &manifest, &existing_sprites, &cfg).expect("rev run");
    assert_eq!(run1.manifest_hash, run_rev.manifest_hash);
    assert_eq!(run1.files, run_rev.files);

    // Existing clip preserved and normal_map automatically linked in assets/sprites/hero.toml.
    let hero_toml = std::str::from_utf8(&run1.files["assets/sprites/hero.toml"]).expect("utf8");
    let hero_spec = parse_sprite_sheet(hero_toml).expect("parse hero sprite");
    assert_eq!(hero_spec.sprite.normal_map.as_deref(), Some("hero_normal"));
    assert!(hero_spec.clips.contains_key("idle"));

    // Artist override on knight_n.png was preserved verbatim (not overwritten by Sobel).
    let knight_norm_bytes = &run1.files["assets/sprites/knight_n.png"];
    let decoded_kn = decode_png_rgba(knight_norm_bytes).expect("decode knight_n");
    assert_eq!(&decoded_kn.rgba[0..4], &[100, 150, 240, 255]);
    let knight_link = run1
        .normal_links
        .iter()
        .find(|l| l.sprite_id == "knight")
        .expect("knight link");
    assert!(!knight_link.synthesized);

    // Tight budgets emit blocking budget diagnostics.
    let tight_cfg = IngestConfig {
        budgets: ProjectBudgets {
            max_texture_px: 4,
            max_asset_memory_bytes: 16,
            max_collider_vertices: 8,
            max_rooms_per_floor: 4,
        },
        ..cfg
    };
    let tight_out =
        ingest_assets(&inputs, &manifest, &existing_sprites, &tight_cfg).expect("tight");
    assert!(
        tight_out
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "asset_dimension_budget_exceeded")
    );
    assert!(
        tight_out
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "asset_memory_budget_exceeded")
    );

    // Schema generation sanity check.
    let schema = serde_json::to_value(schema_for!(IngestConfig)).expect("schema json");
    assert!(schema.get("properties").is_some());
}

#[test]
fn ingest_rejects_path_escape_and_atomic_write_round_trips() {
    let manifest = AssetManifest::default();
    let cfg = IngestConfig::default();

    for bad_path in [
        "../secret.png",
        "/etc/passwd.png",
        "C:\\Windows\\a.png",
        "assets/\0bad.png",
    ] {
        let err = ingest_assets(
            &[IngestInputFile {
                id: None,
                path: bad_path.to_string(),
                kind: None,
                bytes: Vec::new(),
            }],
            &manifest,
            &BTreeMap::new(),
            &cfg,
        )
        .expect_err("path escape must fail");
        assert_eq!(err.code(), "ERR_PATH_ESCAPE");
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let temp_root = std::env::temp_dir().join("aetheria_spec_ingest_atomic_test");
        let _ = std::fs::remove_dir_all(&temp_root);
        std::fs::create_dir_all(&temp_root).expect("create temp root");

        assert!(matches!(
            crate::ingest::canonicalize_under_root(&temp_root, "../escape.toml"),
            Err(IngestError::PathEscape(_))
        ));

        let sprite_png = encode_png_rgba(&make_circle_sprite(8, 8, 4, 4, 2, [255, 255, 255, 255]))
            .expect("encode png");
        let out = ingest_assets(
            &[IngestInputFile {
                id: Some("orb".to_string()),
                path: "assets/sprites/orb.png".to_string(),
                kind: None,
                bytes: sprite_png,
            }],
            &manifest,
            &BTreeMap::new(),
            &cfg,
        )
        .expect("ingest orb");

        let written =
            crate::ingest::commit_ingest_outputs_atomic(&temp_root, &out).expect("atomic commit");
        assert!(written.iter().any(|p| p.ends_with("assets/manifest.toml")));
        let manifest_path = temp_root.join("assets/manifest.toml");
        assert!(manifest_path.exists());
        let _ = std::fs::remove_dir_all(&temp_root);
    }
}
