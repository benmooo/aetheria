//! Isolated `*.save.json` meta persistence schema v1 and atomic file store
//! (ADR-0009 §6.2, Horizons 4–7 Execution Spec §2.5).
//!
//! Explicit invariant: [`MetaSave`] is strictly excluded from `aetheria-ecs` tick
//! snapshots and simulation `BLAKE3` state hashes.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use aetheria_ecs::canonicalize_json;
use aetheria_math::canonicalize_f32;
use schemars::{JsonSchema, Schema, schema_for};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported `*.save.json` schema version.
pub const META_SAVE_SCHEMA_VERSION: u32 = 1;

/// Required canonical filename suffix for meta save files.
pub const META_SAVE_SUFFIX: &str = ".save.json";

/// Maximum allowed linear audio gain in player settings.
pub const MAX_PLAYER_GAIN: f32 = 2.0;

fn default_master_gain() -> f32 {
    1.0
}

fn default_bgm_gain() -> f32 {
    0.7
}

fn default_sfx_gain() -> f32 {
    0.9
}

fn default_locale() -> String {
    "en".to_string()
}

/// Errors produced when validating, serializing, loading, or atomically writing a [`MetaSave`].
#[derive(Debug, Error)]
pub enum SaveError {
    /// Filesystem I/O failure.
    #[error("save I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization or deserialization failure.
    #[error("save JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Unsupported `schema_version` field.
    #[error("unsupported save schema_version {actual} (expected {expected})")]
    UnsupportedSchemaVersion {
        /// Version found in the save document.
        actual: u32,
        /// Version supported by this runtime.
        expected: u32,
    },
    /// Save path failed safety or suffix validation.
    #[error("invalid save path `{path}`: {reason}")]
    InvalidPath {
        /// Offending path string.
        path: String,
        /// Human-readable validation failure reason.
        reason: String,
    },
    /// Save `game_id` failed identifier validation or did not match the active project.
    #[error("invalid or mismatched game_id `{game_id}`: {reason}")]
    InvalidGameId {
        /// Offending `game_id`.
        game_id: String,
        /// Human-readable validation failure reason.
        reason: String,
    },
    /// An audio gain value was non-finite or negative.
    #[error("invalid gain `{field}` = {value} (expected finite value in 0.0..={MAX_PLAYER_GAIN})")]
    InvalidGain {
        /// Settings field name.
        field: &'static str,
        /// Offending value.
        value: f32,
    },
}

/// User-configurable presentation & input preferences stored inside [`MetaSave`].
///
/// Matches Horizons 4–7 Execution Spec §2.5 verbatim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlayerSettings {
    /// Master bus linear gain multiplier (`0.0..=2.0`).
    #[serde(default = "default_master_gain")]
    pub master_gain: f32,
    /// Background music bus linear gain multiplier (`0.0..=2.0`).
    #[serde(default = "default_bgm_gain")]
    pub bgm_gain: f32,
    /// Sound effects bus linear gain multiplier (`0.0..=2.0`).
    #[serde(default = "default_sfx_gain")]
    pub sfx_gain: f32,
    /// Active UI locale tag (e.g., `"en"`, `"zh-CN"`).
    #[serde(default = "default_locale")]
    pub locale: String,
    /// Per-action runtime binding overrides keyed by abstract action name.
    #[serde(default)]
    pub bindings_override: BTreeMap<String, Vec<String>>,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            master_gain: default_master_gain(),
            bgm_gain: default_bgm_gain(),
            sfx_gain: default_sfx_gain(),
            locale: default_locale(),
            bindings_override: BTreeMap::new(),
        }
    }
}

impl PlayerSettings {
    /// Validates all gains are finite and within `0.0..=MAX_PLAYER_GAIN`, and locale is non-empty.
    pub fn validate(&self) -> Result<(), SaveError> {
        validate_gain("master_gain", self.master_gain)?;
        validate_gain("bgm_gain", self.bgm_gain)?;
        validate_gain("sfx_gain", self.sfx_gain)?;
        Ok(())
    }

    /// Returns a canonically normalized copy (canonicalized gains, non-empty locale).
    #[must_use]
    pub fn normalized(&self) -> Self {
        let locale = if self.locale.trim().is_empty() {
            default_locale()
        } else {
            self.locale.trim().to_string()
        };
        let mut bindings_override = BTreeMap::new();
        for (action, keys) in &self.bindings_override {
            let clean_keys: Vec<String> = keys
                .iter()
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .collect();
            bindings_override.insert(action.trim().to_string(), clean_keys);
        }
        Self {
            master_gain: clamp_gain(self.master_gain),
            bgm_gain: clamp_gain(self.bgm_gain),
            sfx_gain: clamp_gain(self.sfx_gain),
            locale,
            bindings_override,
        }
    }
}

