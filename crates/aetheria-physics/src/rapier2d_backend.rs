//! Deterministic `rapier2d` backend implementing [`PhysicsBackend`].
//!
//! Uses Y-down zero-gravity 2D coordinates (`gravity = (0.0, 0.0)`), fixed
//! timestep `dt = aetheria_math::DT_SECS` (`1.0 / 60.0`), `BTreeMap` entity
//! handle mappings, canonicalized floats (`-0.0` -> `+0.0`), and full
//! solver-graph `postcard` snapshotting.

use std::collections::BTreeMap;
use std::sync::Mutex;

use aetheria_math::{DT_SECS, StateHash, Vec2, atan2_f32, canonicalize_f32};
use rapier2d::dynamics::{
    CCDSolver, FixedJointBuilder, ImpulseJointSet, IntegrationParameters, IslandManager,
    MultibodyJointSet, RevoluteJointBuilder, RigidBodyBuilder, RigidBodyHandle, RigidBodySet,
    SoftBodySet,
};
use rapier2d::geometry::{
    BroadPhaseBvh, ColliderBuilder, ColliderHandle, ColliderSet, CollisionEvent,
    CollisionEventFlags, ContactPair, DefaultBroadPhase, Group, InteractionGroups,
    InteractionTestMode, NarrowPhase, Ray, SharedShape,
};
use rapier2d::math::{Pose2, Rot2, Vector as RapierVec2};
use rapier2d::pipeline::{
    ActiveEvents, EventHandler, PhysicsPipeline, QueryFilter, QueryFilterFlags,
};
use serde::{Deserialize, Serialize};

use crate::backend::PhysicsBackend;
use crate::types::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, ColliderShape, CollisionEventKind,
    CollisionFilter, EntityKey, OverlapHit, PhysicsError, PhysicsEvent, RayHit,
};

/// 4-byte ASCII magic header identifying an Aetheria physics snapshot envelope.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"AEPH";

/// Current binary envelope version for [`Rapier2dBackend`] snapshots.
pub const SNAPSHOT_VERSION: u16 = 1;

const HEADER_LEN: usize = 4 + 2;
const CHECKSUM_LEN: usize = 32;

/// Complete serializable snapshot of [`Rapier2dBackend`].
///
/// Captures the entire Rapier solver graph required by ADR-0002 so mid-collision
/// rewinds preserve warm-start impulses, contact manifolds, sleep islands, joints,
/// and CCD solver state identically.
#[derive(Serialize, Deserialize)]
struct Rapier2dSnapshot {
    tick: u64,
    next_event_seq: u64,
    gravity: [f32; 2],
    integration_parameters: IntegrationParameters,
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    ccd_solver: CCDSolver,
    entity_to_body: BTreeMap<EntityKey, RigidBodyHandle>,
    body_to_entity: BTreeMap<(u32, u32), EntityKey>,
    entity_to_collider: BTreeMap<EntityKey, ColliderHandle>,
    collider_to_entity: BTreeMap<(u32, u32), EntityKey>,
    events: Vec<PhysicsEvent>,
}

/// Raw collision/sensor event captured during [`PhysicsPipeline::step`].
#[derive(Copy, Clone, Debug)]
struct RawCollisionEvent {
    h1: (u32, u32),
    h2: (u32, u32),
    started: bool,
    is_sensor: bool,
    is_removed: bool,
    penetration_depth: f32,
    normal: Vec2,
    total_impulse: f32,
}

/// Deterministic event collector used during a single-threaded Rapier step.
#[derive(Default)]
struct CollectingEventHandler {
    raw_events: Mutex<Vec<RawCollisionEvent>>,
}

impl CollectingEventHandler {
    fn drain(&self) -> Vec<RawCollisionEvent> {
        match self.raw_events.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }
}

impl EventHandler for CollectingEventHandler {
    fn handle_collision_event(
        &self,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        event: CollisionEvent,
        contact_pair: Option<&ContactPair>,
    ) {
        let (h1, h2, flags, started) = match event {
            CollisionEvent::Started(a, b, flags) => (a, b, flags, true),
            CollisionEvent::Stopped(a, b, flags) => (a, b, flags, false),
        };
        let is_sensor = flags.contains(CollisionEventFlags::SENSOR);
        let is_removed = flags.contains(CollisionEventFlags::REMOVED);
        let (penetration_depth, normal, total_impulse) = if !is_sensor {
            extract_contact_summary(contact_pair)
        } else {
            (0.0, Vec2::ZERO, 0.0)
        };
        let raw = RawCollisionEvent {
            h1: h1.into_raw_parts(),
            h2: h2.into_raw_parts(),
            started,
            is_sensor,
            is_removed,
            penetration_depth,
            normal,
            total_impulse,
        };
        match self.raw_events.lock() {
            Ok(mut guard) => guard.push(raw),
            Err(poisoned) => poisoned.into_inner().push(raw),
        }
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        _contact_pair: &ContactPair,
        _total_force_magnitude: f32,
    ) {
    }

