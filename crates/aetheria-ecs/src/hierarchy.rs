//! Deterministic 2D scene graph hierarchy and fixed-point transform propagation.
//!
//! Uses `BTreeMap`/`BTreeSet` exclusively for canonical ascending [`EntityId`] order,
//! `libm`-backed [`aetheria_math::cos_f64`] / [`aetheria_math::sin_f64`] for rotation,
//! and fixed-point basis points (`10_000` bp = `1.0`) for reproducible cross-platform
//! world-space transforms.

use crate::entity::EntityId;
use crate::error::EcsError;
use crate::schema::Component;
use crate::world::World;
use aetheria_math::{canonicalize_f64, cos_f64, sin_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::PI;
use thiserror::Error;

/// Fixed-point unit scale for 2D transforms (`10_000` basis points = `1.0` world unit or scale).
pub const TRANSFORM_SCALE_BP: i64 = 10_000;

/// Number of millidegrees in a full rotation (`360°`).
pub const FULL_CIRCLE_MDEG: i32 = 360_000;

/// Deterministic fixed-point local 2D transform component.
///
/// Positions and scales are encoded in basis points (`10_000` = `1.0`).
/// Rotation is encoded in millidegrees normalized to `[0, 360_000)`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LocalTransform2D {
    /// Local X translation in basis points (`10_000` = `1.0`).
    pub pos_x_bp: i64,
    /// Local Y translation in basis points (`10_000` = `1.0`).
    pub pos_y_bp: i64,
    /// Local rotation in millidegrees (`[0, 360_000)` after canonicalization).
    pub rot_mdeg: i32,
    /// Local X scale in basis points (`10_000` = `1.0`).
    pub scale_x_bp: i64,
    /// Local Y scale in basis points (`10_000` = `1.0`).
    pub scale_y_bp: i64,
}

impl LocalTransform2D {
    /// Identity local transform (`pos = (0, 0)`, `rot = 0`, `scale = (1.0, 1.0)`).
    pub const IDENTITY: Self = Self {
        pos_x_bp: 0,
        pos_y_bp: 0,
        rot_mdeg: 0,
        scale_x_bp: TRANSFORM_SCALE_BP,
        scale_y_bp: TRANSFORM_SCALE_BP,
    };

    /// Constructs a [`LocalTransform2D`] with `rot_mdeg` normalized into `[0, 360_000)`.
    #[must_use]
    pub const fn new(
        pos_x_bp: i64,
        pos_y_bp: i64,
        rot_mdeg: i32,
        scale_x_bp: i64,
        scale_y_bp: i64,
    ) -> Self {
        Self {
            pos_x_bp,
            pos_y_bp,
            rot_mdeg: rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG),
            scale_x_bp,
            scale_y_bp,
        }
    }

    /// Constructs a pure-translation [`LocalTransform2D`] with unit scale and zero rotation.
    #[must_use]
    pub const fn from_position(pos_x_bp: i64, pos_y_bp: i64) -> Self {
        Self {
            pos_x_bp,
            pos_y_bp,
            rot_mdeg: 0,
            scale_x_bp: TRANSFORM_SCALE_BP,
            scale_y_bp: TRANSFORM_SCALE_BP,
        }
    }
}

impl Default for LocalTransform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Component for LocalTransform2D {
    const NAME: &'static str = "core.local_transform2d";

    fn canonicalize(&mut self) {
        self.rot_mdeg = self.rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG);
    }
}

/// Computed world-space fixed-point 2D transform component.
///
/// Populated from [`LocalTransform2D`] by [`SceneHierarchy::propagate_transforms`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GlobalTransform2D {
    /// World-space X translation in basis points (`10_000` = `1.0`).
    pub world_x_bp: i64,
    /// World-space Y translation in basis points (`10_000` = `1.0`).
    pub world_y_bp: i64,
    /// World-space rotation in millidegrees (`[0, 360_000)`).
    pub world_rot_mdeg: i32,
    /// World-space X scale in basis points (`10_000` = `1.0`).
    pub world_scale_x_bp: i64,
    /// World-space Y scale in basis points (`10_000` = `1.0`).
    pub world_scale_y_bp: i64,
}