/// Persistent meta-progression & settings document (`*.save.json`, schema v1).
///
/// Strictly excluded from simulation tick snapshots and `BLAKE3` state hashes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetaSave {
    /// Save schema version (always [`META_SAVE_SCHEMA_VERSION`] = `1`).
    pub schema_version: u32,
    /// Project/game identifier (e.g., `"crypt_roguelike"`).
    pub game_id: String,
    /// Unlocked progression item/feature identifiers.
    #[serde(default)]
    pub unlocked_ids: Vec<String>,
    /// Completed level identifiers.
    #[serde(default)]
    pub completed_levels: Vec<String>,
    /// Fastest recorded clear duration (in simulation ticks) per level ID.
    #[serde(default)]
    pub best_clear_ticks: BTreeMap<String, u64>,
    /// Presentation settings and runtime input binding overrides.
    #[serde(default)]
    pub settings: PlayerSettings,
}

impl MetaSave {
    /// Creates a fresh default v1 meta save for `game_id`.
    #[must_use]
    pub fn new(game_id: impl Into<String>) -> Self {
        Self {
            schema_version: META_SAVE_SCHEMA_VERSION,
            game_id: game_id.into(),
            unlocked_ids: Vec::new(),
            completed_levels: Vec::new(),
            best_clear_ticks: BTreeMap::new(),
            settings: PlayerSettings::default(),
        }
    }

    /// Validates schema version, `game_id` safety, and player settings.
    pub fn validate(&self) -> Result<(), SaveError> {
        if self.schema_version != META_SAVE_SCHEMA_VERSION {
            return Err(SaveError::UnsupportedSchemaVersion {
                actual: self.schema_version,
                expected: META_SAVE_SCHEMA_VERSION,
            });
        }
        SaveStore::validate_game_id(&self.game_id)?;
        self.settings.validate()?;
        Ok(())
    }

    /// Returns a canonically normalized copy (sorted/deduped ID lists, canonicalized gains).
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut unlocked_ids: Vec<String> = self
            .unlocked_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        unlocked_ids.sort();
        unlocked_ids.dedup();

        let mut completed_levels: Vec<String> = self
            .completed_levels
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        completed_levels.sort();
        completed_levels.dedup();

        Self {
            schema_version: self.schema_version,
            game_id: self.game_id.trim().to_string(),
            unlocked_ids,
            completed_levels,
            best_clear_ticks: self.best_clear_ticks.clone(),
            settings: self.settings.normalized(),
        }
    }

    /// Adds `unlock_id` if not already present, keeping `unlocked_ids` sorted and deduplicated.
    pub fn unlock(&mut self, unlock_id: impl Into<String>) {
        let id = unlock_id.into();
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return;
        }
        if !self.unlocked_ids.iter().any(|x| x == trimmed) {
            self.unlocked_ids.push(trimmed.to_string());
            self.unlocked_ids.sort();
            self.unlocked_ids.dedup();
        }
    }

    /// Records a level completion and updates `best_clear_ticks` if `clear_ticks` improves the record.
    pub fn record_level_clear(&mut self, level_id: impl Into<String>, clear_ticks: u64) {
        let id = level_id.into();
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return;
        }
        if !self.completed_levels.iter().any(|x| x == trimmed) {
            self.completed_levels.push(trimmed.to_string());
            self.completed_levels.sort();
            self.completed_levels.dedup();
        }
        let entry = self
            .best_clear_ticks
            .entry(trimmed.to_string())
            .or_insert(clear_ticks);
        if clear_ticks < *entry {
            *entry = clear_ticks;
        }
    }
}

/// Returns the JSON Schema (2020-12) for [`MetaSave`].
#[must_use]
pub fn meta_save_json_schema() -> Schema {
    schema_for!(MetaSave)
}

/// Safe canonical JSON store for `*.save.json` files with atomic temp+rename persistence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SaveStore {
    #[cfg(not(target_arch = "wasm32"))]
    path: std::path::PathBuf,
}

impl SaveStore {
    /// Parses and validates a [`MetaSave`] document from JSON text (available on all targets).
    pub fn parse_json(text: &str) -> Result<MetaSave, SaveError> {
        let save: MetaSave = serde_json::from_str(text)?;
        save.validate()?;
        Ok(save.normalized())
    }

    /// Validates and serializes a [`MetaSave`] into canonical key-sorted pretty JSON.
    pub fn to_canonical_json(save: &MetaSave) -> Result<String, SaveError> {
        save.validate()?;
        let normalized = save.normalized();
        let value = serde_json::to_value(&normalized)?;
        let canonical = canonicalize_json(&value);
        Ok(serde_json::to_string_pretty(&canonical)?)
    }

