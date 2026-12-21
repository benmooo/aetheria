//! Tuning table models (`tables/weapons.toml`, `tables/enemies.toml`, `tables/loot.toml`).

use std::collections::BTreeMap;

use aetheria_math::{LOOT_WEIGHT_TOTAL, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col};
use crate::prefabs::CompiledPrefab;

fn default_burst_count() -> u8 {
    1
}

/// Attack firing pattern for a weapon definition.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeaponPattern {
    /// Single projectile or hit.
    Single,
    /// Multi-shot timed burst.
    Burst,
    /// Angular spread volley.
    Spread,
    /// Melee sweep arc.
    MeleeArc,
}

/// Raw `tables/weapons.toml` file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponTableFile {
    /// Map of weapon ID to definition.
    #[serde(default)]
    pub weapon: BTreeMap<String, WeaponDef>,
}

/// Single `[weapon.<id>]` entry (`postcard`-safe).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    /// Display name for UI/digests.
    pub display_name: String,
    /// Rarity tier label (e.g., `"common"`, `"rare"`).
    pub rarity: String,
    /// Attack pattern.
    pub pattern: WeaponPattern,
    /// Shots per burst (default `1`).
    #[serde(default = "default_burst_count")]
    pub burst_count: u8,
    /// Ticks between shots in a burst.
    #[serde(default)]
    pub burst_spacing_ticks: u32,
    /// Cooldown in discrete ticks before next attack.
    pub cooldown_ticks: u32,
    /// Optional projectile prefab ID (required for projectile patterns).
    #[serde(default)]
    pub projectile_prefab: Option<String>,
    /// Damage in basis points (`100 bp = 1.00`).
    pub damage_bp: i64,
    /// Stamina cost in basis points.
    pub stamina_cost_bp: i64,
    /// Knockback impulse magnitude in world units.
    pub knockback_impulse: f32,
}

/// Raw `tables/enemies.toml` file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnemyTableFile {
    /// Map of enemy ID to definition.
    #[serde(default)]
    pub enemy: BTreeMap<String, EnemyDef>,
}

/// Single `[enemy.<id>]` entry (`postcard`-safe).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnemyDef {
    /// Spawn prefab ID.
    pub prefab: String,
    /// Max health in basis points.
    pub hp_bp: i64,
    /// Movement speed in world units per second.
    pub move_speed: f32,
    /// Aggro detection radius in world units.
    pub aggro_radius: f32,
    /// Telegraph warning duration in ticks.
    pub telegraph_ticks: u32,
    /// Recovery cooldown after attacking in ticks.
    pub attack_cooldown_ticks: u32,
    /// Attack damage in basis points.
    pub damage_bp: i64,
    /// Loot table ID rolled on defeat.
    pub loot_table: String,
}

/// Raw `tables/loot.toml` file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootTableFile {
    /// Map of loot table ID to definition.
    #[serde(default)]
    pub loot: BTreeMap<String, LootTableDef>,
}

/// Single `[loot.<id>]` table (`postcard`-safe).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LootTableDef {
    /// Number of independent rolls per drop.
    pub rolls: u32,
    /// Weighted entries whose `weight_bp` values must sum to exactly `10_000`.
    pub entries: Vec<LootEntry>,
}

/// Single weighted loot entry (`[[loot.<id>.entries]]`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LootEntry {
    /// Item identifier (or `"none"`).
    pub item: String,
    /// Drop weight in basis points (`weight_bp >= 0`).
    pub weight_bp: i64,
}

/// Canonicalizes float fields and validates weapon definitions + prefab cross-references.
pub(crate) fn validate_weapons(
    file: &str,
    source: &str,
    weapons: &mut BTreeMap<String, WeaponDef>,
    prefabs: &BTreeMap<String, CompiledPrefab>,
    out: &mut Vec<Diagnostic>,
) {
    for (id, def) in weapons.iter_mut() {
        let (line, col) = find_line_col(source, id);
        if !def.knockback_impulse.is_finite() || def.knockback_impulse < 0.0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_weapon_value",
                DiagnosticSeverity::Error,
                format!(
                    "Weapon `{id}` knockback_impulse ({}) must be finite and >= 0.",
                    def.knockback_impulse
                ),
                "Set knockback_impulse to a finite non-negative number.",
            ));
        } else {
            def.knockback_impulse = canonicalize_f32(def.knockback_impulse);
        }
        if def.damage_bp < 0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_weapon_value",
                DiagnosticSeverity::Error,
                format!("Weapon `{id}` damage_bp ({}) must be >= 0.", def.damage_bp),
                "Set damage_bp to a non-negative integer in basis points.",
            ));
        }
        if def.stamina_cost_bp < 0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_weapon_value",
                DiagnosticSeverity::Error,
                format!(
                    "Weapon `{id}` stamina_cost_bp ({}) must be >= 0.",
                    def.stamina_cost_bp
                ),
                "Set stamina_cost_bp to a non-negative integer in basis points.",
            ));
        }
        if def.burst_count == 0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_weapon_value",
                DiagnosticSeverity::Error,
                format!("Weapon `{id}` burst_count must be >= 1."),
                "Set burst_count to at least 1.",
            ));
        }
        if let Some(proj) = &def.projectile_prefab
            && !prefabs.contains_key(proj)
        {
            let (pline, pcol) = find_line_col(source, proj);
            out.push(Diagnostic::new(
                file,
                pline,
                pcol,
                "missing_prefab_ref",
                DiagnosticSeverity::Error,
                format!("Weapon `{id}` references unknown projectile_prefab `{proj}`."),
                format!("Define [prefab.{proj}] in prefabs/*.toml or update projectile_prefab."),
            ));
        }
    }
}

