//! Unit tests for Horizon 4 additions in `aetheria-spec` (sprites, auto-tiling, input map).

use std::collections::{BTreeMap, BTreeSet};

use schemars::schema_for;

use crate::*;

const SAMPLE_SPRITE_TOML: &str = r#"
[sprite]
id = "hero_knight"
texture = "tex_hero_albedo"
normal_map = "tex_hero_normal"
emissive_map = "tex_hero_emissive"
cell_w = 16
cell_h = 16
pivot_x = 8.0
pivot_y = 14.0

[clips.idle]
frames = [0, 1, 2, 3]
fps = 6.0
looping = true

[clips.run]
frames = [4, 5, 6, 7]
fps = 12.0
looping = true

[clips.dash]
frames = [0, 1]
fps = 18.0
looping = false
"#;

const SAMPLE_INPUT_TOML: &str = r#"
version = 2

[actions]
primary   = { bit = 0, keys = ["J", "MouseLeft"],  gamepad = ["South", "RightTrigger"] }
secondary = { bit = 1, keys = ["K", "MouseRight"], gamepad = ["West", "LeftTrigger"] }
dash      = { bit = 2, keys = ["Space", "Shift"],  gamepad = ["East", "LeftShoulder"] }
jump      = { bit = 3, keys = ["Space", "W"],      gamepad = ["South"] }
interact  = { bit = 4, keys = ["E"],               gamepad = ["North"] }
use_item  = { bit = 5, keys = ["Q"],               gamepad = ["RightShoulder"] }
pause     = { bit = 31, keys = ["Escape"],         gamepad = ["Start"] }
"#;

fn sample_asset_manifest() -> AssetManifest {
    let digest = blake3::hash(b"dummy").to_hex().to_string();
    let entry = |id: &str, w: u32, h: u32| AssetEntry {
        id: id.to_string(),
        path: format!("assets/{id}.png"),
        kind: "spritesheet".to_string(),
        blake3: digest.clone(),
        width_px: w,
        height_px: h,
        frame_count: 8,
        bytes: 5,
    };
    AssetManifest {
        palette: None,
        asset: vec![
            entry("tex_hero_albedo", 64, 32),
            entry("tex_hero_normal", 64, 32),
            entry("tex_hero_emissive", 64, 32),
        ],
    }
}

fn minimal_project_with_h4() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "h4-spec-test"
name = "H4 Spec Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"
"#
        .to_string(),
    );
    let digest = blake3::hash(b"dummy").to_hex().to_string();
    files.insert(
        "assets/manifest.toml".to_string(),
        format!(
            r#"
[[asset]]
id = "tex_hero_albedo"
path = "assets/tex_hero_albedo.png"
kind = "spritesheet"
blake3 = "{digest}"
width_px = 64
height_px = 32
frame_count = 8
bytes = 5

[[asset]]
id = "tex_hero_normal"
path = "assets/tex_hero_normal.png"
kind = "spritesheet"
blake3 = "{digest}"
width_px = 64
height_px = 32
frame_count = 8
bytes = 5

[[asset]]
id = "tex_hero_emissive"
path = "assets/tex_hero_emissive.png"
kind = "spritesheet"
blake3 = "{digest}"
width_px = 64
height_px = 32
frame_count = 8
bytes = 5
"#
        ),
    );
    files.insert(
        "assets/sprites/hero.toml".to_string(),
        SAMPLE_SPRITE_TOML.to_string(),
    );
    files.insert("input.toml".to_string(), SAMPLE_INPUT_TOML.to_string());
    files.insert(
        "levels/room.toml".to_string(),
        r##"
[level]
id = "room_01"
tile_size = 16
theme = "crypt"
encoding = "ascii"
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"X" = "door_exit"

layout = """
#####
#P.X#
##.##
#####
"""
"##
        .to_string(),
    );
    files
}

