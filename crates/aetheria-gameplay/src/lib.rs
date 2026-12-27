//! Reusable, deterministic, GPU/audio/UI-free 2D gameplay modules (`ADR-0010` §2.1).
//!
//! All seven modules are opt-in via [`GameplayModuleConfig`] and composed through
//! [`GameplayRuntime`] or genre hooks such as [`PlatformerHooks`].

pub mod behavior_tree;
pub mod bsp_dungeon;
pub mod combat_core;
pub mod config;
pub mod crowd;
pub mod error;
pub mod goap;
pub mod input_buffer;
pub mod inventory_economy;
pub mod kinematics_platformer;
pub mod kinematics_topdown;
pub mod navmesh;
pub mod spatial_ai;
pub mod status_effects;
pub mod timers_hsm;
pub mod world_flow;

pub use behavior_tree::{
    BehaviorTree, BtBlackboard, BtNode, BtNodeKind, BtStatus, BtTrace, BtTraceEvent,
    DEFAULT_BT_TRACE_CAPACITY,
};
pub use bsp_dungeon::{
    BspCorridor, BspDungeon, BspDungeonConfig, BspDungeonGenerator, BspPoint, BspRoom, BspTile,
};
pub use combat_core::{
    Aabb2D, CombatCoreConfig, DamageResult, DamageSpec, Hitbox, HitboxOverlap, HitstopState,
    Hurtbox, MULT_SCALE_BP, ProjectileConfig, ProjectileState, ProjectileStepOutcome, SweepHit,
    apply_damage_bp, overlap_aabb_2d, projectile_on_entity_hit, projectile_on_wall_hit,
    resolve_hitbox_hurtbox_pairs, step_projectile, sweep_aabb_2d,
};
pub use config::{
    GameplayModuleConfig, GameplayRuntime, HazardZone, PlatformerHooks, PlatformerInputMapping,
    PlatformerState, ShardPickup,
};
pub use crowd::{CrowdAgent2D, CrowdStepReport, RvoSolver2D, step_crowd_avoidance};
pub use error::GameplayError;
pub use goap::{
    DEFAULT_GOAP_MAX_EXPANSIONS, GoapAction, GoapError, GoapPlan, GoapPlanner, GoapWorldState,
};
pub use input_buffer::{
    ActionGesture, ActionGestureConfig, ActionGestureEvent, ActionGestureKind, CoyoteTimer,
    DEFAULT_CHORD_WINDOW_TICKS, DEFAULT_COYOTE_TIMER_TICKS, DEFAULT_DOUBLE_TAP_WINDOW_TICKS,
    DEFAULT_HOLD_TICKS, DEFAULT_INPUT_BUFFER_WINDOW_TICKS, DEFAULT_MAX_BUFFERED_PRESSES,
    DEFAULT_TAP_MAX_TICKS, InputBuffer,
};
pub use inventory_economy::{
    BoundedInventory, CurrencyLedger, InventoryEconomyConfig, KeyringMask, LootEntry, LootTable,
    roll_loot, validate_loot_table,
};
pub use kinematics_platformer::{
    DEFAULT_COYOTE_TICKS, DEFAULT_JUMP_BUFFER_TICKS, MovingPlatform, OneWayLedge, PlatformWaypoint,
    PlatformerBodyState, PlatformerConfig, PlatformerContacts, PlatformerInput,
    PlatformerStepOutput, step_moving_platform, step_platformer_body,
};
pub use kinematics_topdown::{
    TopDownBodyState, TopDownKinematicsConfig, TopDownStepOutput, move_towards_vec2,
    slide_velocity_against_walls, step_topdown_body,
};
pub use navmesh::{NavMesh2D, NavMeshPath, NavPolygon, NavPortal, find_navmesh_path};
pub use spatial_ai::{
    AiFsmConfig, AiFsmOutput, AiFsmState, AiFsmStateData, GridCoord, NavGrid, SpatialAiConfig,
    astar_path, bfs_path, has_line_of_sight, step_ai_fsm,
};
pub use status_effects::{
    StackRule, StatModifierKind, StatModifiers, StatusContainer, StatusEffectDef,
    StatusEffectsConfig, StatusInstance, StatusTickReport, apply_status, cleanse_status,
    compute_stat_modifiers, tick_statuses,
};
pub use timers_hsm::{
    CooldownBank, Hsm, HsmError, HsmState, HsmTransition, HsmTransitionReport, PROGRESS_FULL_BP,
    SimTimer,
};
pub use world_flow::{
    CheckpointState, DialogueFsmState, DialogueNode, DoorState, GateLogic, GateState,
    LevelTransitionRequest, SwitchMode, SwitchState, WorldFlowConfig, WorldFlowState,
};

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-gameplay"
}
