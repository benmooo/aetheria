//! Unit tests for `aetheria-spec`.

use std::collections::BTreeMap;

use aetheria_ecs::{Component, SchemaRegistry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct HealthComp {
    hp_bp: i64,
    max_hp_bp: i64,
}

impl Component for HealthComp {
    const NAME: &'static str = "combat.health";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TagsComp(Vec<String>);

impl Component for TagsComp {
    const NAME: &'static str = "core.tags";
}

fn sample_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register::<HealthComp>();
    reg.register::<TagsComp>();
    reg
}

fn valid_project_files() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "crypt-delver"
name = "Crypt Delver"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 16384
tick_budget_us = 2000
checkpoint_every = 60
max_retained_checkpoints = 600

[budgets]
max_texture_px = 1024
max_asset_memory_bytes = 65536
max_collider_vertices = 32
max_rooms_per_floor = 64

[scripts.boss_phase2]
path = "scripts/boss_phase2.wasm"
fuel_per_tick = 500000
capabilities = ["read_world", "apply_impulse", "rng"]
"#
        .to_string(),
    );
    files.insert(
        "prefabs/actors.toml".to_string(),
        r#"
[prefab.actor_base]
components."core.tags" = ["actor"]

[prefab.actor_base.components."combat.health"]
hp_bp = 10000
max_hp_bp = 10000

[prefab.player]
extends = "actor_base"

[prefab.player.components."core.tags"]
value = ["actor", "player"]

[prefab.slime_basic]
extends = "actor_base"

[prefab.slime_basic.components."combat.health"]
hp_bp = 3000
max_hp_bp = 3000

[prefab.bolt_energy]
components."core.tags" = ["projectile"]
"#
        .to_string(),
    );
    files.insert(
        "tables/weapons.toml".to_string(),
        r#"
[weapon.pulse_carbine]
display_name = "Pulse Carbine"
rarity = "rare"
pattern = "burst"
burst_count = 3
burst_spacing_ticks = 4
cooldown_ticks = 24
projectile_prefab = "bolt_energy"
damage_bp = 1200
stamina_cost_bp = 800
knockback_impulse = 140.0
"#
        .to_string(),
    );
    files.insert(
        "tables/enemies.toml".to_string(),
        r#"
[enemy.slime_basic]
prefab = "slime_basic"
hp_bp = 3000
move_speed = 48.0
aggro_radius = 128.0
telegraph_ticks = 18
attack_cooldown_ticks = 45
damage_bp = 1000
loot_table = "enemy_common"
"#
        .to_string(),
    );
    files.insert(
        "tables/loot.toml".to_string(),
        r#"
[loot.enemy_common]
rolls = 1

[[loot.enemy_common.entries]]
item = "none"
weight_bp = 5500

[[loot.enemy_common.entries]]
item = "coin_bronze"
weight_bp = 3500

[[loot.enemy_common.entries]]
item = "potion_small"
weight_bp = 1000
"#
        .to_string(),
    );
    files.insert(
        "levels/floor_01_hub.toml".to_string(),
        r##"
[level]
id = "floor_01_hub"
tile_size = 16
theme = "crypt_slate"
encoding = "ascii"
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"E" = "spawn:slime_basic"
"X" = "door_exit"

layout = """
######
#P..E#
#...X#
######
"""

[[connections]]
door_id = "door_exit"
target_level = "floor_01_boss"
target_entry = "spawn_main"
"##
        .to_string(),
    );
    files.insert(
        "levels/floor_01_boss.toml".to_string(),
        r##"
[level]
id = "floor_01_boss"
tile_size = 16
theme = "crypt_slate"
encoding = "rle"
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"E" = "spawn:slime_basic"
"X" = "door_exit"

layout = """
6#
1#1P2.1E1#
1#3.1X1#
6#
"""
"##
        .to_string(),
    );
    files.insert(
        "invariants/core.toml".to_string(),
        r#"
[[invariant]]
id = "no_wall_tunneling"
kind = "max_penetration"
severity = "error"
max_depth = 1.0

[[invariant]]
id = "finite_transforms"
kind = "finite_components"
severity = "fatal"
components = ["core.transform2d", "core.velocity"]
"#
        .to_string(),
    );
    let digest = blake3::hash(b"png-bytes").to_hex().to_string();
    files.insert(
        "assets/manifest.toml".to_string(),
        format!(
            r##"
[palette]
max_colors = 4
allowed_hex = ["#0f172a", "#38bdf8"]

[[asset]]
id = "sprite_player_idle"
path = "assets/sprites/player_idle.png"
kind = "spritesheet"
blake3 = "{digest}"
width_px = 64
height_px = 16
frame_count = 4
bytes = 9
"##
        ),
    );
    files
}

