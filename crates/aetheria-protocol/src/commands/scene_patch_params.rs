//! Parameter and result types for the atomic `scene.patch` command.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_sim::InvariantViolation;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const fn default_preflight_invariants() -> bool {
    true
}

/// A single scene mutation operation inside [`ScenePatchParams::ops`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ScenePatchOp {
    /// Spawn an entity from a compiled prefab with optional transform and component overrides.
    SpawnPrefab {
        /// Prefab ID resolved from `project.prefabs`.
        prefab: String,
        /// Optional world-space `[x, y]` position applied to `core.transform2d`.
        #[serde(default)]
        position: Option<[f32; 2]>,
        /// Optional rotation in radians applied to `core.transform2d.rot`.
        #[serde(default)]
        rotation: Option<f32>,
        /// Optional parent entity to attach the new entity under.
        #[serde(default)]
        parent: Option<EntityId>,
        /// Optional partial component JSON overrides keyed by canonical component name.
        #[serde(default)]
        components: BTreeMap<String, Value>,
    },
    /// Reparent (or detach when `parent` is `None`) an existing entity.
    Reparent {
        /// Entity to move in the scene hierarchy.
        entity: EntityId,
        /// New parent entity, or `None` to detach to the root.
        #[serde(default)]
        parent: Option<EntityId>,
    },
    /// Patch selected `core.transform2d` fields on an existing entity.
    SetTransform {
        /// Target entity.
        entity: EntityId,
        /// Optional new X coordinate.
        #[serde(default)]
        x: Option<f32>,
        /// Optional new Y coordinate.
        #[serde(default)]
        y: Option<f32>,
        /// Optional new rotation in radians.
        #[serde(default)]
        rot: Option<f32>,
    },
    /// Apply a schema-validated partial JSON patch to one component on an entity.
    PatchComponent {
        /// Target entity.
        entity: EntityId,
        /// Canonical component name.
        component: String,
        /// Partial JSON patch merged into the current component value.
        patch: Value,
    },
}

/// Params for `scene.patch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScenePatchParams {
    /// Target loaded session identifier.
    pub world_id: String,
    /// Ordered sequence of scene operations executed atomically.
    #[serde(default)]
    pub ops: Vec<ScenePatchOp>,
    /// When `true`, compute the diff preview and roll back instead of committing.
    #[serde(default)]
    pub dry_run: bool,
    /// Evaluate declarative project invariants on the candidate state before committing.
    #[serde(default = "default_preflight_invariants")]
    pub preflight_invariants: bool,
}

/// One component-level before/after entry in [`ScenePatchDiff`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneEntityDiff {
    /// Entity whose component changed (or was created).
    pub entity: EntityId,
    /// Canonical component name.
    pub component: String,
    /// Canonical JSON value before the patch (`None` when absent).
    pub before: Option<Value>,
    /// Canonical JSON value after the candidate patch (`None` when absent).
    pub after: Option<Value>,
}

/// Deterministic dry-run preview diff for a `scene.patch` candidate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScenePatchDiff {
    /// Newly spawned entities in operation order.
    pub spawned: Vec<EntityId>,
    /// Modified existing/patched components sorted by `(entity, component)`.
    pub modified: Vec<SceneEntityDiff>,
    /// Alive entity count before applying operations.
    pub entity_count_before: u32,
    /// Alive entity count on the candidate state before rollback/commit.
    pub entity_count_after: u32,
    /// Sim state hash before applying operations.
    pub hash_before: String,
    /// Sim state hash of the candidate state before rollback/commit.
    pub hash_after: String,
}

/// Invariant preflight summary evaluated on the candidate state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScenePatchPreflight {
    /// `true` when invariants were evaluated.
    pub checked: bool,
    /// `true` when no error/fatal violations were observed.
    pub passed: bool,
    /// Number of invariant rules evaluated.
    pub rules_checked: usize,
    /// Violations observed on the candidate state.
    pub violations: Vec<InvariantViolation>,
}

/// Recorded hierarchy mutation for one `reparent` operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneReparentRecord {
    /// Entity that was reparented.
    pub entity: EntityId,
    /// Previous parent before the operation, if any.
    pub previous_parent: Option<EntityId>,
    /// New parent after the operation, if any.
    pub new_parent: Option<EntityId>,
}

/// Result for `scene.patch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScenePatchResult {
    /// Session identifier.
    pub world_id: String,
    /// `true` when the candidate state was committed.
    pub applied: bool,
    /// Echo of `ScenePatchParams::dry_run`.
    pub dry_run: bool,
    /// `true` when the candidate state was rolled back (dry-run, preflight failure, etc.).
    pub rolled_back: bool,
    /// Number of operations that executed successfully.
    pub operations_applied: usize,
    /// Entities spawned by `spawn_prefab` operations.
    pub spawned_entities: Vec<EntityId>,
    /// Sorted unique entities modified by `set_transform`/`patch_component` operations.
    pub touched_entities: Vec<EntityId>,
    /// Hierarchy changes performed by `reparent` operations.
    pub reparented: Vec<SceneReparentRecord>,
    /// Deterministic diff preview between before and candidate states.
    pub diff: ScenePatchDiff,
    /// Declarative invariant preflight result.
    pub preflight: ScenePatchPreflight,
    /// Sim state hash before applying operations.
    pub hash_before: String,
    /// Final sim state hash after commit or rollback.
    pub hash_after: String,
}
