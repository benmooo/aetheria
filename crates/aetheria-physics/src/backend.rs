//! Backend-agnostic physics trait seam (3D-extensible for future horizons).

use aetheria_math::StateHash;

use crate::joint_types::JointId;
use crate::types::{CollisionFilter, EntityKey, PhysicsError};

/// Deterministic physics simulation backend.
///
/// Associated types keep Horizon 1 anchored to 2D (`Rapier2dBackend`) while
/// preserving a clean seam for a future 3D implementation (e.g., `Rapier3dBackend`)
/// without altering simulation orchestration or verification harnesses.
pub trait PhysicsBackend {
    /// Spatial vector type (`Vec2` in 2D, `Vec3` in 3D).
    type Vector: Copy + Clone + PartialEq;
    /// Rotation type (`f32` radians in 2D, quaternion in 3D).
    type Rotation: Copy + Clone + PartialEq;
    /// Collider shape descriptor type.
    type Shape;
    /// Rigid-body creation descriptor type.
    type BodyDesc;
    /// Collider creation descriptor type.
    type ColliderDesc;
    /// Read-only snapshot of a body's kinematic state.
    type BodyState;
    /// Raycast hit result type.
    type RayHit;
    /// Shape overlap query hit result type.
    type OverlapHit;
    /// Swept shape-cast query hit result type.
    type ShapeCastHit;
    /// Joint creation descriptor type.
    type JointDesc;
    /// Joint motor configuration descriptor type.
    type JointMotorDesc;
    /// Canonical collision/sensor event type.
    type Event;

    /// Fixed simulation timestep in seconds (e.g., `1.0 / 60.0`).
    fn dt(&self) -> f32;

    /// Number of physics steps executed since creation.
    fn tick(&self) -> u64;

    /// Configured world gravity vector.
    fn gravity(&self) -> Self::Vector;

    /// Inserts a new entity with its rigid body and primary collider.
    fn add_body(
        &mut self,
        entity: EntityKey,
        body: Self::BodyDesc,
        collider: Self::ColliderDesc,
    ) -> Result<(), PhysicsError>;

    /// Removes an entity's rigid body, collider, and attached joints.
    fn remove_body(&mut self, entity: EntityKey) -> Result<(), PhysicsError>;

    /// Returns `true` if `entity` is registered in this physics world.
    fn contains_entity(&self, entity: EntityKey) -> bool;

    /// Returns the number of live bodies registered in this physics world.
    fn body_count(&self) -> usize;

    /// Reads an entity's current kinematic state with signed-zero normalization.
    fn body_state(&self, entity: EntityKey) -> Option<Self::BodyState>;

    /// Teleports an entity to `position` (rejecting non-finite floats).
    fn set_position(
        &mut self,
        entity: EntityKey,
        position: Self::Vector,
    ) -> Result<(), PhysicsError>;

    /// Sets a body's linear velocity (rejecting non-finite floats).
    fn set_linear_velocity(
        &mut self,
        entity: EntityKey,
        velocity: Self::Vector,
    ) -> Result<(), PhysicsError>;

    /// Applies an instantaneous linear impulse to a body (rejecting non-finite floats).
    fn apply_impulse(
        &mut self,
        entity: EntityKey,
        impulse: Self::Vector,
    ) -> Result<(), PhysicsError>;

    /// Sets the target position for a position-based kinematic body for the next step.
    fn set_kinematic_next_position(
        &mut self,
        entity: EntityKey,
        position: Self::Vector,
    ) -> Result<(), PhysicsError>;

    /// Advances the simulation by one fixed timestep and returns the canonically
    /// sorted events emitted during that step.
    fn step(&mut self) -> &[Self::Event];

    /// Returns the canonically sorted events from the most recent step.
    fn events(&self) -> &[Self::Event];

