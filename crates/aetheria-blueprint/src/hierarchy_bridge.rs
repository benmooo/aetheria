//! Opt-in scene hierarchy bridge for `aetheria-blueprint`.
//!
//! Wires [`SceneHierarchy`], [`LocalTransform2D`], and [`GlobalTransform2D`] with
//! blueprint [`Transform2D`] and [`Rapier2dBackend`] body poses without altering the
//! canonical 16-component [`crate::blueprint_schema_registry`] or the default 10,000-tick
//! benchmark simulation loop.

use aetheria_ecs::{
    EntityId, GlobalTransform2D, HierarchyError, LocalTransform2D, SceneHierarchy,
    TRANSFORM_SCALE_BP, World,
};
use aetheria_math::Vec2;
use aetheria_physics::{PhysicsBackend, Rapier2dBackend};
use aetheria_sim::{
    SimWorld, attach_hierarchy_child, ensure_hierarchy_components, global_to_world_pos,
    global_to_world_rot_rad, propagate_scene_hierarchy as sim_propagate_scene_hierarchy,
    rad_f32_to_mdeg, world_f32_to_bp,
};

use crate::components::Transform2D;
use crate::state::entity_key;

/// Opt-in registration of [`LocalTransform2D`] and [`GlobalTransform2D`] into `world`.
///
/// Separate from [`crate::register_blueprint_components`] so [`crate::blueprint_schema_registry`]
/// retains its canonical 16-component schema hash.
pub fn register_blueprint_hierarchy_components(world: &mut World) {
    ensure_hierarchy_components(world);
}

/// Converts a blueprint [`Transform2D`] into a unit-scale [`LocalTransform2D`].
#[must_use]
pub fn transform2d_to_local(tf: Transform2D) -> LocalTransform2D {
    LocalTransform2D::new(
        world_f32_to_bp(tf.x),
        world_f32_to_bp(tf.y),
        rad_f32_to_mdeg(tf.rot),
        TRANSFORM_SCALE_BP,
        TRANSFORM_SCALE_BP,
    )
}

/// Converts a propagated [`GlobalTransform2D`] into a blueprint [`Transform2D`].
#[must_use]
pub fn global_to_transform2d(global: &GlobalTransform2D) -> Transform2D {
    let pos = global_to_world_pos(global);
    let mut tf = Transform2D::new(pos.x, pos.y, global_to_world_rot_rad(global));
    aetheria_ecs::Component::canonicalize(&mut tf);
    tf
}

/// Opt-in blueprint scene graph container pairing [`SceneHierarchy`] with position syncing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlueprintHierarchy {
    /// Underlying deterministic parent-child scene graph.
    pub hierarchy: SceneHierarchy,
}

impl BlueprintHierarchy {
    /// Creates an empty [`BlueprintHierarchy`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hierarchy: SceneHierarchy::new(),
        }
    }

    /// Attaches `child` under `parent`, registering hierarchy components on `world`
    /// if needed and seeding `parent`'s [`LocalTransform2D`] from [`Transform2D`] if absent.
    pub fn attach_child(
        &mut self,
        world: &mut World,
        child: EntityId,
        parent: EntityId,
        local: LocalTransform2D,
    ) -> Result<(), HierarchyError> {
        ensure_hierarchy_components(world);
        if world.is_alive(parent) && !world.has::<LocalTransform2D>(parent) {
            let parent_local = world
                .get::<Transform2D>(parent)
                .copied()
                .map_or(LocalTransform2D::IDENTITY, transform2d_to_local);
            let _ = world.insert(parent, parent_local);
        }
        attach_hierarchy_child(&mut self.hierarchy, world, child, parent, local)
    }

    /// Detaches `child` from its current parent, returning the previous parent if any.
    pub fn detach_child(&mut self, child: EntityId) -> Option<EntityId> {
        self.hierarchy.detach(child)
    }

    /// Syncs root entities' [`Transform2D`] into [`LocalTransform2D`] prior to propagation.
    pub fn sync_roots_from_transform2d(&self, world: &mut World) {
        if world.registry().type_id_of::<LocalTransform2D>().is_none()
            || world.registry().type_id_of::<Transform2D>().is_none()
        {
            return;
        }
        let updates: Vec<(EntityId, LocalTransform2D)> = world
            .iter::<Transform2D>()
            .into_iter()
            .filter(|(id, _)| {
                self.hierarchy.parent(*id).is_none() && world.has::<LocalTransform2D>(*id)
            })
            .map(|(id, tf)| {
                let existing = world
                    .get::<LocalTransform2D>(id)
                    .copied()
                    .unwrap_or(LocalTransform2D::IDENTITY);
                (
                    id,
                    LocalTransform2D::new(
                        world_f32_to_bp(tf.x),
                        world_f32_to_bp(tf.y),
                        rad_f32_to_mdeg(tf.rot),
                        existing.scale_x_bp,
                        existing.scale_y_bp,
                    ),
                )
            })
            .collect();
        for (id, local) in updates {
            let _ = world.insert(id, local);
        }
    }

    /// Propagates [`LocalTransform2D`] -> [`GlobalTransform2D`] and syncs world positions
    /// into [`Transform2D`] and optional [`Rapier2dBackend`] bodies.
    pub fn propagate_and_sync(
        &mut self,
        world: &mut World,
        physics: Option<&mut Rapier2dBackend>,
    ) -> usize {
        propagate_blueprint_hierarchy(world, physics, &mut self.hierarchy)
    }
}

