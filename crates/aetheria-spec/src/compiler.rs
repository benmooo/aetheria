//! In-memory project spec compiler producing a `postcard`-safe [`CompiledProject`].

use std::collections::BTreeMap;

use aetheria_ecs::SchemaRegistry;
use aetheria_math::{StateHash, StateHasher};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::assets::{AssetManifest, validate_asset_manifest};
use crate::autotile::{AutoTileMode, LevelAutotileMap, resolve_level_autotiles};
use crate::diagnostic::{
    Diagnostic, DiagnosticSeverity, ValidationReport, find_line_col, toml_error_to_diagnostic,
};
use crate::input_map::{InputActionMapSpec, validate_input_action_map};
use crate::invariants::{InvariantDef, InvariantFile, validate_invariants};
use crate::levels::{CompiledLevel, LevelFile, compile_level, validate_level_connections};
use crate::manifest::{GameManifest, validate_manifest};
use crate::prefabs::{CompiledPrefab, PrefabFile, RawPrefabEntry, compile_prefabs};
use crate::sprites::{SpriteSheetSpec, canonicalize_sprite_sheet, validate_sprite_sheet};
use crate::tables::{
    EnemyDef, EnemyTableFile, LootTableDef, LootTableFile, WeaponDef, WeaponTableFile,
    validate_enemies, validate_loot_tables, validate_weapons,
};

/// Domain-separation prefix for `spec_hash` computation.
pub const SPEC_HASH_DOMAIN: &[u8] = b"aetheria:spec:v1:";

/// Fully validated, compiled, `postcard`-safe project specification bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompiledProject {
    /// Root `game.toml` manifest.
    pub manifest: GameManifest,
    /// Inheritance-resolved prefabs keyed by prefab ID.
    pub prefabs: BTreeMap<String, CompiledPrefab>,
    /// Weapon definitions keyed by weapon ID.
    pub weapons: BTreeMap<String, WeaponDef>,
    /// Enemy definitions keyed by enemy ID.
    pub enemies: BTreeMap<String, EnemyDef>,
    /// Loot tables keyed by table ID.
    pub loot_tables: BTreeMap<String, LootTableDef>,
    /// Compiled Y-down rectangular levels keyed by level ID.
    pub levels: BTreeMap<String, CompiledLevel>,
    /// Declarative invariant rules in deterministic `(file, order)` sequence.
    pub invariants: Vec<InvariantDef>,
    /// Optional asset manifest.
    pub assets: Option<AssetManifest>,
    /// Declarative sprite sheets loaded from `assets/sprites/*.toml`, keyed by sprite ID.
    #[serde(default)]
    pub sprites: BTreeMap<String, SpriteSheetSpec>,
    /// Optional declarative action map loaded from `input.toml`.
    #[serde(default)]
    pub input_map: Option<InputActionMapSpec>,
    /// Deterministic 8-bit blob auto-tile variant maps keyed by level ID.
    #[serde(default)]
    pub level_autotiles: BTreeMap<String, LevelAutotileMap>,
    /// Deterministic `BLAKE3` digest over all sorted `(path, content)` input files.
    pub spec_hash: StateHash,
}

/// Normalizes a project-relative file path to forward slashes without leading `./`.
fn normalize_path(path: &str) -> String {
    let slashed = path.replace('\\', "/");
    let trimmed = slashed.strip_prefix("./").unwrap_or(&slashed);
    trimmed.to_string()
}

/// Computes the deterministic `BLAKE3` `spec_hash` over sorted `(path, content)` pairs.
pub fn compute_spec_hash(files: &BTreeMap<String, String>) -> StateHash {
    let normalized: BTreeMap<String, &str> = files
        .iter()
        .map(|(k, v)| (normalize_path(k), v.as_str()))
        .collect();
    let mut hasher = StateHasher::new();
    hasher.update_bytes(SPEC_HASH_DOMAIN);
    hasher.update_u64(normalized.len() as u64);
    for (path, content) in normalized {
        hasher.update_str(&path);
        hasher.update_str(content);
    }
    hasher.finalize()
}

