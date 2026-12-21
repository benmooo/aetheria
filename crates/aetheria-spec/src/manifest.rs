//! `game.toml` root project manifest model and validation.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col, is_safe_relative_path};

/// Supported `game.toml` format version.
pub const SUPPORTED_FORMAT_VERSION: u32 = 1;

/// Allowlisted Tier-2 script capability names (`docs/specs/file-formats.md` §2).
pub const ALLOWED_SCRIPT_CAPABILITIES: &[&str] = &[
    "read_world",
    "apply_impulse",
    "spawn_prefab",
    "emit_event",
    "rng",
];

fn default_tick_hz() -> u32 {
    60
}

fn default_entity_cap() -> u32 {
    16_384
}

fn default_tick_budget_us() -> u64 {
    2_000
}

fn default_checkpoint_every() -> u32 {
    60
}

fn default_max_retained_checkpoints() -> u32 {
    600
}

/// Root project manifest (`game.toml`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameManifest {
    /// Core project identity and version metadata.
    pub project: ProjectInfo,
    /// Fixed-timestep and checkpoint ring-buffer configuration.
    #[serde(default)]
    pub simulation: SimulationConfig,
    /// Relative paths to project subdirectories and manifests.
    #[serde(default)]
    pub paths: ProjectPaths,
    /// Static asset and level resource budgets.
    #[serde(default)]
    pub budgets: ProjectBudgets,
    /// Optional Tier-2 Wasm script module declarations.
    #[serde(default)]
    pub scripts: BTreeMap<String, ScriptEntry>,
}

/// `[project]` section of `game.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectInfo {
    /// Stable project slug.
    pub id: String,
    /// Human-readable project name.
    pub name: String,
    /// Format version (must match [`SUPPORTED_FORMAT_VERSION`]).
    pub format_version: u32,
    /// Blueprint identifier (e.g., `"aetheria-blueprint@0.1"`).
    pub blueprint: String,
}

/// `[simulation]` section of `game.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SimulationConfig {
    /// Fixed logical tick rate in Hz (`1..=240`, default `60`).
    #[serde(default = "default_tick_hz")]
    pub tick_hz: u32,
    /// Maximum concurrent live entities.
    #[serde(default = "default_entity_cap")]
    pub entity_cap: u32,
    /// Target p95 tick budget in microseconds.
    #[serde(default = "default_tick_budget_us")]
    pub tick_budget_us: u64,
    /// Snapshot ring-buffer stride in ticks.
    #[serde(default = "default_checkpoint_every")]
    pub checkpoint_every: u32,
    /// Maximum retained snapshots in the ring buffer.
    #[serde(default = "default_max_retained_checkpoints")]
    pub max_retained_checkpoints: u32,
}

impl Default for SimulationConfig {
    fn default() -> Self {
        Self {
            tick_hz: default_tick_hz(),
            entity_cap: default_entity_cap(),
            tick_budget_us: default_tick_budget_us(),
            checkpoint_every: default_checkpoint_every(),
            max_retained_checkpoints: default_max_retained_checkpoints(),
        }
    }
}

/// `[paths]` section of `game.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectPaths {
    /// Directory containing tuning tables.
    #[serde(default = "default_tables_path")]
    pub tables: String,
    /// Directory containing prefab definitions.
    #[serde(default = "default_prefabs_path")]
    pub prefabs: String,
    /// Directory containing level definitions.
    #[serde(default = "default_levels_path")]
    pub levels: String,
    /// Directory containing declarative invariants.
    #[serde(default = "default_invariants_path")]
    pub invariants: String,
    /// Asset manifest file path.
    #[serde(default = "default_assets_path")]
    pub assets: String,
    /// Directory containing Tier-2 scripts.
    #[serde(default = "default_scripts_path")]
    pub scripts: String,
    /// Directory containing replay logs.
    #[serde(default = "default_replays_path")]
    pub replays: String,
}

fn default_tables_path() -> String {
    "tables".to_string()
}
fn default_prefabs_path() -> String {
    "prefabs".to_string()
}
fn default_levels_path() -> String {
    "levels".to_string()
}
fn default_invariants_path() -> String {
    "invariants".to_string()
}
fn default_assets_path() -> String {
    "assets/manifest.toml".to_string()
}
fn default_scripts_path() -> String {
    "scripts".to_string()
}
fn default_replays_path() -> String {
    "replays".to_string()
}

impl Default for ProjectPaths {
    fn default() -> Self {
        Self {
            tables: default_tables_path(),
            prefabs: default_prefabs_path(),
            levels: default_levels_path(),
            invariants: default_invariants_path(),
            assets: default_assets_path(),
            scripts: default_scripts_path(),
            replays: default_replays_path(),
        }
    }
}

/// `[budgets]` section of `game.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectBudgets {
    /// Maximum single texture dimension in pixels.
    #[serde(default = "default_max_texture_px")]
    pub max_texture_px: u32,
    /// Maximum aggregate asset payload size in bytes.
    #[serde(default = "default_max_asset_memory_bytes")]
    pub max_asset_memory_bytes: u64,
    /// Maximum vertices per convex collider.
    #[serde(default = "default_max_collider_vertices")]
    pub max_collider_vertices: u32,
    /// Maximum rooms per floor.
    #[serde(default = "default_max_rooms_per_floor")]
    pub max_rooms_per_floor: u32,
}

fn default_max_texture_px() -> u32 {
    2_048
}
fn default_max_asset_memory_bytes() -> u64 {
    67_108_864
}
fn default_max_collider_vertices() -> u32 {
    32
}
fn default_max_rooms_per_floor() -> u32 {
    64
}