/// Propagates `hierarchy` across `world`, syncing computed [`GlobalTransform2D`] positions
/// to [`Transform2D`] and optional [`Rapier2dBackend`] physics bodies in ascending [`EntityId`] order.
pub fn propagate_blueprint_hierarchy(
    world: &mut World,
    mut physics: Option<&mut Rapier2dBackend>,
    hierarchy: &mut SceneHierarchy,
) -> usize {
    let written = sim_propagate_scene_hierarchy(world, hierarchy);
    if written == 0 {
        return 0;
    }

    let has_tf2d = world.registry().type_id_of::<Transform2D>().is_some();
    let globals: Vec<(EntityId, GlobalTransform2D)> = world
        .iter::<GlobalTransform2D>()
        .into_iter()
        .map(|(id, g)| (id, *g))
        .collect();

    for (id, global) in globals {
        let synced_tf = global_to_transform2d(&global);
        if has_tf2d {
            if let Some(tf) = world.get_mut::<Transform2D>(id) {
                *tf = synced_tf;
            } else {
                let _ = world.insert(id, synced_tf);
            }
        }
        if let Some(phys) = physics.as_deref_mut() {
            let key = entity_key(id);
            if phys.contains_entity(key) {
                let _ = phys.set_position(key, Vec2::new(synced_tf.x, synced_tf.y));
            }
        }
    }
    written
}

/// Opt-in helper propagating `hierarchy` on a blueprint [`SimWorld`] and syncing
/// [`GlobalTransform2D`] into [`Transform2D`] and [`Rapier2dBackend`] body positions.
pub fn propagate_scene_hierarchy(sim: &mut SimWorld, hierarchy: &mut SceneHierarchy) -> usize {
    // Split borrow across ECS world and physics backend via SimWorld accessors?
    // SimWorld exposes world_mut() and physics_mut() separately, so collect globals first.
    let written = sim_propagate_scene_hierarchy(sim.world_mut(), hierarchy);
    if written == 0 {
        return 0;
    }

    let world = sim.world_mut();
    let has_tf2d = world.registry().type_id_of::<Transform2D>().is_some();
    let globals: Vec<(EntityId, Transform2D)> = world
        .iter::<GlobalTransform2D>()
        .into_iter()
        .map(|(id, g)| (id, global_to_transform2d(g)))
        .collect();

    for &(id, synced_tf) in &globals {
        if has_tf2d {
            if let Some(tf) = world.get_mut::<Transform2D>(id) {
                *tf = synced_tf;
            } else {
                let _ = world.insert(id, synced_tf);
            }
        }
    }

    let physics = sim.physics_mut();
    for &(id, synced_tf) in &globals {
        let key = entity_key(id);
        if physics.contains_entity(key) {
            let _ = physics.set_position(key, Vec2::new(synced_tf.x, synced_tf.y));
        }
    }

    written
}
