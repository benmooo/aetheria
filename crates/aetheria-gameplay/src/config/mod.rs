//! Declarative module composition (`GameplayModuleConfig` / `GameplayRuntime`)
//! and a ready-to-run deterministic `PlatformerHooks` (`aetheria_sim::SimHooks`) driver.

mod platformer_hooks;
mod platformer_state;
mod runtime;

pub use platformer_hooks::PlatformerHooks;
pub use platformer_state::{HazardZone, PlatformerInputMapping, PlatformerState, ShardPickup};
pub use runtime::{GameplayModuleConfig, GameplayRuntime};