    fn handle_soft_body_tear_event(
        &self,
        _soft_bodies: &SoftBodySet,
        _event: &rapier2d::dynamics::SoftBodyTearEvent,
    ) {
    }
}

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
            events: Vec::new(),
        }
    }

    /// Attaches a fixed impulse joint between two existing entities.
    pub fn add_fixed_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
    ) -> Result<(), PhysicsError> {
        validate_vec2(local_anchor_a, "joint.local_anchor_a")?;
        validate_vec2(local_anchor_b, "joint.local_anchor_b")?;
        let h1 = self
            .entity_to_body
            .get(&entity_a)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity_a))?;
        let h2 = self
            .entity_to_body
            .get(&entity_b)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity_b))?;
        if entity_a == entity_b {
            return Err(PhysicsError::JointError(
                "cannot attach a joint from an entity to itself".to_owned(),
            ));
        }
        let a = local_anchor_a.canonicalized();
        let b = local_anchor_b.canonicalized();
        let joint = FixedJointBuilder::new()
            .local_anchor1(RapierVec2::new(a.x, a.y))
            .local_anchor2(RapierVec2::new(b.x, b.y))
            .build();
        self.impulse_joints.insert(h1, h2, joint, true);
        Ok(())
    }

    /// Attaches a revolute (pin/hinge) impulse joint between two existing entities.
    pub fn add_revolute_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
    ) -> Result<(), PhysicsError> {
        validate_vec2(local_anchor_a, "joint.local_anchor_a")?;
        validate_vec2(local_anchor_b, "joint.local_anchor_b")?;
        let h1 = self
            .entity_to_body
            .get(&entity_a)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity_a))?;
        let h2 = self
            .entity_to_body
            .get(&entity_b)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity_b))?;
        if entity_a == entity_b {
            return Err(PhysicsError::JointError(
                "cannot attach a joint from an entity to itself".to_owned(),
            ));
        }
        let a = local_anchor_a.canonicalized();
        let b = local_anchor_b.canonicalized();
        let joint = RevoluteJointBuilder::new()
            .local_anchor1(RapierVec2::new(a.x, a.y))
            .local_anchor2(RapierVec2::new(b.x, b.y))
            .build();
        self.impulse_joints.insert(h1, h2, joint, true);
        Ok(())
    }

    /// Returns the number of impulse joints currently registered.
    pub fn impulse_joint_count(&self) -> usize {
        self.impulse_joints.len()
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

    fn build_snapshot(&self) -> Rapier2dSnapshot {
        Rapier2dSnapshot {
            tick: self.tick,
            next_event_seq: self.next_event_seq,
            gravity: [
                canonicalize_f32(self.gravity.x),
                canonicalize_f32(self.gravity.y),
            ],
            integration_parameters: self.integration_parameters,
            islands: self.islands.clone(),
            broad_phase: self.broad_phase.clone(),
            narrow_phase: self.narrow_phase.clone(),
            bodies: self.bodies.clone(),
            colliders: self.colliders.clone(),
            impulse_joints: self.impulse_joints.clone(),
            multibody_joints: self.multibody_joints.clone(),
            ccd_solver: self.ccd_solver.clone(),
            entity_to_body: self.entity_to_body.clone(),
            body_to_entity: self.body_to_entity.clone(),
            entity_to_collider: self.entity_to_collider.clone(),
            collider_to_entity: self.collider_to_entity.clone(),
            events: self.events.clone(),
        }
    }

    fn build_query_filter(
        &self,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> QueryFilter<'_> {
        let mut flags = QueryFilterFlags::empty();
        if !include_sensors {
            flags |= QueryFilterFlags::EXCLUDE_SENSORS;
        }
        QueryFilter {
            flags,
            groups: Some(to_interaction_groups(filter)),
            exclude_collider: None,
            exclude_rigid_body: None,
            predicate: None,
        }
    }

    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_event_seq;
        self.next_event_seq = self.next_event_seq.wrapping_add(1);
        seq
    }

    fn build_events(&mut self, raw_events: Vec<RawCollisionEvent>) -> Vec<PhysicsEvent> {
        let mut out = Vec::new();

        for raw in raw_events {
            let (Some(ea), Some(eb)) = (
                self.collider_to_entity.get(&raw.h1).copied(),
                self.collider_to_entity.get(&raw.h2).copied(),
            ) else {
                // Skip events referencing removed colliders (e.g. during teardown).
                if raw.is_removed {
                    continue;
                }
                continue;
            };
            let (entity_a, entity_b, normal) = canonicalize_pair(ea, eb, raw.normal);
            let kind = if raw.is_sensor {
                if raw.started {
                    CollisionEventKind::SensorEntered
                } else {
                    CollisionEventKind::SensorExited
                }
            } else if raw.started {
                CollisionEventKind::ContactStarted
            } else {
                CollisionEventKind::ContactStopped
            };
            let seq = self.alloc_seq();
            out.push(PhysicsEvent {
                entity_a,
                entity_b,
                kind,
                seq,
                penetration_depth: canonicalize_f32(raw.penetration_depth.max(0.0)),
                normal: if raw.is_sensor || !raw.started {
                    Vec2::ZERO
                } else {
                    normal.canonicalized()
                },
                total_impulse: if raw.is_sensor || !raw.started {
                    0.0
                } else {
                    canonicalize_f32(raw.total_impulse)
                },
            });
        }

        // Emit ContactActive for every currently touching solid pair so invariants
        // like `no_wall_tunneling` observe penetration depth on every tick.
        let mut active_pairs: Vec<(EntityKey, EntityKey, f32, Vec2, f32)> = Vec::new();
        for pair in self.narrow_phase.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let h1 = pair.collider1.into_raw_parts();
            let h2 = pair.collider2.into_raw_parts();
            let (Some(ea), Some(eb)) = (
                self.collider_to_entity.get(&h1).copied(),
                self.collider_to_entity.get(&h2).copied(),
            ) else {
                continue;
            };
            let (depth, raw_normal, total_impulse) = extract_contact_summary(Some(pair));
            let (entity_a, entity_b, normal) = canonicalize_pair(ea, eb, raw_normal);
            active_pairs.push((entity_a, entity_b, depth, normal, total_impulse));
        }

        // Sort active pairs canonically before assigning monotonic sequence numbers
        // so `seq` never depends on internal narrow-phase bucket iteration order.
        active_pairs.sort_by_key(|(a, b, _, _, _)| (*a, *b));

        for (entity_a, entity_b, depth, normal, total_impulse) in active_pairs {
            let seq = self.alloc_seq();
            out.push(PhysicsEvent {
                entity_a,
                entity_b,
                kind: CollisionEventKind::ContactActive,
                seq,
                penetration_depth: canonicalize_f32(depth.max(0.0)),
                normal: normal.canonicalized(),
                total_impulse: canonicalize_f32(total_impulse),
            });
        }

        out.sort_by_key(PhysicsEvent::sort_key);
        out
    }
}

