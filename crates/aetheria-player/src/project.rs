//! Multi-game project loader supporting both `crypt_roguelike` (top-down blueprint)
//! and `skybound_platformer` (2D precision platformer) from disk (`--project <dir>`)
//! or in-memory file maps (`wasm32`-clean).

use std::collections::BTreeMap;

use aetheria_audio::{AudioTableSpec, parse_audio_table};
use aetheria_blueprint::gameplay::{
    Aabb2D, CheckpointState, HazardZone, OneWayLedge, PlatformerHooks, PlatformerInputMapping,
    PlatformerState, ShardPickup,
};
use aetheria_blueprint::{
    BlueprintError, BlueprintHooks, Health, Transform2D, Velocity, blueprint_schema_registry,
    spawn_level,
};
use aetheria_math::{StateHash, Vec2, canonicalize_f32};
use aetheria_sim::{PhaseContext, SimError, SimHooks, SimWorld};
use aetheria_spec::input_map::InputActionMapSpec;
use aetheria_spec::{CompiledLevel, CompiledProject, compile_project};
use aetheria_ui::{LocaleCatalog, LocaleTable, UiScreenSpec, parse_ui_screen_toml};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::runtime::{default_audio_table, default_hud_screen, default_locale_catalog};

/// Detected gameplay driver genre for a loaded Aetheria project.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum GameGenre {
    /// Top-down action roguelike (`aetheria-blueprint`).
    #[default]
    Roguelike,
    /// 2D precision platformer (`aetheria-gameplay::PlatformerHooks`).
    Platformer,
}

/// Errors produced when reading, compiling, or instantiating a game project.
#[derive(Debug, Error)]
pub enum ProjectLoadError {
    /// Filesystem I/O error while scanning `--project <dir>`.
    #[error("project I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Spec compilation failed with validation diagnostics.
    #[error("project spec validation failed with {0} diagnostic(s)")]
    SpecValidation(usize),
    /// Blueprint or level spawning error.
    #[error("blueprint spawn error: {0}")]
    Blueprint(#[from] BlueprintError),
    /// Audio table parsing error.
    #[error("audio table error: {0}")]
    AudioTable(String),
    /// UI screen TOML parsing error.
    #[error("UI screen error: {0}")]
    Ui(String),
    /// Missing level in compiled project.
    #[error("project `{project_id}` contains no levels")]
    NoLevels {
        /// Project ID from `game.toml`.
        project_id: String,
    },
    /// Invalid project path.
    #[error("invalid project directory `{0}`")]
    InvalidPath(String),
}

/// Validated, ready-to-play game project bundle loaded from disk or memory.
#[derive(Clone, Debug)]
pub struct LoadedGameProject {
    /// Sanitized game identifier suitable for `MetaSave.game_id`.
    pub game_id: String,
    /// Compiled simulation specification.
    pub project: CompiledProject,
    /// Detected simulation driver genre.
    pub genre: GameGenre,
    /// Default starting level ID.
    pub default_level_id: String,
    /// Loaded `tables/audio.toml` spec (falls back to built-in default if absent).
    pub audio_table: AudioTableSpec,
    /// Loaded `ui/hud.toml` screen (falls back to built-in default if absent).
    pub hud_screen: UiScreenSpec,
    /// Loaded `i18n/*.toml` locale catalog (falls back to built-in default if absent).
    pub locales: LocaleCatalog,
    /// Loaded `input.toml` action map (falls back to genre default if absent).
    pub input_map: InputActionMapSpec,
}

impl LoadedGameProject {
    /// Loads and compiles a project from an in-memory map of relative paths to UTF-8 TOML text.
    ///
    /// Pure and `wasm32-unknown-unknown`-compatible.
    pub fn from_files(files: &BTreeMap<String, String>) -> Result<Self, ProjectLoadError> {
        let registry = blueprint_schema_registry();
        let project = compile_project(files, Some(&registry))
            .map_err(|report| ProjectLoadError::SpecValidation(report.diagnostics.len()))?;

        let genre = detect_genre(&project);
        let default_level_id =
            pick_default_level(&project, genre).ok_or_else(|| ProjectLoadError::NoLevels {
                project_id: project.manifest.project.id.clone(),
            })?;

        let audio_table = match files.get("tables/audio.toml") {
            Some(src) => parse_audio_table("tables/audio.toml", src).map_err(|diags| {
                let msg = diags
                    .first()
                    .map_or_else(|| "invalid audio table".to_string(), |d| d.message.clone());
                ProjectLoadError::AudioTable(msg)
            })?,
            None => default_audio_table(),
        };

        let hud_screen = match files.get("ui/hud.toml") {
            Some(src) => parse_ui_screen_toml(src)
                .map_err(|e| ProjectLoadError::Ui(format!("ui/hud.toml: {e}")))?,
            None => default_hud_screen(),
        };

        let locales = load_locales_from_files(files);
        let input_map = project
            .input_map
            .clone()
            .unwrap_or_else(InputActionMapSpec::default_roguelike);
        let game_id = sanitize_game_id(&project.manifest.project.id);

        Ok(Self {
            game_id,
            project,
            genre,
            default_level_id,
            audio_table,
            hud_screen,
            locales,
            input_map,
        })
    }