/// Compiles and validates an in-memory Aetheria project.
///
/// Accepts file contents directly (`path -> UTF-8 TOML`) so compilation remains
/// pure, deterministic, and `wasm32-unknown-unknown` portable with zero filesystem I/O.
pub fn compile_project(
    files: &BTreeMap<String, String>,
    registry: Option<&SchemaRegistry>,
) -> Result<CompiledProject, ValidationReport> {
    let norm_files: BTreeMap<String, &str> = files
        .iter()
        .map(|(k, v)| (normalize_path(k), v.as_str()))
        .collect();
    let spec_hash = compute_spec_hash(files);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    // 1. Parse & validate root `game.toml`.
    let parsed_manifest: Option<GameManifest> = match norm_files.get("game.toml") {
        Some(&src) => match toml::from_str::<GameManifest>(src) {
            Ok(manifest) => {
                validate_manifest("game.toml", src, &manifest, &mut diagnostics);
                Some(manifest)
            }
            Err(err) => {
                diagnostics.push(toml_error_to_diagnostic(
                    "game.toml",
                    src,
                    &err,
                    "invalid_game_manifest",
                ));
                None
            }
        },
        None => {
            diagnostics.push(Diagnostic::new(
                "game.toml",
                1,
                1,
                "missing_game_manifest",
                DiagnosticSeverity::Error,
                "Required root project manifest `game.toml` is missing.",
                "Add a valid `game.toml` file at the project root.",
            ));
            None
        }
    };

    let paths = parsed_manifest
        .as_ref()
        .map(|m| m.paths.clone())
        .unwrap_or_default();
    let budgets = parsed_manifest
        .as_ref()
        .map(|m| m.budgets.clone())
        .unwrap_or_default();

    let prefabs_prefix = format!("{}/", normalize_path(&paths.prefabs).trim_end_matches('/'));
    let tables_prefix = format!("{}/", normalize_path(&paths.tables).trim_end_matches('/'));
    let levels_prefix = format!("{}/", normalize_path(&paths.levels).trim_end_matches('/'));
    let invariants_prefix = format!(
        "{}/",
        normalize_path(&paths.invariants).trim_end_matches('/')
    );
    let assets_path = normalize_path(&paths.assets);

    // 2. Collect raw prefabs.
    let mut raw_prefabs: BTreeMap<String, RawPrefabEntry> = BTreeMap::new();
    for (path, &src) in &norm_files {
        if path.starts_with(&prefabs_prefix) && path.ends_with(".toml") {
            match toml::from_str::<PrefabFile>(src) {
                Ok(pf) => {
                    for (id, def) in pf.prefab {
                        if let Some(existing) = raw_prefabs.get(&id) {
                            let (line, col) = find_line_col(src, &id);
                            diagnostics.push(Diagnostic::new(
                                path,
                                line,
                                col,
                                "duplicate_prefab_id",
                                DiagnosticSeverity::Error,
                                format!(
                                    "Duplicate prefab `{id}` (already defined in `{}`).",
                                    existing.file
                                ),
                                "Rename one of the conflicting prefab definitions.",
                            ));
                            continue;
                        }
                        raw_prefabs.insert(
                            id,
                            RawPrefabEntry {
                                file: path.clone(),
                                source: src.to_string(),
                                def,
                            },
                        );
                    }
                }
                Err(err) => diagnostics.push(toml_error_to_diagnostic(
                    path,
                    src,
                    &err,
                    "invalid_prefab_toml",
                )),
            }
        }
    }
    let prefabs = compile_prefabs(&raw_prefabs, registry, &mut diagnostics);

    // 3. Parse tuning tables (`weapons.toml`, `enemies.toml`, `loot.toml`).
    let mut weapons: BTreeMap<String, WeaponDef> = BTreeMap::new();
    let mut weapon_sources: Vec<(String, String)> = Vec::new();
    let mut enemies: BTreeMap<String, EnemyDef> = BTreeMap::new();
    let mut enemy_sources: Vec<(String, String)> = Vec::new();
    let mut loot_tables: BTreeMap<String, LootTableDef> = BTreeMap::new();

    for (path, &src) in &norm_files {
        if !path.starts_with(&tables_prefix) || !path.ends_with(".toml") {
            continue;
        }
        let rel = &path[tables_prefix.len()..];
        match rel {
            "weapons.toml" => match toml::from_str::<WeaponTableFile>(src) {
                Ok(wf) => {
                    for (id, def) in wf.weapon {
                        weapons.insert(id, def);
                    }
                    weapon_sources.push((path.clone(), src.to_string()));
                }
                Err(err) => diagnostics.push(toml_error_to_diagnostic(
                    path,
                    src,
                    &err,
                    "invalid_weapon_table",
                )),
            },
            "enemies.toml" => match toml::from_str::<EnemyTableFile>(src) {
                Ok(ef) => {
                    for (id, def) in ef.enemy {
                        enemies.insert(id, def);
                    }
                    enemy_sources.push((path.clone(), src.to_string()));
                }
                Err(err) => diagnostics.push(toml_error_to_diagnostic(
                    path,
                    src,
                    &err,
                    "invalid_enemy_table",
                )),
            },
            "loot.toml" => match toml::from_str::<LootTableFile>(src) {
                Ok(lf) => {
                    validate_loot_tables(path, src, &lf.loot, &mut diagnostics);
                    for (id, def) in lf.loot {
                        loot_tables.insert(id, def);
                    }
                }
                Err(err) => diagnostics.push(toml_error_to_diagnostic(
                    path,
                    src,
                    &err,
                    "invalid_loot_table",
                )),
            },
            other => diagnostics.push(Diagnostic::new(
                path,
                1,
                1,
                "unknown_table_file",
                DiagnosticSeverity::Warn,
                format!("Unrecognized tuning table file `{other}`."),
                "Use weapons.toml, enemies.toml, or loot.toml under [paths].tables.",
            )),
        }
    }

    for (path, src) in &weapon_sources {
        validate_weapons(path, src, &mut weapons, &prefabs, &mut diagnostics);
    }
    for (path, src) in &enemy_sources {
        validate_enemies(
            path,
            src,
            &mut enemies,
            &prefabs,
            &loot_tables,
            &mut diagnostics,
        );
    }

    // 4. Parse & compile levels.
    let mut levels: BTreeMap<String, CompiledLevel> = BTreeMap::new();
    let mut level_sources: BTreeMap<String, (String, String)> = BTreeMap::new();

    for (path, &src) in &norm_files {
        if !path.starts_with(&levels_prefix) || !path.ends_with(".toml") {
            continue;
        }
        match toml::from_str::<LevelFile>(src) {
            Ok(raw_level) => {
                if let Some(compiled) = compile_level(path, src, &raw_level, &mut diagnostics) {
                    if let Some((existing_file, _)) = level_sources.get(&compiled.id) {
                        let (line, col) = find_line_col(src, &compiled.id);
                        diagnostics.push(Diagnostic::new(
                            path,
                            line,
                            col,
                            "duplicate_level_id",
                            DiagnosticSeverity::Error,
                            format!(
                                "Duplicate level id `{}` (already defined in `{existing_file}`).",
                                compiled.id
                            ),
                            "Assign a unique [level].id to each level file.",
                        ));
                        continue;
                    }
                    level_sources.insert(compiled.id.clone(), (path.clone(), src.to_string()));
                    levels.insert(compiled.id.clone(), compiled);
                }
            }
            Err(err) => {
                diagnostics.push(toml_error_to_diagnostic(
                    path,
                    src,
                    &err,
                    "invalid_level_toml",
                ));
            }
        }
    }
    validate_level_connections(&level_sources, &levels, &mut diagnostics);
    let level_autotiles: BTreeMap<String, LevelAutotileMap> = levels
        .iter()
        .map(|(level_id, compiled)| {
            (
                level_id.clone(),
                resolve_level_autotiles(compiled, AutoTileMode::Blob8Bit, true),
            )
        })
        .collect();

    // 5. Parse & validate invariants.
    let mut invariants: Vec<InvariantDef> = Vec::new();
    for (path, &src) in &norm_files {
        if !path.starts_with(&invariants_prefix) || !path.ends_with(".toml") {
            continue;
        }
        // `invariants/feel.toml` holds FeelBands ([feel]/[bands]) consumed by aetheria-verify.
        if path.ends_with("/feel.toml") {
            continue;
        }
        match toml::from_str::<InvariantFile>(src) {
            Ok(mut inv_file) => {
                validate_invariants(path, src, &mut inv_file.invariant, &mut diagnostics);
                invariants.extend(inv_file.invariant);
            }
            Err(err) => diagnostics.push(toml_error_to_diagnostic(
                path,
                src,
                &err,
                "invalid_invariant_toml",
            )),
        }
    }

    // 6. Optional asset manifest.
    let assets: Option<AssetManifest> = if let Some(&src) = norm_files.get(&assets_path) {
        match toml::from_str::<AssetManifest>(src) {
            Ok(manifest) => {
                validate_asset_manifest(&assets_path, src, &manifest, &budgets, &mut diagnostics);
                Some(manifest)
            }
            Err(err) => {
                diagnostics.push(toml_error_to_diagnostic(
                    &assets_path,
                    src,
                    &err,
                    "invalid_asset_manifest",
                ));
                None
            }
        }
    } else {
        None
    };

    // 7. Optional declarative sprite sheets (`assets/sprites/*.toml`).
    let mut sprites: BTreeMap<String, SpriteSheetSpec> = BTreeMap::new();
    let mut sprite_sources: BTreeMap<String, String> = BTreeMap::new();
    for (path, &src) in &norm_files {
        if !path.starts_with("assets/sprites/") || !path.ends_with(".toml") {
            continue;
        }
        match toml::from_str::<SpriteSheetSpec>(src) {
            Ok(mut spec) => {
                canonicalize_sprite_sheet(&mut spec);
                validate_sprite_sheet(path, src, &spec, assets.as_ref(), &mut diagnostics);
                let sprite_id = spec.sprite.id.clone();
                if let Some(existing_file) = sprite_sources.get(&sprite_id) {
                    let (line, col) = find_line_col(src, &sprite_id);
                    diagnostics.push(Diagnostic::new(
                        path,
                        line,
                        col,
                        "duplicate_sprite_id",
                        DiagnosticSeverity::Error,
                        format!(
                            "Duplicate sprite id `{sprite_id}` (already defined in `{existing_file}`)."
                        ),
                        "Assign a unique [sprite].id to each sprite sheet file.",
                    ));
                    continue;
                }
                sprite_sources.insert(sprite_id.clone(), path.clone());
                sprites.insert(sprite_id, spec);
            }
            Err(err) => diagnostics.push(toml_error_to_diagnostic(
                path,
                src,
                &err,
                "invalid_sprite_toml",
            )),
        }
    }

    // 8. Optional root `input.toml` ActionMap.
    let input_map: Option<InputActionMapSpec> = if let Some(&src) = norm_files.get("input.toml") {
        match toml::from_str::<InputActionMapSpec>(src) {
            Ok(spec) => {
                validate_input_action_map("input.toml", src, &spec, &mut diagnostics);
                Some(spec)
            }
            Err(err) => {
                diagnostics.push(toml_error_to_diagnostic(
                    "input.toml",
                    src,
                    &err,
                    "invalid_input_map_toml",
                ));
                None
            }
        }
    } else {
        None
    };

    let report = ValidationReport::finalize(spec_hash, diagnostics);
    if !report.ok {
        return Err(report);
    }

    let Some(manifest) = parsed_manifest else {
        return Err(report);
    };

    Ok(CompiledProject {
        manifest,
        prefabs,
        weapons,
        enemies,
        loot_tables,
        levels,
        invariants,
        assets,
        sprites,
        input_map,
        level_autotiles,
        spec_hash,
    })
}