impl PhysicsBackend for Rapier2dBackend {
    type Vector = Vec2;
    type Rotation = f32;
    type Shape = ColliderShape;
    type BodyDesc = BodyDesc;
    type ColliderDesc = ColliderDesc;
    type BodyState = BodyState;
    type RayHit = RayHit;
    type OverlapHit = OverlapHit;
    type Event = PhysicsEvent;

    #[inline]
    fn dt(&self) -> f32 {
        self.integration_parameters.dt
    }

    #[inline]
    fn tick(&self) -> u64 {
        self.tick
    }

    #[inline]
    fn gravity(&self) -> Vec2 {
        Vec2::new(
            canonicalize_f32(self.gravity.x),
            canonicalize_f32(self.gravity.y),
        )
    }

    fn add_body(
        &mut self,
        entity: EntityKey,
        body: BodyDesc,
        collider: ColliderDesc,
    ) -> Result<(), PhysicsError> {
        if self.entity_to_body.contains_key(&entity) {
            return Err(PhysicsError::DuplicateEntity(entity));
        }
        body.validate()?;
        collider.validate()?;

        let pos = body.position.canonicalized();
        let vel = body.linear_velocity.canonicalized();
        let rot = canonicalize_f32(body.rotation);
        let ang_vel = canonicalize_f32(body.angular_velocity);

        let mut rb_builder = match body.kind {
            BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
            BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            BodyKind::Fixed => RigidBodyBuilder::fixed(),
        }
        .translation(RapierVec2::new(pos.x, pos.y))
        .rotation(rot)
        .linvel(RapierVec2::new(vel.x, vel.y))
        .angvel(ang_vel)
        .linear_damping(canonicalize_f32(body.linear_damping))
        .angular_damping(canonicalize_f32(body.angular_damping))
        .ccd_enabled(body.ccd_enabled)
        .can_sleep(body.can_sleep);

        if body.lock_rotation {
            rb_builder = rb_builder.lock_rotations();
        }

        let rb_handle = self.bodies.insert(rb_builder.build());

        let offset = collider.offset.canonicalized();
        let mut co_builder = match collider.shape.canonicalized() {
            ColliderShape::Circle { radius } => ColliderBuilder::ball(radius),
            ColliderShape::Cuboid {
                half_width,
                half_height,
            } => ColliderBuilder::cuboid(half_width, half_height),
        }
        .translation(RapierVec2::new(offset.x, offset.y))
        .collision_groups(to_interaction_groups(collider.filter))
        .sensor(collider.is_sensor)
        .friction(canonicalize_f32(collider.friction))
        .restitution(canonicalize_f32(collider.restitution))
        .density(canonicalize_f32(collider.density));

        if collider.active_events {
            co_builder = co_builder.active_events(ActiveEvents::COLLISION_EVENTS);
        }

        let co_handle =
            self.colliders
                .insert_with_parent(co_builder.build(), rb_handle, &mut self.bodies);

        self.entity_to_body.insert(entity, rb_handle);
        self.body_to_entity
            .insert(rb_handle.into_raw_parts(), entity);
        self.entity_to_collider.insert(entity, co_handle);
        self.collider_to_entity
            .insert(co_handle.into_raw_parts(), entity);

        Ok(())
    }

