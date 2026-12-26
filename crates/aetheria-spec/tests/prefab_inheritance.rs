use std::collections::BTreeMap;

use aetheria_spec::{
    MAX_PREFAB_INHERITANCE_DEPTH, PrefabFile, PrefabInheritanceError, compile_project,
    resolve_prefab_inheritance,
};

fn parse_prefabs(src: &str) -> BTreeMap<String, aetheria_spec::PrefabDef> {
    let file: PrefabFile = toml::from_str(src).expect("valid prefab TOML");
    file.prefab
}

#[test]
fn resolves_multilevel_inheritance_with_field_level_overrides() {
    let raw = parse_prefabs(
        r#"
[prefab.entity_base]
components."core.tags" = ["entity"]

[prefab.entity_base.components."combat.health"]
hp_bp = 10000
max_hp_bp = 10000

[prefab.entity_base.components."stats"]
speed = 50
armor = 5
meta = { tier = 1, faction = "neutral" }

[prefab.enemy_base]
extends = "entity_base"

[prefab.enemy_base.components."stats"]
armor = 10
meta = { faction = "hostile" }

[prefab.boss_warden]
extends = "enemy_base"

[prefab.boss_warden.components."combat.health"]
hp_bp = 50000

[prefab.boss_warden.components."stats"]
speed = 80
"#,
    );

    let resolved = resolve_prefab_inheritance(&raw).expect("inheritance resolves");
    let boss = &resolved["boss_warden"];

    let health = boss.components["combat.health"].as_table().unwrap();
    assert_eq!(health["hp_bp"].as_integer(), Some(50000));
    assert_eq!(health["max_hp_bp"].as_integer(), Some(10000));

    let stats = boss.components["stats"].as_table().unwrap();
    assert_eq!(stats["speed"].as_integer(), Some(80));
    assert_eq!(stats["armor"].as_integer(), Some(10));
    let meta = stats["meta"].as_table().unwrap();
    assert_eq!(meta["tier"].as_integer(), Some(1));
    assert_eq!(meta["faction"].as_str(), Some("hostile"));

    assert_eq!(
        boss.components["core.tags"].as_array().unwrap()[0].as_str(),
        Some("entity")
    );
}

#[test]
fn backward_compatible_without_extends_field() {
    let raw = parse_prefabs(
        r#"
[prefab.crate_wood]
components."physics.mass" = 12
"#,
    );
    assert_eq!(raw["crate_wood"].extends, None);
    let resolved = resolve_prefab_inheritance(&raw).unwrap();
    assert_eq!(
        resolved["crate_wood"].components["physics.mass"].as_integer(),
        Some(12)
    );
}

#[test]
fn reports_missing_parent_error() {
    let raw = parse_prefabs(
        r#"
[prefab.orphan]
extends = "does_not_exist"
"#,
    );
    let err = resolve_prefab_inheritance(&raw).unwrap_err();
    assert_eq!(
        err,
        PrefabInheritanceError::MissingParent {
            prefab: "orphan".into(),
            parent: "does_not_exist".into(),
        }
    );
}

#[test]
fn detects_direct_and_self_cycles() {
    let self_cycle = parse_prefabs(
        r#"
[prefab.self_ref]
extends = "self_ref"
"#,
    );
    assert_eq!(
        resolve_prefab_inheritance(&self_cycle).unwrap_err(),
        PrefabInheritanceError::CycleDetected {
            chain: vec!["self_ref".into(), "self_ref".into()],
        }
    );

    let pair_cycle = parse_prefabs(
        r#"
[prefab.a]
extends = "b"

[prefab.b]
extends = "a"
"#,
    );
    assert_eq!(
        resolve_prefab_inheritance(&pair_cycle).unwrap_err(),
        PrefabInheritanceError::CycleDetected {
            chain: vec!["a".into(), "b".into(), "a".into()],
        }
    );
}

#[test]
fn enforces_max_inheritance_depth() {
    let mut toml_src = String::from("[prefab.d0]\ncomponents.\"a\" = 1\n");
    for i in 1..=(MAX_PREFAB_INHERITANCE_DEPTH + 1) {
        toml_src.push_str(&format!("[prefab.d{i}]\nextends = \"d{}\"\n", i - 1));
    }
    let raw = parse_prefabs(&toml_src);
    assert!(matches!(
        resolve_prefab_inheritance(&raw).unwrap_err(),
        PrefabInheritanceError::MaxDepthExceeded { max_depth, .. }
            if max_depth == MAX_PREFAB_INHERITANCE_DEPTH
    ));
}

#[test]
fn compile_project_merges_inherited_component_fields() {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "inherit-test"
name = "Inherit Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 256
tick_budget_us = 2000
checkpoint_every = 60
max_retained_checkpoints = 600

[budgets]
max_texture_px = 1024
max_asset_memory_bytes = 65536
max_collider_vertices = 32
max_rooms_per_floor = 64
"#
        .to_string(),
    );
    files.insert(
        "prefabs/items.toml".to_string(),
        r#"
[prefab.base_actor]
[prefab.base_actor.components."custom.stats"]
hp = 100
speed = 5

[prefab.fast_actor]
extends = "base_actor"
[prefab.fast_actor.components."custom.stats"]
speed = 12
"#
        .to_string(),
    );

    let compiled = compile_project(&files, None).expect("project compiled");
    let stats_json = &compiled.prefabs["fast_actor"].components["custom.stats"];
    assert_eq!(stats_json, r#"{"hp":100,"speed":12}"#);
}
