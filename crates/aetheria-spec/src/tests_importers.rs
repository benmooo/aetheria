use std::collections::BTreeMap;

use crate::{
    ImportError, ImportOptions, ImportSourceFormat, compile_project, import_ldtk_level,
    import_ldtk_project, import_tiled_tmj,
};

const SAMPLE_LDTK: &str = r#"{
  "defaultGridSize": 16,
  "defs": {
    "tilesets": [
      { "identifier": "Crypt", "relPath": "tiles/crypt.png" }
    ]
  },
  "levels": [
    {
      "identifier": "Room_01",
      "pxWid": 64,
      "pxHei": 64,
      "bgRelPath": "bg/dawn.png",
      "layerInstances": [
        {
          "__identifier": "Entities",
          "__type": "Entities",
          "__gridSize": 16,
          "__opacity": 1.0,
          "parallaxFactorX": 1.0,
          "parallaxFactorY": 1.0,
          "entityInstances": [
            {
              "__identifier": "Player",
              "iid": "p1",
              "__grid": [1, 2],
              "px": [16, 32],
              "fieldInstances": [{ "__identifier": "facing", "__value": "right" }]
            },
            {
              "__identifier": "SlimeBasic",
              "iid": "e1",
              "__grid": [2, 2],
              "px": [32, 32],
              "fieldInstances": []
            },
            {
              "__identifier": "Exit",
              "iid": "x1",
              "__grid": [2, 1],
              "px": [32, 16],
              "fieldInstances": []
            }
          ]
        },
        {
          "__identifier": "Collisions",
          "__type": "IntGrid",
          "__cWid": 4,
          "__cHei": 4,
          "__gridSize": 16,
          "__opacity": 1.0,
          "parallaxFactorX": 1.0,
          "parallaxFactorY": 1.0,
          "intGridCsv": [
            1, 1, 1, 1,
            1, 0, 0, 1,
            1, 0, 0, 1,
            1, 1, 1, 1
          ]
        },
        {
          "__identifier": "FarMist",
          "__type": "Tiles",
          "__gridSize": 16,
          "__opacity": 0.5,
          "__tilesetRelPath": "tiles/mist.png",
          "parallaxFactorX": 0.25,
          "parallaxFactorY": 0.1,
          "gridTiles": []
        }
      ]
    }
  ]
}"#;

#[test]
fn ldtk_import_compiles_deterministically_with_spawns_collision_and_parallax() {
    let opts = ImportOptions::default();
    let b1 = import_ldtk_level(SAMPLE_LDTK, Some("Room_01"), &opts).expect("ldtk import 1");
    let b2 = import_ldtk_level(SAMPLE_LDTK, Some("Room_01"), &opts).expect("ldtk import 2");
    assert_eq!(b1, b2);
    assert_eq!(b1.source_format, ImportSourceFormat::Ldtk);
    assert_eq!(b1.compiled.width, 4);
    assert_eq!(b1.compiled.height, 4);
    assert_eq!(b1.compiled.tile_size, 16);
    assert_eq!(b1.compiled.entry_positions, vec![(1, 2)]);
    assert_eq!(b1.compiled.tile_at(0, 0), Some("wall_solid"));
    assert_eq!(b1.compiled.tile_at(1, 2), Some("spawn:player"));
    assert_eq!(b1.compiled.tile_at(2, 1), Some("door_exit"));
    assert!(b1.collision_mask[0]);
    assert!(!b1.collision_mask[5]);
    assert_eq!(b1.spawns.len(), 3);
    assert_eq!(
        b1.spawns[1].properties.get("facing").map(String::as_str),
        Some("right")
    );
    assert_eq!(b1.parallax_layers.len(), 2);
    assert_eq!(
        b1.parallax_layers[0].image_path.as_deref(),
        Some("bg/dawn.png")
    );
    assert_eq!(b1.parallax_layers[1].parallax_x, 0.25);

    // Synthesized TOML re-parses as a valid LevelFile.
    let reparsed: crate::LevelFile = toml::from_str(&b1.level_toml).expect("reparse level_toml");
    assert_eq!(reparsed.level.id, "Room_01");

    let all = import_ldtk_project(SAMPLE_LDTK, &opts).expect("ldtk project import");
    assert_eq!(all.len(), 1);
}

#[test]
fn ldtk_rejects_path_escape_and_out_of_bounds_entities() {
    let escape = SAMPLE_LDTK.replace("bg/dawn.png", "../secret.png");
    let err = import_ldtk_level(&escape, None, &ImportOptions::default()).unwrap_err();
    assert_eq!(err.code(), "ERR_PATH_ESCAPE");
    assert!(matches!(err, ImportError::PathEscape { .. }));

    let tileset_escape = SAMPLE_LDTK.replace("tiles/crypt.png", "/etc/passwd");
    let err2 = import_ldtk_level(&tileset_escape, None, &ImportOptions::default()).unwrap_err();
    assert_eq!(err2.code(), "ERR_PATH_ESCAPE");

    let oob_entity = SAMPLE_LDTK.replace("\"__grid\": [2, 2]", "\"__grid\": [9, 2]");
    let err3 = import_ldtk_level(&oob_entity, None, &ImportOptions::default()).unwrap_err();
    assert_eq!(err3.code(), "ERR_IMPORT_BOUNDS");

    let bad_dim = SAMPLE_LDTK.replace("\"pxWid\": 64", "\"pxWid\": 65");
    let err4 = import_ldtk_level(&bad_dim, None, &ImportOptions::default()).unwrap_err();
    assert_eq!(err4.code(), "ERR_IMPORT_BOUNDS");
}

