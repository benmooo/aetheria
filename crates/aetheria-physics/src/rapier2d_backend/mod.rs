//! Deterministic `rapier2d` backend implementing [`PhysicsBackend`].
//!
//! Uses Y-down zero-gravity 2D coordinates (`gravity = (0.0, 0.0)`), fixed
//! timestep `dt = aetheria_math::DT_SECS` (`1.0 / 60.0`), `BTreeMap` entity
//! handle mappings, canonicalized floats (`-0.0` -> `+0.0`), and full
//! solver-graph `postcard` snapshotting.

mod backend_impl;
mod events;
mod joints;
mod queries;
mod snapshot;

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use rapier2d::dynamics::{
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, MultibodyJointSet,
    RigidBodyHandle, RigidBodySet, SoftBodySet,
};
use rapier2d::geometry::{
    BroadPhaseBvh, ColliderHandle, ColliderSet, DefaultBroadPhase, Group, InteractionGroups,
    InteractionTestMode, NarrowPhase, SharedShape,
};
use rapier2d::math::{Pose2, Rot2, Vector as RapierVec2};
use rapier2d::pipeline::PhysicsPipeline;

use crate::types::{
    ColliderShape, CollisionEventKind, CollisionFilter, CompoundPrimitive, EntityKey, PhysicsError,
    PhysicsEvent,
};

/// 4-byte ASCII magic header identifying an Aetheria physics snapshot envelope.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"AEPH";

/// Current binary envelope version for [`Rapier2dBackend`] snapshots.
pub const SNAPSHOT_VERSION: u16 = 1;

/// Snapshot envelope version carrying one-way platform metadata.
pub(super) const SNAPSHOT_VERSION_ONE_WAY: u16 = 2;

/// Deterministic Y-down zero-gravity 2D physics world backed by `rapier2d`.
pub struct Rapier2dBackend {
    tick: u64,
    next_event_seq: u64,
    gravity: RapierVec2,
    integration_parameters: IntegrationParameters,
    physics_pipeline: PhysicsPipeline,
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    soft_bodies: SoftBodySet,
    ccd_solver: CCDSolver,
    entity_to_body: BTreeMap<EntityKey, RigidBodyHandle>,
    body_to_entity: BTreeMap<(u32, u32), EntityKey>,
    entity_to_collider: BTreeMap<EntityKey, ColliderHandle>,
    collider_to_entity: BTreeMap<(u32, u32), EntityKey>,
    one_way_platforms: BTreeSet<EntityKey>,
    events: Vec<PhysicsEvent>,
}

impl Default for Rapier2dBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Rapier2dBackend {
    /// Creates a new Y-down zero-gravity 2D physics world with `dt = 1.0 / 60.0`.
    pub fn new() -> Self {
        Self::with_gravity(Vec2::ZERO)
    }

    /// Creates a new 2D physics world with an explicit gravity vector and `dt = 1.0 / 60.0`.
    pub fn with_gravity(gravity: Vec2) -> Self {
        let g = gravity.canonicalized();
        let integration_parameters = IntegrationParameters {
            dt: DT_SECS,
            ..IntegrationParameters::default()
        };
        Self {
            tick: 0,
            next_event_seq: 0,
            gravity: RapierVec2::new(g.x, g.y),
            integration_parameters,
            physics_pipeline: PhysicsPipeline::new(),
            islands: IslandManager::new(),
            broad_phase: BroadPhaseBvh::new(),
            narrow_phase: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            soft_bodies: SoftBodySet::new(),
            ccd_solver: CCDSolver::new(),
            entity_to_body: BTreeMap::new(),
            body_to_entity: BTreeMap::new(),
            entity_to_collider: BTreeMap::new(),
            collider_to_entity: BTreeMap::new(),
            one_way_platforms: BTreeSet::new(),
            events: Vec::new(),
        }
    }

    /// Returns the number of active contact pairs with at least one touching contact.
    pub fn active_contact_pair_count(&self) -> usize {
        self.narrow_phase
            .contact_pairs()
            .filter(|pair| pair.has_any_active_contact())
            .count()
    }

    /// Returns the number of sleeping rigid bodies.
    pub fn sleeping_body_count(&self) -> usize {
        self.bodies
            .iter()
            .filter(|(_, body)| body.is_sleeping())
            .count()
    }

    /// Returns all live entities in canonical ascending [`EntityKey`] order.
    pub fn entities(&self) -> Vec<EntityKey> {
        self.entity_to_body.keys().copied().collect()
    }

    /// Returns the maximum penetration depth across all active contact events
    /// from the most recent step (`0.0` if none).
    pub fn max_penetration_depth(&self) -> f32 {
        let mut max_depth = 0.0_f32;
        for event in &self.events {
            if matches!(
                event.kind,
                CollisionEventKind::ContactStarted | CollisionEventKind::ContactActive
            ) && event.penetration_depth > max_depth
            {
                max_depth = event.penetration_depth;
            }
        }
        canonicalize_f32(max_depth)
    }
}

pub(super) fn validate_vec2(v: Vec2, context: &'static str) -> Result<(), PhysicsError> {
    if !v.is_finite() {
        return Err(PhysicsError::NonFiniteInput { context });
    }
    Ok(())
}

pub(super) fn to_interaction_groups(filter: CollisionFilter) -> InteractionGroups {
    InteractionGroups::new(
        Group::from_bits_truncate(filter.memberships),
        Group::from_bits_truncate(filter.mask),
        InteractionTestMode::And,
    )
}

pub(super) fn shared_shape_from_desc(shape: &ColliderShape) -> SharedShape {
    match shape {
        ColliderShape::Circle { radius } => SharedShape::ball(*radius),
        ColliderShape::Cuboid {
            half_width,
            half_height,
        } => SharedShape::cuboid(*half_width, *half_height),
        ColliderShape::Compound { parts } => {
            let children = parts
                .iter()
                .map(|part| {
                    let offset = part.offset.canonicalized();
                    let rotation = canonicalize_f32(part.rotation);
                    let pose =
                        Pose2::from_parts(RapierVec2::new(offset.x, offset.y), Rot2::new(rotation));
                    let child = match part.shape {
                        CompoundPrimitive::Circle { radius } => SharedShape::ball(radius),
                        CompoundPrimitive::Cuboid {
                            half_width,
                            half_height,
                        } => SharedShape::cuboid(half_width, half_height),
                    };
                    (pose, child)
                })
                .collect();
            SharedShape::compound(children)
        }
    }
}