impl GlobalTransform2D {
    /// Identity world transform (`pos = (0, 0)`, `rot = 0`, `scale = (1.0, 1.0)`).
    pub const IDENTITY: Self = Self {
        world_x_bp: 0,
        world_y_bp: 0,
        world_rot_mdeg: 0,
        world_scale_x_bp: TRANSFORM_SCALE_BP,
        world_scale_y_bp: TRANSFORM_SCALE_BP,
    };
}

impl Default for GlobalTransform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Component for GlobalTransform2D {
    const NAME: &'static str = "core.global_transform2d";

    fn canonicalize(&mut self) {
        self.world_rot_mdeg = self.world_rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG);
    }
}

/// Error returned when mutating a [`SceneHierarchy`].
#[derive(Debug, Clone, Copy, Eq, PartialEq, Error)]
pub enum HierarchyError {
    /// An entity cannot be attached as its own parent.
    #[error("entity {0} cannot be parented to itself")]
    SelfParent(EntityId),

    /// Attaching `child` to `parent` would create an ancestor cycle.
    #[error("attaching {child} to {parent} would create a cycle")]
    CycleDetected {
        /// Entity being attached.
        child: EntityId,
        /// Proposed parent entity that is already a descendant of `child`.
        parent: EntityId,
    },
}

/// Deterministic parent-child scene graph backed by [`BTreeMap`] and [`BTreeSet`].
///
/// All traversals and child lists yield entities in canonical ascending [`EntityId`] order.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SceneHierarchy {
    parent_of: BTreeMap<EntityId, EntityId>,
    children_of: BTreeMap<EntityId, BTreeSet<EntityId>>,
}