#[test]
fn sprite_sheet_parses_validates_and_evaluates_clips() {
    let spec = parse_sprite_sheet(SAMPLE_SPRITE_TOML).expect("valid sprite sheet");
    let manifest = sample_asset_manifest();
    let mut diags = Vec::new();
    validate_sprite_sheet(
        "assets/sprites/hero.toml",
        SAMPLE_SPRITE_TOML,
        &spec,
        Some(&manifest),
        &mut diags,
    );
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

    // Deterministic clip frame evaluation (looping & non-looping).
    let idle = &spec.clips["idle"]; // 4 frames @ 6 fps, 60 Hz => 10 ticks/frame
    assert_eq!(idle.frame_at_tick(100, 100, 60), Some(0));
    assert_eq!(idle.frame_at_tick(100, 110, 60), Some(1));
    assert_eq!(idle.frame_at_tick(100, 140, 60), Some(0)); // wraps

    let dash = &spec.clips["dash"]; // 2 frames @ 18 fps, non-looping
    assert_eq!(dash.frame_at_tick(0, 0, 60), Some(0));
    assert_eq!(dash.frame_at_tick(0, 500, 60), Some(1)); // clamps to last

    // Unknown field rejected by deny_unknown_fields.
    let bad_toml = format!("{SAMPLE_SPRITE_TOML}\nextra_field = true\n");
    assert!(parse_sprite_sheet(&bad_toml).is_err());

    // schemars 1.0 schema generation works cleanly.
    let schema = serde_json::to_value(schema_for!(SpriteSheetSpec)).expect("schema json");
    assert!(schema.get("properties").is_some());
}

#[test]
fn sprite_sheet_validation_catches_bad_refs_bounds_and_duplicates() {
    let mut bad_manifest = sample_asset_manifest();
    bad_manifest.asset[1].width_px = 32; // normal_map dimension mismatch

    let bad_toml = r#"
[sprite]
id = "bad_sprite"
texture = "tex_hero_albedo"
normal_map = "tex_hero_normal"
emissive_map = "tex_missing"
cell_w = 16
cell_h = 16
pivot_x = 0.0
pivot_y = 0.0

[clips.empty]
frames = []
fps = 6.0

[clips.oob]
frames = [99]
fps = 0.0
"#;
    let spec = parse_sprite_sheet(bad_toml).expect("parses syntactically");
    let mut diags = Vec::new();
    validate_sprite_sheet(
        "assets/sprites/bad.toml",
        bad_toml,
        &spec,
        Some(&bad_manifest),
        &mut diags,
    );
    let rule_ids: BTreeSet<&str> = diags.iter().map(|d| d.rule_id.as_str()).collect();
    assert!(rule_ids.contains("missing_asset_ref"));
    assert!(rule_ids.contains("sprite_map_dimension_mismatch"));
    assert!(rule_ids.contains("empty_clip_frames"));
    assert!(rule_ids.contains("invalid_clip_fps"));
    assert!(rule_ids.contains("sprite_frame_out_of_bounds"));

    // Duplicate sprite id across two files is caught by compile_project.
    let mut files = minimal_project_with_h4();
    files.insert(
        "assets/sprites/hero_dup.toml".to_string(),
        SAMPLE_SPRITE_TOML.to_string(),
    );
    let err = compile_project(&files, None).expect_err("duplicate sprite id must fail");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "duplicate_sprite_id")
    );
}

#[test]
fn autotile_blob47_and_cardinal16_are_exact_and_deterministic() {
    assert_eq!(BLOB_47_CANONICAL_MASKS.len(), 47);
    for pair in BLOB_47_CANONICAL_MASKS.windows(2) {
        assert!(pair[0] < pair[1], "canonical masks must be strictly sorted");
    }

    let mut seen_indices = BTreeSet::new();
    for raw in 0u16..=255 {
        let mask = raw as u8;
        let gated = gate_blob_8bit_mask(mask);
        assert_eq!(
            gate_blob_8bit_mask(gated),
            gated,
            "gating must be idempotent"
        );
        let idx = blob_8bit_to_tile_index(mask);
        assert!(idx < 47);
        assert_eq!(BLOB_47_CANONICAL_MASKS[idx as usize], gated);
        assert_eq!(blob_8bit_to_tile_index(gated), idx);
        seen_indices.insert(idx);
    }
    assert_eq!(seen_indices.len(), 47);

    // Corner bit NE without E must be cleared by corner gating.
    assert_eq!(gate_blob_8bit_mask(BIT8_N | BIT8_NE), BIT8_N);
    assert_eq!(
        gate_blob_8bit_mask(BIT8_N | BIT8_E | BIT8_NE),
        BIT8_N | BIT8_E | BIT8_NE
    );

    // 4-bit cardinal mask covers all 16 distinct values on a 3x3 grid.
    let mut card_masks = BTreeSet::new();
    for n in 0..=1u8 {
        for e in 0..=1u8 {
            for s in 0..=1u8 {
                for w in 0..=1u8 {
                    let m = resolve_autotile_4bit(3, 3, 1, 1, false, |c, r| match (c, r) {
                        (1, 0) => n == 1,
                        (2, 1) => e == 1,
                        (1, 2) => s == 1,
                        (0, 1) => w == 1,
                        _ => false,
                    });
                    card_masks.insert(m);
                }
            }
        }
    }
    assert_eq!(card_masks.len(), 16);
}