    /// Casts a ray and returns all hits sorted canonically by `(distance.to_bits(), entity)`.
    fn raycast(
        &self,
        origin: Self::Vector,
        dir: Self::Vector,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<Self::RayHit>;

    /// Casts a ray and returns the closest hit under canonical tie-breaking.
    fn raycast_first(
        &self,
        origin: Self::Vector,
        dir: Self::Vector,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Option<Self::RayHit> {
        self.raycast(origin, dir, max_distance, filter, include_sensors)
            .into_iter()
            .next()
    }

    /// Returns all colliders overlapping `shape` at `(position, rotation)`,
    /// sorted canonically by `(distance.to_bits(), entity)`.
    fn overlap_shape(
        &self,
        position: Self::Vector,
        rotation: Self::Rotation,
        shape: &Self::Shape,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<Self::OverlapHit>;

    /// Sweeps `shape` from `(position, rotation)` along `dir` up to `max_distance`,
    /// returning the closest hit if any.
    #[allow(clippy::too_many_arguments)]
    fn cast_shape(
        &self,
        position: Self::Vector,
        rotation: Self::Rotation,
        dir: Self::Vector,
        shape: &Self::Shape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Option<Self::ShapeCastHit>;

    /// Attaches a joint between `entity_a` and `entity_b`, returning its [`JointId`].
    fn add_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        desc: Self::JointDesc,
    ) -> Result<JointId, PhysicsError>;

    /// Removes a previously added joint by its [`JointId`].
    fn remove_joint(&mut self, joint: JointId) -> Result<(), PhysicsError>;

    /// Configures or updates the motor on an existing revolute or prismatic joint.
    fn set_joint_motor(
        &mut self,
        joint: JointId,
        motor: Self::JointMotorDesc,
    ) -> Result<(), PhysicsError>;

    /// Returns the number of live joints registered in this physics world.
    fn joint_count(&self) -> usize;

    /// Encodes the complete authoritative solver state and handle maps to `postcard`
    /// bytes wrapped in a checksummed envelope.
    fn snapshot_bytes(&self) -> Result<Vec<u8>, PhysicsError>;

    /// Restores the complete authoritative solver state and handle maps from bytes
    /// produced by [`Self::snapshot_bytes`].
    fn restore_bytes(&mut self, bytes: &[u8]) -> Result<(), PhysicsError>;

    /// Computes a deterministic `BLAKE3` hash over the complete physics state.
    fn state_hash(&self) -> Result<StateHash, PhysicsError>;

    /// Enables or disables Continuous Collision Detection (CCD) for `entity` at runtime.
    fn set_ccd_enabled(&mut self, entity: EntityKey, enabled: bool) -> Result<(), PhysicsError>;

    /// Returns whether Continuous Collision Detection (CCD) is enabled for `entity`,
    /// or `None` if `entity` is not registered.
    fn is_ccd_enabled(&self, entity: EntityKey) -> Option<bool>;

    /// Adds a body whose primary collider behaves as a one-way platform (solid
    /// when approached as a walkable top surface, passable from below/sides).
    fn add_one_way_body(
        &mut self,
        entity: EntityKey,
        body: Self::BodyDesc,
        collider: Self::ColliderDesc,
    ) -> Result<(), PhysicsError> {
        self.add_body(entity, body, collider)?;
        self.set_one_way_platform(entity, true)
    }

    /// Marks or unmarks an existing entity as a one-way platform.
    fn set_one_way_platform(
        &mut self,
        _entity: EntityKey,
        _one_way: bool,
    ) -> Result<(), PhysicsError> {
        Ok(())
    }

    /// Returns whether `entity` is marked as a one-way platform.
    fn is_one_way_platform(&self, _entity: EntityKey) -> bool {
        false
    }

    /// Sweeps `shape` like [`PhysicsBackend::cast_shape`], excluding colliders
    /// owned by `excluded` entities from the query.
    #[allow(clippy::too_many_arguments)]
    fn cast_shape_excluding_entities(
        &self,
        position: Self::Vector,
        rotation: Self::Rotation,
        dir: Self::Vector,
        shape: &Self::Shape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
        excluded: &[EntityKey],
    ) -> Option<Self::ShapeCastHit> {
        let _ = excluded;
        self.cast_shape(
            position,
            rotation,
            dir,
            shape,
            max_distance,
            filter,
            include_sensors,
        )
    }
}