impl SceneHierarchy {
    /// Creates an empty [`SceneHierarchy`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            parent_of: BTreeMap::new(),
            children_of: BTreeMap::new(),
        }
    }

    /// Attaches `child` under `parent`, detaching `child` from any previous parent.
    ///
    /// Rejects self-parenting and ancestor cycles without modifying existing links.
    pub fn attach(&mut self, child: EntityId, parent: EntityId) -> Result<(), HierarchyError> {
        if child == parent {
            return Err(HierarchyError::SelfParent(child));
        }

        // Verify `child` does not already appear in `parent`'s ancestor chain.
        let mut cursor = Some(parent);
        let mut visited = BTreeSet::new();
        while let Some(current) = cursor {
            if current == child {
                return Err(HierarchyError::CycleDetected { child, parent });
            }
            if !visited.insert(current) {
                break;
            }
            cursor = self.parent_of.get(&current).copied();
        }

        let _ = self.detach(child);
        self.parent_of.insert(child, parent);
        self.children_of.entry(parent).or_default().insert(child);
        Ok(())
    }

    /// Detaches `child` from its parent, returning the previous parent if any.
    pub fn detach(&mut self, child: EntityId) -> Option<EntityId> {
        let prev_parent = self.parent_of.remove(&child)?;
        if let Some(siblings) = self.children_of.get_mut(&prev_parent) {
            siblings.remove(&child);
            if siblings.is_empty() {
                self.children_of.remove(&prev_parent);
            }
        }
        Some(prev_parent)
    }

    /// Returns the immediate parent of `entity`, if attached.
    #[must_use]
    pub fn parent(&self, entity: EntityId) -> Option<EntityId> {
        self.parent_of.get(&entity).copied()
    }

    /// Returns the immediate children of `entity` sorted ascending by [`EntityId`].
    #[must_use]
    pub fn children(&self, entity: EntityId) -> Vec<EntityId> {
        self.children_of
            .get(&entity)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Returns all ancestors of `entity`, nearest parent first.
    #[must_use]
    pub fn ancestors(&self, entity: EntityId) -> Vec<EntityId> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        visited.insert(entity);
        let mut cursor = self.parent_of.get(&entity).copied();
        while let Some(parent) = cursor {
            if !visited.insert(parent) {
                break;
            }
            out.push(parent);
            cursor = self.parent_of.get(&parent).copied();
        }
        out
    }

    /// Returns all descendants of `root` in deterministic pre-order (children sorted ascending).
    #[must_use]
    pub fn descendants_preorder(&self, root: EntityId) -> Vec<EntityId> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        visited.insert(root);
        self.collect_preorder(root, &mut visited, &mut out);
        out
    }

    fn collect_preorder(
        &self,
        node: EntityId,
        visited: &mut BTreeSet<EntityId>,
        out: &mut Vec<EntityId>,
    ) {
        if let Some(children) = self.children_of.get(&node) {
            for &child in children {
                if visited.insert(child) {
                    out.push(child);
                    self.collect_preorder(child, visited, out);
                }
            }
        }
    }

    fn collect_postorder(
        &self,
        node: EntityId,
        visited: &mut BTreeSet<EntityId>,
        out: &mut Vec<EntityId>,
    ) {
        if let Some(children) = self.children_of.get(&node) {
            for &child in children {
                if visited.insert(child) {
                    self.collect_postorder(child, visited, out);
                }
            }
        }
        out.push(node);
    }

    /// Deterministically removes hierarchy links referencing any entity that is no longer alive.
    pub fn prune_dead(&mut self, world: &World) {
        let to_detach: Vec<EntityId> = self
            .parent_of
            .iter()
            .filter_map(|(&child, &parent)| {
                (!world.is_alive(child) || !world.is_alive(parent)).then_some(child)
            })
            .collect();
        for child in to_detach {
            let _ = self.detach(child);
        }
        self.children_of
            .retain(|&parent, children| world.is_alive(parent) && !children.is_empty());
    }

    /// Despawns `root` and all descendants in deterministic post-order (children before parent)
    /// and removes their hierarchy links from `self`.
    ///
    /// Returns the list of entities that were actually despawned in exact post-order.
    pub fn despawn_recursive(
        &mut self,
        world: &mut World,
        root: EntityId,
    ) -> Result<Vec<EntityId>, EcsError> {
        if !world.is_alive(root) {
            return Err(EcsError::EntityNotAlive(root));
        }

        let mut order = Vec::new();
        let mut visited = BTreeSet::new();
        visited.insert(root);
        self.collect_postorder(root, &mut visited, &mut order);

        let mut despawned = Vec::with_capacity(order.len());
        for entity in order {
            let _ = self.detach(entity);
            self.children_of.remove(&entity);
            if world.is_alive(entity) {
                world.despawn(entity)?;
                despawned.push(entity);
            }
        }
        Ok(despawned)
    }

    /// Propagates [`LocalTransform2D`] to [`GlobalTransform2D`] in deterministic topological order.
    ///
    /// Roots (sorted ascending by [`EntityId`]) are seeded first, followed by BFS traversal
    /// through each node's sorted children. Both [`LocalTransform2D`] and [`GlobalTransform2D`]
    /// must be registered in `world`; if either is unregistered this returns `0` without altering
    /// `world.schema_hash()`.
    ///
    /// Returns the number of [`GlobalTransform2D`] entries written.
    pub fn propagate_transforms(&self, world: &mut World) -> usize {
        if world.registry().type_id_of::<LocalTransform2D>().is_none()
            || world.registry().type_id_of::<GlobalTransform2D>().is_none()
        {
            return 0;
        }

        let locals: BTreeMap<EntityId, LocalTransform2D> = world
            .iter::<LocalTransform2D>()
            .into_iter()
            .filter(|(entity, _)| world.is_alive(*entity))
            .map(|(entity, local)| (entity, *local))
            .collect();

        if locals.is_empty() {
            return 0;
        }

        let mut queue: VecDeque<(EntityId, Option<GlobalTransform2D>)> = VecDeque::new();
        let mut visited: BTreeSet<EntityId> = BTreeSet::new();

        for &entity in locals.keys() {
            let has_local_parent = self
                .parent_of
                .get(&entity)
                .is_some_and(|parent| locals.contains_key(parent));
            if !has_local_parent && visited.insert(entity) {
                queue.push_back((entity, None));
            }
        }

        let mut computed: Vec<(EntityId, GlobalTransform2D)> = Vec::with_capacity(locals.len());

        while let Some((entity, parent_global)) = queue.pop_front() {
            let Some(&local) = locals.get(&entity) else {
                continue;
            };
            let global = compose_transform(parent_global, local);
            computed.push((entity, global));

            if let Some(children) = self.children_of.get(&entity) {
                for &child in children {
                    if locals.contains_key(&child) && visited.insert(child) {
                        queue.push_back((child, Some(global)));
                    }
                }
            }
        }

        // Handle any entities unreachable due to a hypothetical deserialized cycle.
        for (&entity, &local) in &locals {
            if visited.insert(entity) {
                let global = compose_transform(None, local);
                computed.push((entity, global));
            }
        }

        let mut written = 0usize;
        for (entity, global) in computed {
            if world.insert(entity, global).is_ok() {
                written += 1;
            }
        }
        written
    }
}