#[test]
fn valid_full_project_compiles_and_postcard_round_trips() {
    let reg = sample_registry();
    let files = valid_project_files();
    let project = compile_project(&files, Some(&reg)).expect("valid project compiles");

    assert_eq!(project.manifest.project.id, "crypt-delver");
    assert_eq!(project.prefabs.len(), 4);
    assert_eq!(
        project.prefabs["player"].components["core.tags"],
        r#"["actor","player"]"#
    );
    assert_eq!(
        project.prefabs["player"].components["combat.health"],
        r#"{"hp_bp":10000,"max_hp_bp":10000}"#
    );

    // ASCII and RLE layouts decode identically!
    let hub = &project.levels["floor_01_hub"];
    let boss = &project.levels["floor_01_boss"];
    assert_eq!(hub.width, boss.width);
    assert_eq!(hub.height, boss.height);
    assert_eq!(hub.tiles, boss.tiles);
    assert_eq!(hub.tile_at(1, 1), Some("spawn:player"));
    assert_eq!(hub.tile_world_aabb(2, 1), (32.0, 16.0, 48.0, 32.0));

    // Asset byte verifier passes for matching content, fails on mismatch.
    let mut asset_bytes = BTreeMap::new();
    asset_bytes.insert(
        "assets/sprites/player_idle.png".to_string(),
        b"png-bytes".to_vec(),
    );
    assert!(verify_asset_bytes(project.assets.as_ref().expect("assets"), &asset_bytes).is_empty());
    asset_bytes.insert(
        "assets/sprites/player_idle.png".to_string(),
        b"tampered!".to_vec(),
    );
    assert!(!verify_asset_bytes(project.assets.as_ref().expect("assets"), &asset_bytes).is_empty());

    // Strict postcard round-trip on CompiledProject!
    let bytes = postcard::to_allocvec(&project).expect("serialize CompiledProject");
    let decoded: CompiledProject =
        postcard::from_bytes(&bytes).expect("deserialize CompiledProject");
    assert_eq!(project, decoded);
}

#[test]
fn spec_hash_is_deterministic_and_sensitive() {
    let files_a = valid_project_files();
    let mut files_b = BTreeMap::new();
    for (k, v) in files_a.iter().rev() {
        files_b.insert(format!("./{k}"), v.clone());
    }
    assert_eq!(compute_spec_hash(&files_a), compute_spec_hash(&files_b));

    let mut files_c = files_a.clone();
    files_c
        .get_mut("tables/loot.toml")
        .expect("loot")
        .push('\n');
    assert_ne!(compute_spec_hash(&files_a), compute_spec_hash(&files_c));
}

#[test]
fn unknown_field_is_rejected_with_line_and_column() {
    let mut files = valid_project_files();
    files
        .get_mut("game.toml")
        .expect("manifest")
        .push_str("\nextra_bogus = 123\n");
    let err = compile_project(&files, None).expect_err("must reject unknown field");
    assert!(!err.ok);
    let diag = err
        .diagnostics
        .iter()
        .find(|d| d.file == "game.toml" && d.message.contains("extra_bogus"))
        .expect("unknown field diagnostic");
    assert!(diag.line > 1);
    assert!(diag.column >= 1);
}

#[test]
fn loot_weights_not_summing_to_10000_fails_with_hint() {
    let mut files = valid_project_files();
    let loot = files.get_mut("tables/loot.toml").expect("loot");
    *loot = loot.replace("weight_bp = 1000", "weight_bp = 500");
    let err = compile_project(&files, None).expect_err("must reject bad loot sum");
    let diag = err
        .diagnostics
        .iter()
        .find(|d| d.rule_id == "loot_weights_sum_10000")
        .expect("loot_weights_sum_10000 diagnostic");
    assert!(diag.message.contains("9500"));
    assert!(diag.fix_hint.contains("500"));
}

