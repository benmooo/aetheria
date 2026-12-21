//! Unit tests for content pipeline guardrails (`AKA-186`).

use std::collections::BTreeMap;

use crate::assets::PaletteDef;
use crate::compiler::compile_project;
use crate::guardrails::{
    GuardrailConfig, IntPoint, Rgb8, RgbaImage, check_palette_coherence, decode_png_rgba,
    generate_auto_collider, run_content_guardrails,
};

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(rgba).expect("png data");
    }
    out
}

fn minimal_project_files(manifest_toml: &str, prefab_toml: &str) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "guardrail-test"
name = "Guardrail Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[budgets]
max_texture_px = 64
max_asset_memory_bytes = 4096
max_collider_vertices = 6
max_rooms_per_floor = 16
"#
        .to_string(),
    );
    files.insert(
        "assets/manifest.toml".to_string(),
        manifest_toml.to_string(),
    );
    files.insert("prefabs/actors.toml".to_string(), prefab_toml.to_string());
    files
}

#[test]
fn palette_coherence_passes_valid_sprite_and_reports_off_palette_with_hint() {
    let palette = PaletteDef {
        max_colors: 2,
        allowed_hex: vec!["#0f172a".to_string(), "#38bdf8".to_string()],
    };

    // Valid 2x2 sprite using only allowed swatches + transparent pixel.
    let valid_rgba = vec![
        15, 23, 42, 255, 56, 189, 248, 255, 0, 0, 0, 0, 15, 23, 42, 255,
    ];
    let valid_img = decode_png_rgba(&encode_rgba_png(2, 2, &valid_rgba)).expect("decode");
    assert!(check_palette_coherence("sprite.png", "hero", &valid_img, &palette, 16, 0).is_empty());

    // Add an off-palette bright red pixel -> triggers BOTH cap overflow (3 > 2) and color violation.
    let mut bad_rgba = valid_rgba;
    bad_rgba[8..12].copy_from_slice(&[250, 10, 10, 255]);
    let bad_img = decode_png_rgba(&encode_rgba_png(2, 2, &bad_rgba)).expect("decode");
    let diags = check_palette_coherence("sprite.png", "hero", &bad_img, &palette, 16, 0);
    assert!(
        diags
            .iter()
            .any(|d| d.rule_id == "palette_color_cap_exceeded")
    );
    let color_diag = diags
        .iter()
        .find(|d| d.rule_id == "palette_color_violation")
        .expect("palette_color_violation");
    assert!(color_diag.message.contains("#fa0a0a"));
    // Nearest swatch to #fa0a0a should be reported in fix_hint.
    let expected_nearest = if Rgb8::new(250, 10, 10).distance_sq(Rgb8::new(15, 23, 42))
        <= Rgb8::new(250, 10, 10).distance_sq(Rgb8::new(56, 189, 248))
    {
        "#0f172a"
    } else {
        "#38bdf8"
    };
    assert!(color_diag.fix_hint.contains(expected_nearest));
}