fn compose_transform(
    parent: Option<GlobalTransform2D>,
    local: LocalTransform2D,
) -> GlobalTransform2D {
    let local_rot_norm = local.rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG);
    let Some(parent) = parent else {
        return GlobalTransform2D {
            world_x_bp: local.pos_x_bp,
            world_y_bp: local.pos_y_bp,
            world_rot_mdeg: local_rot_norm,
            world_scale_x_bp: local.scale_x_bp,
            world_scale_y_bp: local.scale_y_bp,
        };
    };

    let parent_rot_norm = parent.world_rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG);
    let scaled_x = mul_scale_bp(local.pos_x_bp, parent.world_scale_x_bp);
    let scaled_y = mul_scale_bp(local.pos_y_bp, parent.world_scale_y_bp);

    let (cos_a, sin_a) = rotation_cos_sin(parent_rot_norm);
    let sx = scaled_x as f64;
    let sy = scaled_y as f64;
    let rot_x = round_to_i64(sx * cos_a - sy * sin_a);
    let rot_y = round_to_i64(sx * sin_a + sy * cos_a);

    let world_rot_mdeg = (i64::from(parent_rot_norm) + i64::from(local_rot_norm))
        .rem_euclid(i64::from(FULL_CIRCLE_MDEG)) as i32;

    GlobalTransform2D {
        world_x_bp: parent.world_x_bp.saturating_add(rot_x),
        world_y_bp: parent.world_y_bp.saturating_add(rot_y),
        world_rot_mdeg,
        world_scale_x_bp: mul_scale_bp(parent.world_scale_x_bp, local.scale_x_bp),
        world_scale_y_bp: mul_scale_bp(parent.world_scale_y_bp, local.scale_y_bp),
    }
}

fn rotation_cos_sin(rot_mdeg: i32) -> (f64, f64) {
    match rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG) {
        0 => (1.0, 0.0),
        90_000 => (0.0, 1.0),
        180_000 => (-1.0, 0.0),
        270_000 => (0.0, -1.0),
        deg_mdeg => {
            let rad = (deg_mdeg as f64) * (PI / 180_000.0);
            (cos_f64(rad), sin_f64(rad))
        }
    }
}

fn mul_scale_bp(value_bp: i64, scale_bp: i64) -> i64 {
    let prod = i128::from(value_bp) * i128::from(scale_bp);
    let scale = i128::from(TRANSFORM_SCALE_BP);
    let half = scale / 2;
    let rounded = if prod >= 0 {
        (prod + half) / scale
    } else {
        (prod - half) / scale
    };
    rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn round_to_i64(value: f64) -> i64 {
    let canon = canonicalize_f64(value);
    if !canon.is_finite() {
        return 0;
    }
    let rounded = if canon >= 0.0 {
        canon + 0.5
    } else {
        canon - 0.5
    };
    if rounded >= i64::MAX as f64 {
        i64::MAX
    } else if rounded <= i64::MIN as f64 {
        i64::MIN
    } else {
        rounded as i64
    }
}
