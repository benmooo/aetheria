//! [`PhysicsBackend`] trait implementation for [`Rapier2dBackend`].

use aetheria_math::{StateHash, Vec2, atan2_f32, canonicalize_f32};
use rapier2d::dynamics::RigidBodyBuilder;
use rapier2d::geometry::ColliderBuilder;
use rapier2d::math::Vector as RapierVec2;
use rapier2d::pipeline::ActiveEvents;

use super::events::CollectingEventHandler;
use super::{Rapier2dBackend, shared_shape_from_desc, to_interaction_groups, validate_vec2};
use crate::backend::PhysicsBackend;
use crate::joint_types::{JointDesc, JointId, JointMotorDesc, ShapeCastHit};
use crate::types::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, ColliderShape, CollisionFilter, EntityKey,
    OverlapHit, PhysicsError, PhysicsEvent, RayHit,
};

impl PhysicsBackend for Rapier2dBackend {
    type Vector = Vec2;
    type Rotation = f32;
    type Shape = ColliderShape;
    type BodyDesc = BodyDesc;
    type ColliderDesc = ColliderDesc;
    type BodyState = BodyState;
    type RayHit = RayHit;
    type OverlapHit = OverlapHit;
    type ShapeCastHit = ShapeCastHit;
    type JointDesc = JointDesc;
    type JointMotorDesc = JointMotorDesc;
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
        let canonical_shape = collider.shape.canonicalized();
        let shared_shape = shared_shape_from_desc(&canonical_shape);
        let mut co_builder = ColliderBuilder::new(shared_shape)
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
        self.one_way_platforms.remove(&entity);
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
        self.raycast_impl(origin, dir, max_distance, filter, include_sensors)
    }

    fn overlap_shape(
        &self,
        position: Vec2,
        rotation: f32,
        shape: &ColliderShape,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<OverlapHit> {
        self.overlap_shape_impl(position, rotation, shape, filter, include_sensors)
    }

    fn cast_shape(
        &self,
        position: Vec2,
        rotation: f32,
        dir: Vec2,
        shape: &ColliderShape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Option<ShapeCastHit> {
        self.cast_shape_impl(
            position,
            rotation,
            dir,
            shape,
            max_distance,
            filter,
            include_sensors,
        )
    }

    fn add_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        desc: JointDesc,
    ) -> Result<JointId, PhysicsError> {
        self.add_joint_impl(entity_a, entity_b, desc)
    }

    fn remove_joint(&mut self, joint: JointId) -> Result<(), PhysicsError> {
        self.remove_joint_impl(joint)
    }

    fn set_joint_motor(
        &mut self,
        joint: JointId,
        motor: JointMotorDesc,
    ) -> Result<(), PhysicsError> {
        self.set_joint_motor_impl(joint, motor)
    }

    #[inline]
    fn joint_count(&self) -> usize {
        self.joint_count_impl()
    }

    fn snapshot_bytes(&self) -> Result<Vec<u8>, PhysicsError> {
        self.snapshot_bytes_impl()
    }

    fn restore_bytes(&mut self, bytes: &[u8]) -> Result<(), PhysicsError> {
        self.restore_bytes_impl(bytes)
    }

    fn state_hash(&self) -> Result<StateHash, PhysicsError> {
        self.state_hash_impl()
    }

    fn set_ccd_enabled(&mut self, entity: EntityKey, enabled: bool) -> Result<(), PhysicsError> {
        let handle = self
            .entity_to_body
            .get(&entity)
            .copied()
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        let body = self
            .bodies
            .get_mut(handle)
            .ok_or(PhysicsError::UnknownEntity(entity))?;
        if body.is_ccd_enabled() != enabled {
            body.enable_ccd(enabled);
            if body.is_sleeping() {
                body.wake_up(true);
            }
        }
        Ok(())
    }

    fn is_ccd_enabled(&self, entity: EntityKey) -> Option<bool> {
        let handle = self.entity_to_body.get(&entity).copied()?;
        let body = self.bodies.get(handle)?;
        Some(body.is_ccd_enabled())
    }

    fn set_one_way_platform(
        &mut self,
        entity: EntityKey,
        one_way: bool,
    ) -> Result<(), PhysicsError> {
        if !self.entity_to_body.contains_key(&entity) {
            return Err(PhysicsError::UnknownEntity(entity));
        }
        if one_way {
            self.one_way_platforms.insert(entity);
        } else {
            self.one_way_platforms.remove(&entity);
        }
        Ok(())
    }

    #[inline]
    fn is_one_way_platform(&self, entity: EntityKey) -> bool {
        self.one_way_platforms.contains(&entity)
    }

    fn cast_shape_excluding_entities(
        &self,
        position: Vec2,
        rotation: f32,
        dir: Vec2,
        shape: &ColliderShape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
        excluded: &[EntityKey],
    ) -> Option<ShapeCastHit> {
        self.cast_shape_excluding_impl(
            position,
            rotation,
            dir,
            shape,
            max_distance,
            filter,
            include_sensors,
            excluded,
        )
    }
}