    /// Recursively loads all `*.toml` files under `dir` and compiles the project.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_dir(dir: &std::path::Path) -> Result<Self, ProjectLoadError> {
        if !dir.is_dir() {
            return Err(ProjectLoadError::InvalidPath(dir.display().to_string()));
        }
        let mut files = BTreeMap::new();
        collect_toml_files(dir, dir, &mut files)?;
        Self::from_files(&files)
    }

    /// Spawns a ready-to-run [`SimWorld`] for `level_id` using the appropriate genre driver.
    pub fn build_sim(
        &self,
        level_id: &str,
        seed: u64,
        checkpoint_every: u64,
        max_retained: usize,
    ) -> Result<SimWorld, ProjectLoadError> {
        let project = self.project.clone();
        let (world, physics, bp_state) = spawn_level(&project, level_id, seed)?;
        let sim = SimWorld::new(
            project,
            world,
            physics,
            Default::default(),
            checkpoint_every,
            max_retained,
        );

        match self.genre {
            GameGenre::Roguelike => Ok(sim.with_hooks(Box::new(BlueprintHooks::new(bp_state)))),
            GameGenre::Platformer => {
                let level = self
                    .project
                    .levels
                    .get(level_id)
                    .ok_or_else(|| BlueprintError::UnknownLevel(level_id.to_string()))?;
                let mut plat_state = build_platformer_state(level, bp_state.player_entity);
                // Keep platformer physics self-contained while mirroring into ECS transforms.
                plat_state.sync_physics_body = false;
                let hooks = SyncedPlatformerHooks {
                    inner: PlatformerHooks::new(plat_state),
                };
                Ok(sim.with_hooks(Box::new(hooks)))
            }
        }
    }
}

/// Detects whether a compiled project should run with the roguelike or platformer driver.
#[must_use]
pub fn detect_genre(project: &CompiledProject) -> GameGenre {
    let bp = project.manifest.project.blueprint.to_ascii_lowercase();
    let id = project.manifest.project.id.to_ascii_lowercase();
    if bp.contains("gameplay")
        || id.contains("platformer")
        || project.levels.values().any(|l| {
            l.tiles
                .iter()
                .any(|t| t == "one_way_platform" || t == "air")
        })
    {
        GameGenre::Platformer
    } else {
        GameGenre::Roguelike
    }
}

fn pick_default_level(project: &CompiledProject, genre: GameGenre) -> Option<String> {
    let preferred: &[&str] = match genre {
        GameGenre::Roguelike => &["floor_01_hub", "floor_01_benchmark"],
        GameGenre::Platformer => &["stage_01_ascent", "stage_02_sky_citadel"],
    };
    for &id in preferred {
        if project.levels.contains_key(id) {
            return Some(id.to_string());
        }
    }
    project.levels.keys().next().cloned()
}

fn sanitize_game_id(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "aetheria_game".to_string()
    } else {
        clean
    }
}