#[test]
fn prefab_cycle_and_max_depth_are_caught() {
    let mut files = valid_project_files();
    files.insert(
        "prefabs/cycle.toml".to_string(),
        r#"
[prefab.loop_a]
extends = "loop_b"

[prefab.loop_b]
extends = "loop_a"
"#
        .to_string(),
    );
    let err = compile_project(&files, None).expect_err("must reject cycle");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "ERR_PREFAB_CYCLE")
    );

    // Depth 9 chain (> MAX_PREFAB_INHERITANCE_DEPTH = 8)
    let mut deep_files = valid_project_files();
    let mut deep_toml = String::from("[prefab.d0]\n");
    for i in 1..=9 {
        deep_toml.push_str(&format!("[prefab.d{i}]\nextends = \"d{}\"\n", i - 1));
    }
    deep_files.insert("prefabs/deep.toml".to_string(), deep_toml);
    let err = compile_project(&deep_files, None).expect_err("must reject deep chain");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "prefab_inheritance_depth")
    );
}

#[test]
fn unknown_legend_glyph_and_non_rectangular_level_report_exact_location() {
    let mut files = valid_project_files();
    let hub = files.get_mut("levels/floor_01_hub.toml").expect("hub");
    *hub = hub.replace("#P..E#", "#P.ZE#");
    let err = compile_project(&files, None).expect_err("must reject unknown glyph");
    let diag = err
        .diagnostics
        .iter()
        .find(|d| d.rule_id == "unknown_legend_glyph")
        .expect("unknown_legend_glyph diagnostic");
    assert_eq!(diag.column, 4);
    assert!(diag.message.contains('Z'));

    let mut non_rect = valid_project_files();
    let hub2 = non_rect.get_mut("levels/floor_01_hub.toml").expect("hub");
    *hub2 = hub2.replace("#...X#", "#..X#");
    let err = compile_project(&non_rect, None).expect_err("must reject non-rectangular layout");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "non_rectangular_layout")
    );
}

#[test]
fn missing_cross_references_are_reported() {
    let mut files = valid_project_files();
    files
        .get_mut("tables/weapons.toml")
        .expect("weapons")
        .push_str(
            r#"
[weapon.ghost_bow]
display_name = "Ghost Bow"
rarity = "common"
pattern = "single"
cooldown_ticks = 15
projectile_prefab = "missing_arrow"
damage_bp = 500
stamina_cost_bp = 100
knockback_impulse = 10.0
"#,
        );
    let hub = files.get_mut("levels/floor_01_hub.toml").expect("hub");
    *hub = hub.replace("floor_01_boss", "floor_99_nowhere");
    let enemies = files.get_mut("tables/enemies.toml").expect("enemies");
    *enemies = enemies.replace("enemy_common", "missing_loot");

    let err = compile_project(&files, None).expect_err("must reject missing refs");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "missing_prefab_ref")
    );
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "missing_loot_table_ref")
    );
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "missing_level_ref")
    );
}

#[test]
fn asset_and_manifest_budget_violations_are_caught() {
    let mut files = valid_project_files();
    let manifest = files.get_mut("assets/manifest.toml").expect("assets");
    *manifest = manifest.replace("width_px = 64", "width_px = 4096");
    *manifest = manifest.replace("bytes = 9", "bytes = 999999");

    let err = compile_project(&files, None).expect_err("must reject budget violation");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "asset_dimension_budget_exceeded")
    );
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "asset_memory_budget_exceeded")
    );

    let mut cap_files = valid_project_files();
    let g = cap_files.get_mut("game.toml").expect("game.toml");
    *g = g.replace("\"rng\"", "\"root_shell\"");
    let err = compile_project(&cap_files, None).expect_err("must reject unknown cap");
    assert!(
        err.diagnostics
            .iter()
            .any(|d| d.rule_id == "unknown_script_capability")
    );
}