#[test]
fn auto_collider_extracts_diamond_and_concave_l_hull_and_simplifies() {
    // 1. Diamond inside 9x9 sprite -> exact 4 hull vertices.
    let mut diamond = vec![0u8; 9 * 9 * 4];
    for y in 0..9i32 {
        for x in 0..9i32 {
            if (x - 4).abs() + (y - 4).abs() <= 3 {
                let idx = ((y as usize * 9 + x as usize) * 4) + 3;
                diamond[idx] = 255;
            }
        }
    }
    let img_d = RgbaImage {
        width: 9,
        height: 9,
        rgba: diamond,
    };
    let col_d = generate_auto_collider(&img_d, 1, 16, 12).expect("diamond collider");
    assert_eq!(col_d.vertex_count, 4);
    assert!(!col_d.simplified);
    assert_eq!(col_d.aabb.half_width, 3.5);
    assert_eq!(col_d.aabb.half_height, 3.5);
    assert_eq!(col_d.aabb.offset_x, 0.0);
    assert_eq!(col_d.aabb.offset_y, 0.0);
    assert!(col_d.convex_hull.contains(&IntPoint::new(4, 1)));
    assert!(col_d.convex_hull.contains(&IntPoint::new(4, 7)));
    assert!(col_d.convex_hull.contains(&IntPoint::new(1, 4)));
    assert!(col_d.convex_hull.contains(&IntPoint::new(7, 4)));

    // 2. Concave L-shape -> convex hull wraps the outer corners (5 vertices, convex!).
    let mut l_shape = vec![0u8; 8 * 8 * 4];
    for y in 1..=6u32 {
        for x in 1..=6u32 {
            if x <= 2 || y >= 5 {
                l_shape[((y * 8 + x) * 4 + 3) as usize] = 255;
            }
        }
    }
    let img_l = RgbaImage {
        width: 8,
        height: 8,
        rgba: l_shape,
    };
    let col_l = generate_auto_collider(&img_l, 1, 16, 16).expect("L-shape collider");
    assert_eq!(col_l.vertex_count, 5);
    assert!(!col_l.simplified);

    // 3. Discrete 16-gon circle simplified strictly to <= 6 vertices.
    let mut circle = vec![0u8; 32 * 32 * 4];
    for y in 0..32i32 {
        for x in 0..32i32 {
            let dx = x - 16;
            let dy = y - 16;
            if dx * dx + dy * dy <= 12 * 12 {
                circle[(y as usize * 32 + x as usize) * 4 + 3] = 255;
            }
        }
    }
    let img_c = RgbaImage {
        width: 32,
        height: 32,
        rgba: circle,
    };
    let full = generate_auto_collider(&img_c, 1, 16, 64).expect("full circle hull");
    assert!(full.vertex_count > 6);
    let simplified = generate_auto_collider(&img_c, 1, 16, 6).expect("simplified circle hull");
    assert!(simplified.simplified);
    assert_eq!(simplified.vertex_count, 6);
}

#[test]
fn run_content_guardrails_checks_alignment_missing_orphan_and_prefab_refs() {
    let valid_rgba = [
        15, 23, 42, 255, 56, 189, 248, 255, 15, 23, 42, 255, 56, 189, 248, 255, 15, 23, 42, 255,
        56, 189, 248, 255, 15, 23, 42, 255, 56, 189, 248, 255,
    ];
    let png_ok = encode_rgba_png(4, 2, &valid_rgba);
    let hash_ok = blake3::hash(&png_ok).to_hex().to_string();

    let manifest_ok = format!(
        r##"
[palette]
max_colors = 4
allowed_hex = ["#0f172a", "#38bdf8"]

[[asset]]
id = "hero_idle"
path = "assets/hero.png"
kind = "spritesheet"
blake3 = "{hash_ok}"
width_px = 4
height_px = 2
frame_count = 2
bytes = {}
"##,
        png_ok.len()
    );
    let prefab_ok = r#"
[prefab.hero]
components."core.visual" = { sprite_id = "hero_idle" }
"#;
    let project = compile_project(&minimal_project_files(&manifest_ok, prefab_ok), None)
        .expect("compile valid project");

    let mut bytes_map = BTreeMap::new();
    bytes_map.insert("assets/hero.png".to_string(), png_ok.clone());
    let ok_report = run_content_guardrails(&project, &bytes_map, &GuardrailConfig::default());
    assert!(ok_report.passed);
    assert!(ok_report.diagnostics.is_empty());
    assert!(ok_report.auto_colliders.contains_key("hero_idle"));

    // Bad alignment (frame_count = 3 on width 4), orphan file, and missing prefab asset ref.
    let manifest_bad = format!(
        r##"
[palette]
max_colors = 4
allowed_hex = ["#0f172a", "#38bdf8"]

[[asset]]
id = "hero_idle"
path = "assets/hero.png"
kind = "spritesheet"
blake3 = "{hash_ok}"
width_px = 4
height_px = 2
frame_count = 3
bytes = {}
"##,
        png_ok.len()
    );
    let prefab_bad = r#"
[prefab.hero]
components."core.visual" = { sprite_id = "ghost_sprite" }
"#;
    let bad_project = compile_project(&minimal_project_files(&manifest_bad, prefab_bad), None)
        .expect("compile project");
    bytes_map.insert("assets/unused.png".to_string(), png_ok);
    let bad_report = run_content_guardrails(&bad_project, &bytes_map, &GuardrailConfig::default());
    assert!(!bad_report.passed);
    assert!(
        bad_report
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "invalid_spritesheet_alignment")
    );
    assert!(
        bad_report
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "orphan_asset_file")
    );
    assert!(
        bad_report
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "missing_asset_ref")
    );
}
