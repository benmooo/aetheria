//! Embedded default blueprint TOML project (`include_str!`, zero filesystem I/O).

use std::collections::BTreeMap;

use aetheria_spec::{CompiledProject, ValidationReport, compile_project};

use crate::components::blueprint_schema_registry;

/// Returns the canonical in-memory file map for the embedded default blueprint project.
#[must_use]
pub fn default_project_files() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        include_str!("../embedded/game.toml").to_string(),
    );
    files.insert(
        "prefabs/actors.toml".to_string(),
        include_str!("../embedded/prefabs/actors.toml").to_string(),
    );
    files.insert(
        "tables/weapons.toml".to_string(),
        include_str!("../embedded/tables/weapons.toml").to_string(),
    );
    files.insert(
        "tables/enemies.toml".to_string(),
        include_str!("../embedded/tables/enemies.toml").to_string(),
    );
    files.insert(
        "tables/loot.toml".to_string(),
        include_str!("../embedded/tables/loot.toml").to_string(),
    );
    files.insert(
        "levels/floor_01_hub.toml".to_string(),
        include_str!("../embedded/levels/floor_01_hub.toml").to_string(),
    );
    files.insert(
        "levels/floor_01_benchmark.toml".to_string(),
        include_str!("../embedded/levels/floor_01_benchmark.toml").to_string(),
    );
    files.insert(
        "invariants/core.toml".to_string(),
        include_str!("../embedded/invariants/core.toml").to_string(),
    );
    files
}

/// Compiles and validates the embedded default blueprint project against all 16 canonical components.
pub fn compile_default_project() -> Result<CompiledProject, ValidationReport> {
    let files = default_project_files();
    let registry = blueprint_schema_registry();
    compile_project(&files, Some(&registry))
}