const SAMPLE_TILED_TMJ: &str = r#"{
  "type": "map",
  "width": 4,
  "height": 4,
  "tilewidth": 16,
  "tileheight": 16,
  "tilesets": [
    { "firstgid": 1, "source": "tiles/sky.tsj" }
  ],
  "layers": [
    {
      "name": "Backdrops",
      "type": "group",
      "parallaxx": 0.5,
      "parallaxy": 0.5,
      "opacity": 0.8,
      "layers": [
        {
          "name": "Clouds",
          "type": "imagelayer",
          "image": "bg/clouds.png",
          "parallaxx": 0.5,
          "parallaxy": 0.25,
          "repeatx": true,
          "opacity": 0.5
        }
      ]
    },
    {
      "name": "Collision",
      "type": "tilelayer",
      "width": 4,
      "height": 4,
      "data": [
        1, 1, 1, 1,
        2147483649, 0, 0, 1,
        1, 0, 0, 1,
        1, 1, 1, 1
      ]
    },
    {
      "name": "Spawns",
      "type": "objectgroup",
      "objects": [
        {
          "id": 1,
          "class": "Player",
          "x": 20,
          "y": 36,
          "properties": [{ "name": "tag", "type": "string", "value": "hero" }]
        },
        {
          "id": 2,
          "type": "Exit",
          "x": 36,
          "y": 20
        }
      ]
    }
  ]
}"#;

#[test]
fn tiled_tmj_import_handles_groups_flip_bits_collision_and_spawns() {
    let opts = ImportOptions::default();
    let b1 = import_tiled_tmj(SAMPLE_TILED_TMJ, "stage_tmj", &opts).expect("tmj import 1");
    let b2 = import_tiled_tmj(SAMPLE_TILED_TMJ, "stage_tmj", &opts).expect("tmj import 2");
    assert_eq!(b1, b2);
    assert_eq!(b1.source_format, ImportSourceFormat::Tiled);
    assert_eq!(b1.compiled.width, 4);
    assert_eq!(b1.compiled.height, 4);
    // Flip bit 0x8000_0000 on tile (0,1) cleared so GID 1 still resolves as solid collision.
    assert!(b1.collision_mask[4]);
    assert_eq!(b1.compiled.tile_at(0, 1), Some("wall_solid"));
    assert_eq!(b1.compiled.tile_at(1, 2), Some("spawn:player"));
    assert_eq!(b1.compiled.tile_at(2, 1), Some("door_exit"));
    assert_eq!(b1.compiled.entry_positions, vec![(1, 2)]);
    assert_eq!(b1.parallax_layers.len(), 1);
    assert_eq!(b1.parallax_layers[0].parallax_x, 0.25); // 0.5 * 0.5
    assert_eq!(b1.parallax_layers[0].parallax_y, 0.125); // 0.5 * 0.25
    assert_eq!(b1.parallax_layers[0].opacity, 0.4); // 0.8 * 0.5
    assert!(b1.parallax_layers[0].repeat_x);
    assert_eq!(b1.spawns.len(), 2);
    assert_eq!(
        b1.spawns[1].properties.get("tag").map(String::as_str),
        Some("hero")
    );

    let reparsed: crate::LevelFile = toml::from_str(&b1.level_toml).expect("reparse tmj toml");
    assert_eq!(reparsed.level.id, "stage_tmj");
}

#[test]
fn tiled_tmj_rejects_path_escape_and_bounds_errors() {
    let ts_escape = SAMPLE_TILED_TMJ.replace("tiles/sky.tsj", "../../escape.tsj");
    assert_eq!(
        import_tiled_tmj(&ts_escape, "bad", &ImportOptions::default())
            .unwrap_err()
            .code(),
        "ERR_PATH_ESCAPE"
    );

    let img_escape = SAMPLE_TILED_TMJ.replace("bg/clouds.png", "C:/Windows/win.ini");
    assert_eq!(
        import_tiled_tmj(&img_escape, "bad", &ImportOptions::default())
            .unwrap_err()
            .code(),
        "ERR_PATH_ESCAPE"
    );

    let oob_obj = SAMPLE_TILED_TMJ.replace("\"x\": 20", "\"x\": 999");
    assert_eq!(
        import_tiled_tmj(&oob_obj, "bad", &ImportOptions::default())
            .unwrap_err()
            .code(),
        "ERR_IMPORT_BOUNDS"
    );

    let nonsquare = SAMPLE_TILED_TMJ.replace("\"tileheight\": 16", "\"tileheight\": 24");
    assert_eq!(
        import_tiled_tmj(&nonsquare, "bad", &ImportOptions::default())
            .unwrap_err()
            .code(),
        "ERR_IMPORT_BOUNDS"
    );
}

#[test]
fn compile_project_skips_invariants_feel_toml() {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "feel-skip-test"
name = "Feel Skip Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 256
tick_budget_us = 2000
checkpoint_every = 60
max_retained_checkpoints = 10

[paths]
tables = "tables"
prefabs = "prefabs"
levels = "levels"
invariants = "invariants"
assets = "assets/manifest.toml"
scripts = "scripts"
replays = "replays"

[budgets]
max_texture_px = 512
max_asset_memory_bytes = 1048576
max_collider_vertices = 16
max_rooms_per_floor = 8
"#
        .to_string(),
    );
    files.insert(
        "invariants/core.toml".to_string(),
        r#"
[[invariant]]
id = "no_tunnel"
kind = "max_penetration"
severity = "error"
max_depth = 1.0
"#
        .to_string(),
    );
    files.insert(
        "invariants/feel.toml".to_string(),
        r#"
[feel]
max_input_to_cue_latency_ticks = 2.0
ttk_p50_min_ticks = 6.0
ttk_p50_max_ticks = 300.0
"#
        .to_string(),
    );
    let project = compile_project(&files, None).expect("compile_project must skip feel.toml");
    assert_eq!(project.invariants.len(), 1);
}
