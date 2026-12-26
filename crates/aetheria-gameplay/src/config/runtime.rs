use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::combat_core::{CombatCoreConfig, HitstopState};
use crate::error::GameplayError;
use crate::inventory_economy::{BoundedInventory, InventoryEconomyConfig};
use crate::kinematics_platformer::{PlatformerBodyState, PlatformerConfig};
use crate::kinematics_topdown::{TopDownBodyState, TopDownKinematicsConfig};
use crate::spatial_ai::{AiFsmStateData, SpatialAiConfig};
use crate::status_effects::{StatusContainer, StatusEffectsConfig};
use crate::world_flow::{WorldFlowConfig, WorldFlowState};

/// Opt-in configuration declaring which reusable 2D gameplay modules are active.
///
/// Matches ADR-0010 §2.1: games opt into only the modules their genre requires.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameplayModuleConfig {
    /// Top-down locomotion, dash, knockback, and wall-sliding.
    pub kinematics_topdown: Option<TopDownKinematicsConfig>,
    /// Side-scrolling platformer locomotion (coyote time, jump buffer, wall-jump, ledges).
    pub kinematics_platformer: Option<PlatformerConfig>,
    /// Hitbox/hurtbox combat, hitstop, i-frames, projectiles.
    pub combat_core: Option<CombatCoreConfig>,
    /// Timed buffs/debuffs, DoT/HoT, stat modifiers (`_bp`).
    pub status_effects: Option<StatusEffectsConfig>,
    /// Bounded slots, currencies (`_bp`), key bitmasks, loot tables.
    pub inventory_economy: Option<InventoryEconomyConfig>,
    /// Grid BFS/A*, line-of-sight, and AI FSM helpers.
    pub spatial_ai: Option<SpatialAiConfig>,
    /// Transitions, doors, gates, switches, checkpoints, and dialogue FSM.
    pub world_flow: Option<WorldFlowConfig>,
}

impl GameplayModuleConfig {
    /// Preset enabling standard top-down action/roguelike modules.
    #[must_use]
    pub fn topdown_default() -> Self {
        Self {
            kinematics_topdown: Some(TopDownKinematicsConfig::default()),
            kinematics_platformer: None,
            combat_core: Some(CombatCoreConfig::default()),
            status_effects: Some(StatusEffectsConfig::default()),
            inventory_economy: Some(InventoryEconomyConfig::default()),
            spatial_ai: Some(SpatialAiConfig::default()),
            world_flow: Some(WorldFlowConfig::default()),
        }
    }

    /// Preset enabling precision 2D platformer modules.
    #[must_use]
    pub fn platformer_default() -> Self {
        Self {
            kinematics_topdown: None,
            kinematics_platformer: Some(PlatformerConfig::default()),
            combat_core: Some(CombatCoreConfig::default()),
            status_effects: Some(StatusEffectsConfig::default()),
            inventory_economy: Some(InventoryEconomyConfig::default()),
            spatial_ai: None,
            world_flow: Some(WorldFlowConfig::default()),
        }
    }

    /// Returns canonical names of enabled modules in deterministic order.
    #[must_use]
    pub fn enabled_modules(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.kinematics_topdown.is_some() {
            out.push("kinematics_topdown");
        }
        if self.kinematics_platformer.is_some() {
            out.push("kinematics_platformer");
        }
        if self.combat_core.is_some() {
            out.push("combat_core");
        }
        if self.status_effects.is_some() {
            out.push("status_effects");
        }
        if self.inventory_economy.is_some() {
            out.push("inventory_economy");
        }
        if self.spatial_ai.is_some() {
            out.push("spatial_ai");
        }
        if self.world_flow.is_some() {
            out.push("world_flow");
        }
        out
    }

    /// Validates all enabled module configurations.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if let Some(cfg) = &self.kinematics_topdown {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.kinematics_platformer {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.combat_core {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.status_effects {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.inventory_economy {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.spatial_ai {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.world_flow {
            cfg.validate()?;
        }
        Ok(())
    }

    /// Normalizes signed zeros in all enabled module configs.
    pub fn canonicalize(&mut self) {
        if let Some(cfg) = &mut self.kinematics_topdown {
            cfg.canonicalize();
        }
        if let Some(cfg) = &mut self.kinematics_platformer {
            cfg.canonicalize();
        }
    }
}

/// Composable runtime state bag holding per-entity states for opted-in gameplay modules.
///
/// Strictly `postcard`-compatible and sorted via `BTreeMap` for deterministic hashing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameplayRuntime {
    /// Active module configuration.
    pub config: GameplayModuleConfig,
    /// Per-entity top-down kinematic states.
    pub topdown_bodies: BTreeMap<EntityId, TopDownBodyState>,
    /// Per-entity platformer kinematic states.
    pub platformer_bodies: BTreeMap<EntityId, PlatformerBodyState>,
    /// Per-entity status effect containers.
    pub statuses: BTreeMap<EntityId, StatusContainer>,
    /// Per-entity bounded inventories.
    pub inventories: BTreeMap<EntityId, BoundedInventory>,
    /// Per-entity AI FSM states.
    pub ai_fsms: BTreeMap<EntityId, AiFsmStateData>,
    /// Global hitstop freeze tracker.
    pub hitstop: HitstopState,
    /// World progression state (doors, gates, switches, checkpoints, dialogue).
    pub world_flow: WorldFlowState,
}

impl GameplayRuntime {
    /// Constructs a validated empty runtime from `config`.
    pub fn from_config(mut config: GameplayModuleConfig) -> Result<Self, GameplayError> {
        config.validate()?;
        config.canonicalize();
        Ok(Self {
            config,
            topdown_bodies: BTreeMap::new(),
            platformer_bodies: BTreeMap::new(),
            statuses: BTreeMap::new(),
            inventories: BTreeMap::new(),
            ai_fsms: BTreeMap::new(),
            hitstop: HitstopState::default(),
            world_flow: WorldFlowState::default(),
        })
    }

    /// Canonicalizes all floating-point fields prior to snapshot encoding.
    pub fn canonicalize(&mut self) {
        self.config.canonicalize();
        for b in self.topdown_bodies.values_mut() {
            b.canonicalize();
        }
        for b in self.platformer_bodies.values_mut() {
            b.canonicalize();
        }
        self.world_flow.canonicalize();
    }

    /// Encodes the full runtime state deterministically via `postcard`.
    pub fn to_snapshot_bytes(&self) -> Result<Vec<u8>, GameplayError> {
        let mut copy = self.clone();
        copy.canonicalize();
        postcard::to_allocvec(&copy).map_err(|e| GameplayError::Snapshot(e.to_string()))
    }

    /// Restores a runtime state previously encoded by [`Self::to_snapshot_bytes`].
    pub fn from_snapshot_bytes(bytes: &[u8]) -> Result<Self, GameplayError> {
        postcard::from_bytes(bytes).map_err(|e| GameplayError::Snapshot(e.to_string()))
    }

    /// Removes all per-entity entries associated with a despawned entity.
    pub fn remove_entity(&mut self, id: EntityId) {
        self.topdown_bodies.remove(&id);
        self.platformer_bodies.remove(&id);
        self.statuses.remove(&id);
        self.inventories.remove(&id);
        self.ai_fsms.remove(&id);
    }
}