fn load_locales_from_files(files: &BTreeMap<String, String>) -> LocaleCatalog {
    let mut catalog = LocaleCatalog::new("en", "en");
    let mut loaded_any = false;
    for (path, content) in files {
        let Some(rest) = path.strip_prefix("i18n/") else {
            continue;
        };
        let Some(locale_tag) = rest.strip_suffix(".toml") else {
            continue;
        };
        if let Ok(table) = LocaleTable::from_toml_str(content) {
            catalog.insert_table(locale_tag, table);
            loaded_any = true;
        }
    }
    if loaded_any {
        catalog
    } else {
        default_locale_catalog()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_toml_files(
    root: &std::path::Path,
    dir: &std::path::Path,
    out: &mut BTreeMap<String, String>,
) -> Result<(), std::io::Error> {
    let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();

    for path in entries {
        if path.is_dir() {
            collect_toml_files(root, &path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let rel = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            let content = std::fs::read_to_string(&path)?;
            out.insert(rel, content);
        }
    }
    Ok(())
}

fn build_platformer_state(
    level: &CompiledLevel,
    player_entity: Option<aetheria_ecs::EntityId>,
) -> PlatformerState {
    let tile_size = level.tile_size.max(1) as f32;
    let world_w = (level.width as f32) * tile_size;
    let world_h = (level.height as f32) * tile_size;
    let spawn_tile = level.entry_positions.first().copied().unwrap_or((1, 1));
    let spawn_pos = Vec2::new(
        canonicalize_f32((spawn_tile.0 as f32 + 0.5) * tile_size),
        canonicalize_f32((spawn_tile.1 as f32 + 0.5) * tile_size),
    );

    let mut state = PlatformerState::new(level.id.clone(), world_w, world_h, spawn_pos);
    state.player_entity = player_entity;
    state.input_mapping = PlatformerInputMapping::default();

    for row in 0..level.height {
        for col in 0..level.width {
            let Some(tag) = level.tile_at(col, row) else {
                continue;
            };
            let min_x = col as f32 * tile_size;
            let min_y = row as f32 * tile_size;
            let cx = canonicalize_f32(min_x + tile_size * 0.5);
            let cy = canonicalize_f32(min_y + tile_size * 0.5);

            if tag == "wall_solid" {
                state.solid_aabbs.push(Aabb2D::from_center(
                    Vec2::new(cx, cy),
                    tile_size * 0.5,
                    tile_size * 0.5,
                ));
            } else if tag == "one_way_platform" || tag == "one_way:up" {
                state.one_way_ledges.push(OneWayLedge {
                    id: format!("ledge_{col}_{row}"),
                    x: canonicalize_f32(min_x),
                    y: canonicalize_f32(min_y),
                    width: canonicalize_f32(tile_size),
                });
            } else if tag == "spike_hazard" || tag == "void" {
                state.hazards.insert(
                    format!("hazard_{col}_{row}"),
                    HazardZone {
                        bounds: Aabb2D::from_center(
                            Vec2::new(cx, cy),
                            tile_size * 0.45,
                            tile_size * 0.45,
                        ),
                        damage_bp: 2_500,
                        respawn_on_hit: true,
                    },
                );
            } else if let Some(shard_id) = tag.strip_prefix("shard:") {
                state.shards.insert(
                    format!("{shard_id}_{col}_{row}"),
                    ShardPickup {
                        position: Vec2::new(cx, cy),
                        radius: tile_size * 0.45,
                        value_bp: 10_000,
                        collected: false,
                    },
                );
            } else if tag == "spawn:checkpoint_flag" {
                let cp_id = format!("cp_{col}_{row}");
                state.world_flow.checkpoints.insert(
                    cp_id.clone(),
                    CheckpointState {
                        id: cp_id,
                        spawn_pos: Vec2::new(cx, cy),
                        activated: false,
                    },
                );
            } else if tag == "door_exit" {
                state.goal_gate = Some((
                    Aabb2D::from_center(Vec2::new(cx, cy), tile_size * 0.5, tile_size * 0.5),
                    level.exit.clone(),
                ));
            }
        }
    }

    state.canonicalize();
    state
}

/// Wrapper around [`PlatformerHooks`] that mirrors player position, velocity, and health
/// into ECS components so `build_draw_list` and declarative HUD bindings remain live.
struct SyncedPlatformerHooks {
    inner: PlatformerHooks,
}

impl SyncedPlatformerHooks {
    fn sync_ecs(&self, ctx: &mut PhaseContext<'_>) {
        let state = self.inner.state();
        let Some(eid) = state.player_entity else {
            return;
        };
        if let Some(tf) = ctx.world.get_mut::<Transform2D>(eid) {
            tf.x = canonicalize_f32(state.player_pos.x);
            tf.y = canonicalize_f32(state.player_pos.y);
        }
        if let Some(vel) = ctx.world.get_mut::<Velocity>(eid) {
            vel.vx = canonicalize_f32(state.player_body.velocity.x);
            vel.vy = canonicalize_f32(state.player_body.velocity.y);
        }
        if let Some(hp) = ctx.world.get_mut::<Health>(eid) {
            hp.hp_bp = state.player_hp_bp;
            hp.max_hp_bp = state.player_max_hp_bp;
        }
    }
}

impl SimHooks for SyncedPlatformerHooks {
    fn on_input_ingest(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_input_ingest(ctx);
    }

    fn on_script_pre_step(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_script_pre_step(ctx);
    }

    fn on_gameplay_intent(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_gameplay_intent(ctx);
        self.sync_ecs(ctx);
    }

    fn on_after_physics_step(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_after_physics_step(ctx);
        self.sync_ecs(ctx);
    }

    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_combat_and_state(ctx);
        self.sync_ecs(ctx);
    }

    fn on_invariant_check(&mut self, ctx: &mut PhaseContext<'_>) {
        self.inner.on_invariant_check(ctx);
    }

    fn on_hash_and_checkpoint(&mut self, ctx: &mut PhaseContext<'_>, hash: StateHash) {
        self.inner.on_hash_and_checkpoint(ctx, hash);
    }

    fn snapshot_hooks(&self) -> Option<Vec<u8>> {
        self.inner.snapshot_hooks()
    }

    fn restore_hooks(&mut self, bytes: &[u8]) -> Result<(), SimError> {
        self.inner.restore_hooks(bytes)
    }
}