    fn remove_body(&mut self, entity: EntityKey) -> Result<(), PhysicsError> {
        let rb_handle = self
            .entity_to_body
            .remove(&entity)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        self.body_to_entity.remove(&rb_handle.into_raw_parts());
        if let Some(co_handle) = self.entity_to_collider.remove(&entity) {
            self.collider_to_entity.remove(&co_handle.into_raw_parts());
        }
        self.bodies.remove(
            rb_handle,
            &mut self.islands,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            &mut self.soft_bodies,
            true,
        );
        Ok(())
    }

    #[inline]
    fn contains_entity(&self, entity: EntityKey) -> bool {
        self.entity_to_body.contains_key(&entity)
    }

    #[inline]
    fn body_count(&self) -> usize {
        self.entity_to_body.len()
    }

    fn body_state(&self, entity: EntityKey) -> Option<BodyState> {
        let handle = self.entity_to_body.get(&entity).copied()?;
        let body = self.bodies.get(handle)?;
        let t = body.translation();
        let v = body.linvel();
        let r = body.rotation();
        let angle = atan2_f32(r.sin(), r.cos());
        Some(BodyState {
            position: Vec2::new(canonicalize_f32(t.x), canonicalize_f32(t.y)),
            rotation: canonicalize_f32(angle),
            linear_velocity: Vec2::new(canonicalize_f32(v.x), canonicalize_f32(v.y)),
            angular_velocity: canonicalize_f32(body.angvel()),
            sleeping: body.is_sleeping(),
        })
    }

    fn set_position(&mut self, entity: EntityKey, position: Vec2) -> Result<(), PhysicsError> {
        validate_vec2(position, "position")?;
        let handle = self
            .entity_to_body
            .get(&entity)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let body = self
            .bodies
            .get_mut(handle)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let p = position.canonicalized();
        body.set_translation(RapierVec2::new(p.x, p.y), true);
        Ok(())
    }

    fn set_linear_velocity(
        &mut self,
        entity: EntityKey,
        velocity: Vec2,
    ) -> Result<(), PhysicsError> {
        validate_vec2(velocity, "linear_velocity")?;
        let handle = self
            .entity_to_body
            .get(&entity)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let body = self
            .bodies
            .get_mut(handle)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let v = velocity.canonicalized();
        body.set_linvel(RapierVec2::new(v.x, v.y), true);
        Ok(())
    }