/// Canonicalizes float fields and validates enemy definitions + prefab/loot cross-references.
pub(crate) fn validate_enemies(
    file: &str,
    source: &str,
    enemies: &mut BTreeMap<String, EnemyDef>,
    prefabs: &BTreeMap<String, CompiledPrefab>,
    loot_tables: &BTreeMap<String, LootTableDef>,
    out: &mut Vec<Diagnostic>,
) {
    for (id, def) in enemies.iter_mut() {
        let (line, col) = find_line_col(source, id);
        if def.hp_bp <= 0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_enemy_value",
                DiagnosticSeverity::Error,
                format!("Enemy `{id}` hp_bp ({}) must be > 0.", def.hp_bp),
                "Set hp_bp to a positive integer in basis points.",
            ));
        }
        if def.damage_bp < 0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_enemy_value",
                DiagnosticSeverity::Error,
                format!("Enemy `{id}` damage_bp ({}) must be >= 0.", def.damage_bp),
                "Set damage_bp to a non-negative integer in basis points.",
            ));
        }
        if !def.move_speed.is_finite() || def.move_speed < 0.0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_enemy_value",
                DiagnosticSeverity::Error,
                format!(
                    "Enemy `{id}` move_speed ({}) must be finite and >= 0.",
                    def.move_speed
                ),
                "Set move_speed to a finite non-negative number.",
            ));
        } else {
            def.move_speed = canonicalize_f32(def.move_speed);
        }
        if !def.aggro_radius.is_finite() || def.aggro_radius < 0.0 {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_enemy_value",
                DiagnosticSeverity::Error,
                format!(
                    "Enemy `{id}` aggro_radius ({}) must be finite and >= 0.",
                    def.aggro_radius
                ),
                "Set aggro_radius to a finite non-negative number.",
            ));
        } else {
            def.aggro_radius = canonicalize_f32(def.aggro_radius);
        }
        if !prefabs.contains_key(&def.prefab) {
            let (pline, pcol) = find_line_col(source, &def.prefab);
            out.push(Diagnostic::new(
                file,
                pline,
                pcol,
                "missing_prefab_ref",
                DiagnosticSeverity::Error,
                format!("Enemy `{id}` references unknown prefab `{}`.", def.prefab),
                format!(
                    "Define [prefab.{}] in prefabs/*.toml or fix enemy.prefab.",
                    def.prefab
                ),
            ));
        }
        if !loot_tables.contains_key(&def.loot_table) {
            let (lline, lcol) = find_line_col(source, &def.loot_table);
            out.push(Diagnostic::new(
                file,
                lline,
                lcol,
                "missing_loot_table_ref",
                DiagnosticSeverity::Error,
                format!(
                    "Enemy `{id}` references unknown loot_table `{}`.",
                    def.loot_table
                ),
                format!(
                    "Define [loot.{}] in tables/loot.toml or fix enemy.loot_table.",
                    def.loot_table
                ),
            ));
        }
    }
}

/// Validates loot tables, enforcing `loot_weights_sum_10000` with exact delta fix hints.
pub(crate) fn validate_loot_tables(
    file: &str,
    source: &str,
    loot_tables: &BTreeMap<String, LootTableDef>,
    out: &mut Vec<Diagnostic>,
) {
    for (id, table) in loot_tables {
        let (line, col) = find_line_col(source, id);
        if table.entries.is_empty() {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "loot_weights_sum_10000",
                DiagnosticSeverity::Error,
                format!(
                    "Loot table `{id}` has no entries (weight sum 0, expected {LOOT_WEIGHT_TOTAL})."
                ),
                format!("Add [[loot.{id}.entries]] items whose weight_bp values sum to {LOOT_WEIGHT_TOTAL}."),
            ));
            continue;
        }

        let mut sum: i128 = 0;
        let mut negative_seen = false;
        for entry in &table.entries {
            if entry.weight_bp < 0 {
                negative_seen = true;
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "invalid_loot_weight",
                    DiagnosticSeverity::Error,
                    format!(
                        "Loot table `{id}` entry `{}` has negative weight_bp {}.",
                        entry.item, entry.weight_bp
                    ),
                    "Set weight_bp to a non-negative integer.",
                ));
            }
            sum += i128::from(entry.weight_bp);
        }

        let target = i128::from(LOOT_WEIGHT_TOTAL);
        if !negative_seen && sum != target {
            let delta = target - sum;
            let action = if delta > 0 {
                format!("Add {delta} to")
            } else {
                format!("Subtract {} from", -delta)
            };
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "loot_weights_sum_10000",
                DiagnosticSeverity::Error,
                format!(
                    "Loot table `{id}` weights sum to {sum}, must equal exactly {LOOT_WEIGHT_TOTAL}."
                ),
                format!("{action} entry weight_bp values in [loot.{id}] so the total is {LOOT_WEIGHT_TOTAL}."),
            ));
        }
    }
}
