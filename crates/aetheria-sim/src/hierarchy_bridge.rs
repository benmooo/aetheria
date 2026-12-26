//! Opt-in bridge wiring [`SceneHierarchy`], [`LocalTransform2D`], and [`GlobalTransform2D`]
//! into [`crate::SimWorld`] and bare [`World`] instances.
//!
//! Default simulation stepping and `World::snapshot()` columns remain untouched unless
//! callers explicitly register hierarchy components and invoke [`propagate_scene_hierarchy`].

use aetheria_ecs::{
    EntityId, FULL_CIRCLE_MDEG, GlobalTransform2D, HierarchyError, LocalTransform2D,
    SceneHierarchy, TRANSFORM_SCALE_BP, World,
};
use aetheria_math::{Vec2, canonicalize_f32};

use crate::runner::SimWorld;

const DEG_PER_RAD_MDEG: f64 = 180_000.0 / std::f64::consts::PI;
const RAD_PER_MDEG: f64 = std::f64::consts::PI / 180_000.0;

/// Opt-in registration of [`LocalTransform2D`] and [`GlobalTransform2D`] into `world`.
pub fn register_hierarchy_components(world: &mut World) {
    world.register::<LocalTransform2D>();
    world.register::<GlobalTransform2D>();
}

/// Idempotently registers [`LocalTransform2D`] and [`GlobalTransform2D`] if absent.
pub fn ensure_hierarchy_components(world: &mut World) {
    if world.registry().type_id_of::<LocalTransform2D>().is_none() {
        world.register::<LocalTransform2D>();
    }
    if world.registry().type_id_of::<GlobalTransform2D>().is_none() {
        world.register::<GlobalTransform2D>();
    }
}

/// Attaches `child` under `parent` inside `hierarchy`, ensuring hierarchy components
/// are registered and assigning `local` to `child` (plus identity `LocalTransform2D`
/// on `parent` if it does not yet carry one).
pub fn attach_hierarchy_child(
    hierarchy: &mut SceneHierarchy,
    world: &mut World,
    child: EntityId,
    parent: EntityId,
    local: LocalTransform2D,
) -> Result<(), HierarchyError> {
    hierarchy.attach(child, parent)?;
    ensure_hierarchy_components(world);
    if world.is_alive(parent) && !world.has::<LocalTransform2D>(parent) {
        let _ = world.insert(parent, LocalTransform2D::IDENTITY);
    }
    if world.is_alive(child) {
        let _ = world.insert(child, local);
    }
    Ok(())
}

/// Detaches `child` from any parent in `hierarchy`, returning the previous parent if any.
pub fn detach_hierarchy_child(hierarchy: &mut SceneHierarchy, child: EntityId) -> Option<EntityId> {
    hierarchy.detach(child)
}

/// Prunes dead entities from `hierarchy` and deterministically propagates
/// [`LocalTransform2D`] into [`GlobalTransform2D`] across `world`.
///
/// Returns the number of [`GlobalTransform2D`] entries written. When hierarchy components
/// are not registered in `world`, returns `0` without altering `world.schema_hash()`.
pub fn propagate_scene_hierarchy(world: &mut World, hierarchy: &mut SceneHierarchy) -> usize {
    hierarchy.prune_dead(world);
    hierarchy.propagate_transforms(world)
}

/// Converts a fixed-point basis-point value (`10_000` bp = `1.0`) to canonicalized `f32`.
#[inline]
#[must_use]
pub fn bp_to_world_f32(value_bp: i64) -> f32 {
    canonicalize_f32((value_bp as f64 / TRANSFORM_SCALE_BP as f64) as f32)
}

/// Converts a world-space `f32` value into fixed-point basis points (`10_000` bp = `1.0`).
#[inline]
#[must_use]
pub fn world_f32_to_bp(value: f32) -> i64 {
    let clean = canonicalize_f32(value);
    if !clean.is_finite() {
        return 0;
    }
    let scaled = f64::from(clean) * (TRANSFORM_SCALE_BP as f64);
    let rounded = if scaled >= 0.0 {
        scaled + 0.5
    } else {
        scaled - 0.5
    };
    rounded.clamp(i64::MIN as f64, i64::MAX as f64) as i64
}

/// Converts normalized millidegrees `[0, 360_000)` to canonicalized radians `f32`.
#[inline]
#[must_use]
pub fn mdeg_to_rad_f32(rot_mdeg: i32) -> f32 {
    let norm = rot_mdeg.rem_euclid(FULL_CIRCLE_MDEG);
    canonicalize_f32((f64::from(norm) * RAD_PER_MDEG) as f32)
}

/// Converts radians `f32` into normalized millidegrees `[0, 360_000)`.
#[inline]
#[must_use]
pub fn rad_f32_to_mdeg(rot_rad: f32) -> i32 {
    let clean = canonicalize_f32(rot_rad);
    if !clean.is_finite() {
        return 0;
    }
    let raw = f64::from(clean) * DEG_PER_RAD_MDEG;
    let rounded = if raw >= 0.0 { raw + 0.5 } else { raw - 0.5 };
    (rounded as i64).rem_euclid(i64::from(FULL_CIRCLE_MDEG)) as i32
}

/// Extracts world-space position `(x, y)` from a [`GlobalTransform2D`].
#[inline]
#[must_use]
pub fn global_to_world_pos(global: &GlobalTransform2D) -> Vec2 {
    Vec2::new(
        bp_to_world_f32(global.world_x_bp),
        bp_to_world_f32(global.world_y_bp),
    )
}

/// Extracts world-space rotation in radians from a [`GlobalTransform2D`].
#[inline]
#[must_use]
pub fn global_to_world_rot_rad(global: &GlobalTransform2D) -> f32 {
    mdeg_to_rad_f32(global.world_rot_mdeg)
}

impl SimWorld {
    /// Opt-in helper propagating `hierarchy` across this simulation's ECS world.
    pub fn propagate_scene_hierarchy(&mut self, hierarchy: &mut SceneHierarchy) -> usize {
        propagate_scene_hierarchy(self.world_mut(), hierarchy)
    }
}