    fn apply_impulse(&mut self, entity: EntityKey, impulse: Vec2) -> Result<(), PhysicsError> {
        validate_vec2(impulse, "impulse")?;
        let handle = self
            .entity_to_body
            .get(&entity)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let body = self
            .bodies
            .get_mut(handle)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let imp = impulse.canonicalized();
        body.apply_impulse(RapierVec2::new(imp.x, imp.y), true);
        Ok(())
    }

    fn set_kinematic_next_position(
        &mut self,
        entity: EntityKey,
        position: Vec2,
    ) -> Result<(), PhysicsError> {
        validate_vec2(position, "kinematic_next_position")?;
        let handle = self
            .entity_to_body
            .get(&entity)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let body = self
            .bodies
            .get_mut(handle)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let p = position.canonicalized();
        body.set_next_kinematic_translation(RapierVec2::new(p.x, p.y));
        Ok(())
    }

    fn step(&mut self) -> &[PhysicsEvent] {
        let collector = CollectingEventHandler::default();
        self.physics_pipeline.step(
            self.gravity,
            &self.integration_parameters,
            &mut self.islands,
            &mut self.broad_phase,
            &mut self.narrow_phase,
            &mut self.bodies,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            &mut self.soft_bodies,
            &mut self.ccd_solver,
            &(),
            &collector,
        );
        self.tick = self.tick.wrapping_add(1);
        let raw_events = collector.drain();
        let events = self.build_events(raw_events);
        self.events = events;
        &self.events
    }

    #[inline]
    fn events(&self) -> &[PhysicsEvent] {
        &self.events
    }

    fn raycast(
        &self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<RayHit> {
        if !origin.is_finite()
            || !dir.is_finite()
            || !max_distance.is_finite()
            || max_distance < 0.0
        {
            return Vec::new();
        }
        let Some(norm_dir) = dir.try_normalize() else {
            return Vec::new();
        };
        let o = origin.canonicalized();
        let d = norm_dir.canonicalized();
        let ray = Ray::new(RapierVec2::new(o.x, o.y), RapierVec2::new(d.x, d.y));
        let query_filter = self.build_query_filter(filter, include_sensors);
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            query_filter,
        );

        let mut hits: Vec<RayHit> = qp
            .intersect_ray(ray, max_distance, true)
            .filter_map(|(co_handle, collider, intersection)| {
                let entity = self
                    .collider_to_entity
                    .get(&co_handle.into_raw_parts())
                    .copied()?;
                let distance = canonicalize_f32(intersection.time_of_impact);
                let point = ray.point_at(distance);
                let n = intersection.normal;
                Some(RayHit {
                    entity,
                    distance,
                    point: Vec2::new(canonicalize_f32(point.x), canonicalize_f32(point.y)),
                    normal: Vec2::new(canonicalize_f32(n.x), canonicalize_f32(n.y)),
                    is_sensor: collider.is_sensor(),
                })
            })
            .collect();

        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits
    }

    fn overlap_shape(
        &self,
        position: Vec2,
        rotation: f32,
        shape: &ColliderShape,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<OverlapHit> {
        if !position.is_finite() || !rotation.is_finite() || shape.validate().is_err() {
            return Vec::new();
        }
        let p = position.canonicalized();
        let r = canonicalize_f32(rotation);
        let shared = match shape.canonicalized() {
            ColliderShape::Circle { radius } => SharedShape::ball(radius),
            ColliderShape::Cuboid {
                half_width,
                half_height,
            } => SharedShape::cuboid(half_width, half_height),
        };
        let pose = Pose2::from_parts(RapierVec2::new(p.x, p.y), Rot2::new(r));
        let query_filter = self.build_query_filter(filter, include_sensors);
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            query_filter,
        );

        let mut hits: Vec<OverlapHit> = qp
            .intersect_shape(pose, shared.as_ref())
            .filter_map(|(co_handle, collider)| {
                let entity = self
                    .collider_to_entity
                    .get(&co_handle.into_raw_parts())
                    .copied()?;
                let t = collider.translation();
                let co_pos = Vec2::new(canonicalize_f32(t.x), canonicalize_f32(t.y));
                let distance = canonicalize_f32(p.distance(co_pos));
                Some(OverlapHit {
                    entity,
                    distance,
                    is_sensor: collider.is_sensor(),
                })
            })
            .collect();

        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits
    }