impl Default for ProjectBudgets {
    fn default() -> Self {
        Self {
            max_texture_px: default_max_texture_px(),
            max_asset_memory_bytes: default_max_asset_memory_bytes(),
            max_collider_vertices: default_max_collider_vertices(),
            max_rooms_per_floor: default_max_rooms_per_floor(),
        }
    }
}

/// `[scripts.<id>]` entry in `game.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptEntry {
    /// Project-relative path to the `.wasm` component.
    pub path: String,
    /// Per-tick Wasmtime fuel cap.
    pub fuel_per_tick: u64,
    /// Allowlisted capability names granted to this script.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Validates a parsed [`GameManifest`], appending any diagnostics to `out`.
pub fn validate_manifest(
    file: &str,
    source: &str,
    manifest: &GameManifest,
    out: &mut Vec<Diagnostic>,
) {
    if manifest.project.id.trim().is_empty() {
        let (line, col) = find_line_col(source, "id =");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_project_id",
            DiagnosticSeverity::Error,
            "Project id must not be empty.",
            "Set [project].id to a non-empty slug such as \"crypt-delver\".",
        ));
    }

    if manifest.project.format_version != SUPPORTED_FORMAT_VERSION {
        let (line, col) = find_line_col(source, "format_version");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "unsupported_format_version",
            DiagnosticSeverity::Error,
            format!(
                "Unsupported format_version {} (supported: {}).",
                manifest.project.format_version, SUPPORTED_FORMAT_VERSION
            ),
            format!("Set format_version = {SUPPORTED_FORMAT_VERSION}."),
        ));
    }

    if !(1..=240).contains(&manifest.simulation.tick_hz) {
        let (line, col) = find_line_col(source, "tick_hz");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_tick_hz",
            DiagnosticSeverity::Error,
            format!(
                "tick_hz {} is out of allowed range 1..=240.",
                manifest.simulation.tick_hz
            ),
            "Set tick_hz to an integer between 1 and 240 (default 60).",
        ));
    }

    if manifest.simulation.entity_cap == 0 {
        let (line, col) = find_line_col(source, "entity_cap");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_entity_cap",
            DiagnosticSeverity::Error,
            "entity_cap must be greater than 0.",
            "Set entity_cap to a positive integer (e.g., 16384).",
        ));
    }

    if manifest.simulation.checkpoint_every == 0 {
        let (line, col) = find_line_col(source, "checkpoint_every");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_checkpoint_every",
            DiagnosticSeverity::Error,
            "checkpoint_every must be greater than 0.",
            "Set checkpoint_every to a positive tick interval (e.g., 60).",
        ));
    }

    let path_fields = [
        ("tables", manifest.paths.tables.as_str()),
        ("prefabs", manifest.paths.prefabs.as_str()),
        ("levels", manifest.paths.levels.as_str()),
        ("invariants", manifest.paths.invariants.as_str()),
        ("assets", manifest.paths.assets.as_str()),
        ("scripts", manifest.paths.scripts.as_str()),
        ("replays", manifest.paths.replays.as_str()),
    ];
    for (field, path) in path_fields {
        if !is_safe_relative_path(path) {
            let (line, col) = find_line_col(source, path);
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "ERR_PATH_ESCAPE",
                DiagnosticSeverity::Error,
                format!("Path `{field}` (`{path}`) escapes or leaves the project root."),
                format!("Use a relative path without '..' or leading '/' for [paths].{field}."),
            ));
        }
    }

    if manifest.budgets.max_texture_px == 0 {
        let (line, col) = find_line_col(source, "max_texture_px");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_budget",
            DiagnosticSeverity::Error,
            "max_texture_px must be greater than 0.",
            "Set [budgets].max_texture_px to a positive pixel limit (e.g., 2048).",
        ));
    }

    if manifest.budgets.max_asset_memory_bytes == 0 {
        let (line, col) = find_line_col(source, "max_asset_memory_bytes");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "invalid_budget",
            DiagnosticSeverity::Error,
            "max_asset_memory_bytes must be greater than 0.",
            "Set [budgets].max_asset_memory_bytes to a positive byte limit.",
        ));
    }

    for (script_id, entry) in &manifest.scripts {
        if !is_safe_relative_path(&entry.path) {
            let (line, col) = find_line_col(source, &entry.path);
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "ERR_PATH_ESCAPE",
                DiagnosticSeverity::Error,
                format!(
                    "Script `{script_id}` path `{}` escapes the project root.",
                    entry.path
                ),
                "Use a relative path inside the project root for script.path.",
            ));
        }
        if entry.fuel_per_tick == 0 {
            let (line, col) = find_line_col(source, script_id);
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_script_fuel",
                DiagnosticSeverity::Error,
                format!("Script `{script_id}` fuel_per_tick must be greater than 0."),
                "Set fuel_per_tick to a positive budget (e.g., 500000).",
            ));
        }
        for cap in &entry.capabilities {
            if !ALLOWED_SCRIPT_CAPABILITIES.contains(&cap.as_str()) {
                let (line, col) = find_line_col(source, cap);
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "unknown_script_capability",
                    DiagnosticSeverity::Error,
                    format!("Script `{script_id}` requests unknown capability `{cap}`."),
                    format!(
                        "Use only allowlisted capabilities: {}.",
                        ALLOWED_SCRIPT_CAPABILITIES.join(", ")
                    ),
                ));
            }
        }
    }
}
