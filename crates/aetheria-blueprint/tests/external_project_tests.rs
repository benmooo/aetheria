//! Integration tests verifying the externalized `games/crypt_roguelike/` project
//! compiles cleanly against `aetheria-spec`, `aetheria-audio`, `aetheria-ui`, and
//! `aetheria-blueprint`'s `aetheria-gameplay` facade (`ADR-0010` §2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aetheria_audio::{parse_audio_table, validate_audio_table_with_manifest};
use aetheria_blueprint::{
    BENCHMARK_LEVEL_ID, BENCHMARK_SEED, BlueprintHooks, blueprint_schema_registry,
    build_blueprint_sim, default_project_files, gameplay, spawn_level,
};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{InputFrame, SimRunner, SimWorld};
use aetheria_spec::{AssetManifest, DiagnosticSeverity, compile_project};
use aetheria_ui::{
    LocaleTable, UiDiagnosticSeverity, UiValidationConfig, parse_ui_screen_toml, validate_ui_screen,
};

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("games/crypt_roguelike")
}

fn collect_toml_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read directory")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    entries.sort();

    for path in entries {
        if path.is_dir() {
            collect_toml_files(root, &path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let rel = path
                .strip_prefix(root)
                .expect("relative path")
                .to_string_lossy()
                .replace('\\', "/");
            let content = std::fs::read_to_string(&path).expect("read TOML file");
            out.insert(rel, content);
        }
    }
}

#[test]
fn crypt_roguelike_compiles_with_spec_compiler_and_matches_embedded_core() {
    let root = project_root();
    let mut files = BTreeMap::new();
    collect_toml_files(&root, &root, &mut files);

    for expected in [
        "game.toml",
        "tables/weapons.toml",
        "tables/enemies.toml",
        "tables/loot.toml",
        "tables/audio.toml",
        "prefabs/actors.toml",
        "levels/floor_01_hub.toml",
        "levels/floor_01_benchmark.toml",
        "invariants/core.toml",
        "ui/hud.toml",
        "i18n/en.toml",
        "i18n/zh-CN.toml",
        "input.toml",
        "assets/manifest.toml",
    ] {
        assert!(
            files.contains_key(expected),
            "missing expected project file `{expected}`"
        );
    }

    // Core simulation specs must match embedded defaults byte-for-byte.
    let embedded = default_project_files();
    for shared in [
        "tables/weapons.toml",
        "tables/enemies.toml",
        "tables/loot.toml",
        "prefabs/actors.toml",
        "levels/floor_01_hub.toml",
        "levels/floor_01_benchmark.toml",
        "invariants/core.toml",
    ] {
        assert_eq!(
            files.get(shared),
            embedded.get(shared),
            "external `{shared}` diverged from embedded blueprint"
        );
    }

    let registry = blueprint_schema_registry();
    let project = compile_project(&files, Some(&registry)).expect("crypt_roguelike must compile");
    assert_eq!(project.manifest.project.id, "crypt-roguelike");
    assert_eq!(project.weapons.len(), 2);
    assert_eq!(project.enemies.len(), 3);
    assert_eq!(project.loot_tables.len(), 3);
    assert!(project.levels.contains_key("floor_01_hub"));
    assert!(project.levels.contains_key("floor_01_benchmark"));
    assert_eq!(project.invariants.len(), 5);
    assert!(project.assets.is_some());
    assert_eq!(project.input_map.as_ref().map(|m| m.actions.len()), Some(6));
}

#[test]
fn crypt_roguelike_audio_table_validates_against_manifest() {
    let root = project_root();
    let audio_src =
        std::fs::read_to_string(root.join("tables/audio.toml")).expect("read tables/audio.toml");
    let manifest_src = std::fs::read_to_string(root.join("assets/manifest.toml"))
        .expect("read assets/manifest.toml");

    let table = parse_audio_table("tables/audio.toml", &audio_src).expect("parse audio table");
    let manifest: AssetManifest =
        toml::from_str(&manifest_src).expect("parse assets/manifest.toml");

    let diagnostics =
        validate_audio_table_with_manifest("tables/audio.toml", &audio_src, &table, &manifest);
    let errors: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    assert!(
        errors.is_empty(),
        "unexpected audio validation errors: {errors:?}"
    );
    assert_eq!(table.cue.len(), 5);
    assert_eq!(table.bgm.len(), 1);
}

#[test]
fn crypt_roguelike_ui_hud_and_locales_validate_cleanly() {
    let root = project_root();
    let hud_src = std::fs::read_to_string(root.join("ui/hud.toml")).expect("read ui/hud.toml");
    let en_src = std::fs::read_to_string(root.join("i18n/en.toml")).expect("read i18n/en.toml");
    let zh_src =
        std::fs::read_to_string(root.join("i18n/zh-CN.toml")).expect("read i18n/zh-CN.toml");

    let screen = parse_ui_screen_toml(&hud_src).expect("parse ui/hud.toml");
    let en = LocaleTable::from_toml_str(&en_src).expect("parse i18n/en.toml");
    let zh = LocaleTable::from_toml_str(&zh_src).expect("parse i18n/zh-CN.toml");

    assert_eq!(en.entries.len(), zh.entries.len());
    for key in en.entries.keys() {
        assert!(zh.get(key).is_some(), "missing zh-CN key `{key}`");
    }

    let cfg = UiValidationConfig::default();
    for (name, primary, fallback) in [("en", &en, None), ("zh-CN", &zh, Some(&en))] {
        let report = validate_ui_screen(&screen, Some(primary), fallback, cfg);
        let errors: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.severity == UiDiagnosticSeverity::Error)
            .collect();
        assert!(
            report.ok && errors.is_empty(),
            "UI validation failed for locale `{name}`: {errors:?}"
        );
        assert_eq!(report.center_occlusion_pct, 0.0);
    }
}

#[test]
fn crypt_roguelike_simulation_matches_embedded_blueprint_and_delegates_to_gameplay() {
    assert_eq!(gameplay::crate_name(), "aetheria-gameplay");

    let root = project_root();
    let mut files = BTreeMap::new();
    collect_toml_files(&root, &root, &mut files);
    let registry = blueprint_schema_registry();
    let project = compile_project(&files, Some(&registry)).expect("compile crypt_roguelike");

    let (world, physics, state) =
        spawn_level(&project, BENCHMARK_LEVEL_ID, BENCHMARK_SEED).expect("spawn external level");
    let mut ext_sim = SimWorld::new(project, world, physics, ScriptRegistry::new(), 1_000, 16)
        .with_hooks(Box::new(BlueprintHooks::new(state)));

    let mut emb_sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 1_000, 16)
        .expect("build embedded sim");

    assert_eq!(ext_sim.last_hash(), emb_sim.last_hash());
    for _ in 0..10 {
        let input = InputFrame::new(0, 1, 0, 32767, 0, 0);
        let ext_rep = ext_sim.step(&[input]);
        let emb_rep = emb_sim.step(&[input]);
        assert_eq!(ext_rep.hash, emb_rep.hash);
    }
}