    fn snapshot_bytes(&self) -> Result<Vec<u8>, PhysicsError> {
        let snapshot = self.build_snapshot();
        let payload = postcard::to_allocvec(&snapshot)
            .map_err(|err| PhysicsError::SnapshotEncode(err.to_string()))?;

        let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + CHECKSUM_LEN);
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&payload);

        let mac = StateHash::from_bytes(*blake3::hash(&out).as_bytes());
        out.extend_from_slice(mac.as_bytes());
        Ok(out)
    }

    fn restore_bytes(&mut self, bytes: &[u8]) -> Result<(), PhysicsError> {
        if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
            return Err(PhysicsError::SnapshotCorrupt("envelope too short"));
        }
        let magic = &bytes[..4];
        if magic != SNAPSHOT_MAGIC {
            return Err(PhysicsError::SnapshotCorrupt("invalid magic bytes"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != SNAPSHOT_VERSION {
            return Err(PhysicsError::UnsupportedSnapshotVersion(version));
        }

        let body_end = bytes.len() - CHECKSUM_LEN;
        let expected_mac = &bytes[body_end..];
        let actual_mac = blake3::hash(&bytes[..body_end]);
        if actual_mac.as_bytes() != expected_mac {
            return Err(PhysicsError::SnapshotCorrupt("BLAKE3 checksum mismatch"));
        }

        let payload = &bytes[HEADER_LEN..body_end];
        let snap: Rapier2dSnapshot = postcard::from_bytes(payload)
            .map_err(|err| PhysicsError::SnapshotDecode(err.to_string()))?;

        self.tick = snap.tick;
        self.next_event_seq = snap.next_event_seq;
        self.gravity = RapierVec2::new(
            canonicalize_f32(snap.gravity[0]),
            canonicalize_f32(snap.gravity[1]),
        );
        self.integration_parameters = snap.integration_parameters;
        self.physics_pipeline = PhysicsPipeline::new();
        self.islands = snap.islands;
        self.broad_phase = snap.broad_phase;
        self.narrow_phase = snap.narrow_phase;
        self.bodies = snap.bodies;
        self.colliders = snap.colliders;
        self.impulse_joints = snap.impulse_joints;
        self.multibody_joints = snap.multibody_joints;
        self.soft_bodies = SoftBodySet::new();
        self.ccd_solver = snap.ccd_solver;
        self.entity_to_body = snap.entity_to_body;
        self.body_to_entity = snap.body_to_entity;
        self.entity_to_collider = snap.entity_to_collider;
        self.collider_to_entity = snap.collider_to_entity;
        self.events = snap.events;
        Ok(())
    }

    fn state_hash(&self) -> Result<StateHash, PhysicsError> {
        let bytes = self.snapshot_bytes()?;
        Ok(StateHash::from_bytes(*blake3::hash(&bytes).as_bytes()))
    }
}

fn validate_vec2(v: Vec2, context: &'static str) -> Result<(), PhysicsError> {
    if !v.is_finite() {
        return Err(PhysicsError::NonFiniteInput { context });
    }
    Ok(())
}

fn to_interaction_groups(filter: CollisionFilter) -> InteractionGroups {
    InteractionGroups::new(
        Group::from_bits_truncate(filter.memberships),
        Group::from_bits_truncate(filter.mask),
        InteractionTestMode::And,
    )
}

fn canonicalize_pair(ea: EntityKey, eb: EntityKey, normal: Vec2) -> (EntityKey, EntityKey, Vec2) {
    if ea <= eb {
        (ea, eb, normal.canonicalized())
    } else {
        (eb, ea, Vec2::new(-normal.x, -normal.y).canonicalized())
    }
}

fn extract_contact_summary(contact_pair: Option<&ContactPair>) -> (f32, Vec2, f32) {
    let Some(pair) = contact_pair else {
        return (0.0, Vec2::ZERO, 0.0);
    };
    let total_impulse = canonicalize_f32(pair.total_impulse_magnitude());
    if let Some((manifold, contact)) = pair.find_deepest_contact() {
        let penetration_depth = canonicalize_f32((-contact.dist).max(0.0));
        let n = manifold.data.normal;
        let normal = Vec2::new(canonicalize_f32(n.x), canonicalize_f32(n.y));
        (penetration_depth, normal, total_impulse)
    } else {
        (0.0, Vec2::ZERO, total_impulse)
    }
}