#[test]
fn input_action_map_parses_validates_and_resolves_bits() {
    let spec = parse_input_action_map(SAMPLE_INPUT_TOML).expect("valid §2.4 input.toml");
    let mut diags = Vec::new();
    validate_input_action_map("input.toml", SAMPLE_INPUT_TOML, &spec, &mut diags);
    // Shared "Space" and "South" across different actions are intentionally valid.
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

    assert_eq!(spec.mask_for("pause"), Some(1u32 << 31));
    assert_eq!(spec.action_name_for_bit(31), Some("pause"));
    let bits = spec.resolve_action_bits(&["Space", "Escape"], &[]);
    assert_eq!(bits, (1 << 2) | (1 << 3) | (1 << 31));
    assert_eq!(spec.active_actions(bits), vec!["dash", "jump", "pause"]);

    // Default roguelike map preserves legacy v1 button bit indices 0..=4.
    let rl = InputActionMapSpec::default_roguelike();
    assert_eq!(rl.mask_for("primary"), Some(0x0001));
    assert_eq!(rl.mask_for("secondary"), Some(0x0002));
    assert_eq!(rl.mask_for("dash"), Some(0x0004));
    assert_eq!(rl.mask_for("interact"), Some(0x0008));
    assert_eq!(rl.mask_for("use_item"), Some(0x0010));

    // Reject duplicate bits, out-of-range bits, wrong version, and empty bindings.
    let bad_toml = r#"
version = 1

[actions]
a = { bit = 2, keys = ["J", "J"], gamepad = [""] }
b = { bit = 2, keys = [], gamepad = [] }
c = { bit = 32, keys = ["K"], gamepad = [] }
"#;
    let bad = parse_input_action_map(bad_toml).expect("parses syntactically");
    let mut bad_diags = Vec::new();
    validate_input_action_map("input.toml", bad_toml, &bad, &mut bad_diags);
    let rules: BTreeSet<&str> = bad_diags.iter().map(|d| d.rule_id.as_str()).collect();
    assert!(rules.contains("unsupported_input_map_version"));
    assert!(rules.contains("duplicate_action_bit"));
    assert!(rules.contains("action_bit_out_of_range"));
    assert!(rules.contains("invalid_gamepad_binding"));
    assert!(rules.contains("duplicate_action_binding"));

    // Unknown field rejected by deny_unknown_fields.
    let extra = format!("{SAMPLE_INPUT_TOML}\nbogus = 1\n");
    assert!(parse_input_action_map(&extra).is_err());

    // schemars 1.0 schema generation works cleanly.
    let schema = serde_json::to_value(schema_for!(InputActionMapSpec)).expect("schema json");
    assert!(schema.get("properties").is_some());
}

#[test]
fn compile_project_wires_sprites_input_map_and_autotiles_and_round_trips_postcard() {
    let files = minimal_project_with_h4();
    let project = compile_project(&files, None).expect("h4 project compiles");

    assert_eq!(project.sprites.len(), 1);
    assert!(project.sprites.contains_key("hero_knight"));
    assert!(project.input_map.is_some());
    assert_eq!(project.spec_hash, compute_spec_hash(&files));

    let auto = &project.level_autotiles["room_01"];
    assert_eq!(auto.mode, AutoTileMode::Blob8Bit);
    assert_eq!(auto.width, 5);
    assert_eq!(auto.height, 4);
    assert!(auto.get(0, 0).is_some()); // corner wall
    assert_eq!(auto.get(1, 1), None); // player spawn floor
    assert_eq!(auto.get(2, 1), None); // stone floor
    assert!(auto.get(0, 0).unwrap() < 47);

    // compile_level_with_autotiles produces the exact same autotile map.
    let lvl_src = &files["levels/room.toml"];
    let raw_lvl: LevelFile = toml::from_str(lvl_src).expect("parse level");
    let mut diags = Vec::new();
    let (lvl, lvl_auto) = compile_level_with_autotiles(
        "levels/room.toml",
        lvl_src,
        &raw_lvl,
        AutoTileMode::Blob8Bit,
        true,
        &mut diags,
    )
    .expect("compile_level_with_autotiles");
    assert!(diags.is_empty());
    assert_eq!(lvl, project.levels["room_01"]);
    assert_eq!(lvl_auto, *auto);

    // Strict postcard round-trip preserves all new fields cleanly.
    let bytes = postcard::to_allocvec(&project).expect("postcard encode");
    let decoded: CompiledProject = postcard::from_bytes(&bytes).expect("postcard decode");
    assert_eq!(project, decoded);
}