    /// Validates that `game_id` is non-empty and contains only safe identifier characters
    /// (`ASCII alphanumeric`, `_`, `-`).
    pub fn validate_game_id(game_id: &str) -> Result<(), SaveError> {
        if game_id.is_empty() {
            return Err(SaveError::InvalidGameId {
                game_id: game_id.to_string(),
                reason: "game_id must not be empty".to_string(),
            });
        }
        if !game_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(SaveError::InvalidGameId {
                game_id: game_id.to_string(),
                reason: "game_id must contain only ASCII alphanumeric, '_', or '-' characters"
                    .to_string(),
            });
        }
        Ok(())
    }

    /// Verifies that `save.game_id` matches `expected_game_id`.
    pub fn verify_project_match(save: &MetaSave, expected_game_id: &str) -> Result<(), SaveError> {
        Self::validate_game_id(expected_game_id)?;
        if save.game_id != expected_game_id {
            return Err(SaveError::InvalidGameId {
                game_id: save.game_id.clone(),
                reason: format!("expected project game_id `{expected_game_id}`"),
            });
        }
        Ok(())
    }

    /// Validates that `path` has no parent-directory traversal (`..`) segments and ends with
    /// [`.save.json`](META_SAVE_SUFFIX).
    pub fn validate_save_path(path: &Path) -> Result<(), SaveError> {
        let raw = path.to_string_lossy();
        if raw.trim().is_empty() {
            return Err(SaveError::InvalidPath {
                path: raw.into_owned(),
                reason: "path must not be empty".to_string(),
            });
        }
        for component in path.components() {
            if matches!(component, Component::ParentDir) {
                return Err(SaveError::InvalidPath {
                    path: raw.into_owned(),
                    reason: "parent directory traversal ('..') is forbidden".to_string(),
                });
            }
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            return Err(SaveError::InvalidPath {
                path: raw.into_owned(),
                reason: "path must name a UTF-8 file".to_string(),
            });
        };
        if !file_name.ends_with(META_SAVE_SUFFIX) || file_name.len() <= META_SAVE_SUFFIX.len() {
            return Err(SaveError::InvalidPath {
                path: raw.into_owned(),
                reason: format!("filename must be `<name>{META_SAVE_SUFFIX}`"),
            });
        }
        Ok(())
    }

    /// Creates a native [`SaveStore`] bound to `path` after safety validation.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(path: impl Into<std::path::PathBuf>) -> Result<Self, SaveError> {
        let path = path.into();
        Self::validate_save_path(&path)?;
        Ok(Self { path })
    }

    /// Returns the filesystem path managed by this store.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads and validates the save document from disk.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(&self) -> Result<MetaSave, SaveError> {
        Self::validate_save_path(&self.path)?;
        let text = std::fs::read_to_string(&self.path)?;
        Self::parse_json(&text)
    }

    /// Loads the save document if present and matching `expected_game_id`, otherwise returns
    /// a fresh default [`MetaSave`] for `expected_game_id`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_or_default(&self, expected_game_id: &str) -> Result<MetaSave, SaveError> {
        Self::validate_game_id(expected_game_id)?;
        if !self.path.exists() {
            return Ok(MetaSave::new(expected_game_id));
        }
        let save = self.load()?;
        Self::verify_project_match(&save, expected_game_id)?;
        Ok(save)
    }

    /// Atomically writes `save` to disk using canonical JSON, a sibling temp file, `sync_all`,
    /// and `rename` (creating parent directories if needed).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_atomic(&self, save: &MetaSave) -> Result<(), SaveError> {
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};

        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        Self::validate_save_path(&self.path)?;
        let json = Self::to_canonical_json(save)?;

        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| SaveError::InvalidPath {
                path: self.path.to_string_lossy().into_owned(),
                reason: "path must name a UTF-8 file".to_string(),
            })?;
        let tmp_path = self
            .path
            .with_file_name(format!("{file_name}.tmp.{pid}.{seq}"));

        let write_result = (|| -> Result<(), std::io::Error> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp_path, &self.path)?;
            Ok(())
        })();

        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(SaveError::Io(err));
        }

        Ok(())
    }
}

fn validate_gain(field: &'static str, value: f32) -> Result<(), SaveError> {
    if !value.is_finite() || value < 0.0 || value > MAX_PLAYER_GAIN {
        return Err(SaveError::InvalidGain { field, value });
    }
    Ok(())
}

fn clamp_gain(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.clamp(0.0, MAX_PLAYER_GAIN))
    } else {
        0.0
    }
}
