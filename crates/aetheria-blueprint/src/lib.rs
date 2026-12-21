//! Reference 2D action-roguelike genre blueprint (rooms, combat, projectiles,
//! loot, AI enemies, invariants, and canonical 10,000-tick benchmark scenario).

pub mod benchmark;
pub mod components;
pub mod embedded;
pub mod hooks;
pub mod invariants;
pub mod spawn;
pub mod state;

pub use benchmark::{
    BENCHMARK_CHECKPOINT_STRIDE, BENCHMARK_LEVEL_ID, BENCHMARK_SEED, BENCHMARK_TOTAL_TICKS,
    BenchmarkResult, BenchmarkStats, build_blueprint_sim, canonical_benchmark_input_script,
    canonical_benchmark_scenario,
};
pub use components::{
    AiBrain, AiState, Collider2D, ColliderShapeKind, Cooldowns, Door, Health, Inventory, KeyItem,
    PrefabRef, Projectile, RoomBounds, RoomState, Stamina, StatusEffects, StatusInstance, Tags,
    Transform2D, Velocity, WeaponLoadout, blueprint_schema_registry, register_blueprint_components,
    register_blueprint_schema,
};
pub use embedded::{compile_default_project, default_project_files};
pub use hooks::BlueprintHooks;
pub use invariants::{
    DEFAULT_BOUNDS_MARGIN, DEFAULT_MAX_PENETRATION_DEPTH, check_tick_budget_us,
    evaluate_blueprint_invariants,
};
pub use spawn::{spawn_level, spawn_pickup};
pub use state::{
    BlueprintError, BlueprintState, LAYER_CRATE, LAYER_DOOR, LAYER_ENEMY, LAYER_HAZARD,
    LAYER_PICKUP, LAYER_PLAYER, LAYER_PROJECTILE_ENEMY, LAYER_PROJECTILE_PLAYER, LAYER_WORLD,
    PlayerState, entity_id, entity_key,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-blueprint"
}
