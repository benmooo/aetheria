//! Authoritative `postcard` snapshot encoding, checksummed restore, and state hashing.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{StateHash, canonicalize_f32};
use rapier2d::dynamics::{
    CCDSolver, ImpulseJointSet, IntegrationParameters, IslandManager, MultibodyJointSet,
    RigidBodyHandle, RigidBodySet, SoftBodySet,
};
use rapier2d::geometry::{ColliderHandle, ColliderSet, DefaultBroadPhase, NarrowPhase};
use rapier2d::math::Vector as RapierVec2;
use rapier2d::pipeline::PhysicsPipeline;
use serde::{Deserialize, Serialize};

use super::{Rapier2dBackend, SNAPSHOT_MAGIC, SNAPSHOT_VERSION, SNAPSHOT_VERSION_ONE_WAY};
use crate::types::{EntityKey, PhysicsError, PhysicsEvent};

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

/// Snapshot payload extension used only when one-way platform metadata exists.
///
/// Worlds without one-way platforms continue to serialize with the original
/// v1 payload byte-for-byte, preserving existing snapshot wire compatibility.
#[derive(Serialize, Deserialize)]
struct Rapier2dSnapshotV2 {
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
    one_way_platforms: BTreeSet<EntityKey>,
}

impl Rapier2dBackend {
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

    fn build_snapshot_v2(&self) -> Rapier2dSnapshotV2 {
        Rapier2dSnapshotV2 {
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
            one_way_platforms: self.one_way_platforms.clone(),
        }
    }

    pub(super) fn snapshot_bytes_impl(&self) -> Result<Vec<u8>, PhysicsError> {
        let (version, payload) = if self.one_way_platforms.is_empty() {
            let snapshot = self.build_snapshot();
            let payload = postcard::to_allocvec(&snapshot)
                .map_err(|err| PhysicsError::SnapshotEncode(err.to_string()))?;
            (SNAPSHOT_VERSION, payload)
        } else {
            let snapshot = self.build_snapshot_v2();
            let payload = postcard::to_allocvec(&snapshot)
                .map_err(|err| PhysicsError::SnapshotEncode(err.to_string()))?;
            (SNAPSHOT_VERSION_ONE_WAY, payload)
        };

        let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + CHECKSUM_LEN);
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&payload);

        let mac = StateHash::from_bytes(*blake3::hash(&out).as_bytes());
        out.extend_from_slice(mac.as_bytes());
        Ok(out)
    }

    pub(super) fn restore_bytes_impl(&mut self, bytes: &[u8]) -> Result<(), PhysicsError> {
        if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
            return Err(PhysicsError::SnapshotCorrupt("envelope too short"));
        }
        let magic = &bytes[..4];
        if magic != SNAPSHOT_MAGIC {
            return Err(PhysicsError::SnapshotCorrupt("invalid magic bytes"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != SNAPSHOT_VERSION && version != SNAPSHOT_VERSION_ONE_WAY {
            return Err(PhysicsError::UnsupportedSnapshotVersion(version));
        }

        let body_end = bytes.len() - CHECKSUM_LEN;
        let expected_mac = &bytes[body_end..];
        let actual_mac = blake3::hash(&bytes[..body_end]);
        if actual_mac.as_bytes() != expected_mac {
            return Err(PhysicsError::SnapshotCorrupt("BLAKE3 checksum mismatch"));
        }

        let payload = &bytes[HEADER_LEN..body_end];
        if version == SNAPSHOT_VERSION_ONE_WAY {
            let snap: Rapier2dSnapshotV2 = postcard::from_bytes(payload)
                .map_err(|err| PhysicsError::SnapshotDecode(err.to_string()))?;
            self.restore_field_values(
                snap.tick,
                snap.next_event_seq,
                snap.gravity,
                snap.integration_parameters,
                snap.islands,
                snap.broad_phase,
                snap.narrow_phase,
                snap.bodies,
                snap.colliders,
                snap.impulse_joints,
                snap.multibody_joints,
                snap.ccd_solver,
                snap.entity_to_body,
                snap.body_to_entity,
                snap.entity_to_collider,
                snap.collider_to_entity,
                snap.events,
            );
            self.one_way_platforms = snap.one_way_platforms;
        } else {
            let snap: Rapier2dSnapshot = postcard::from_bytes(payload)
                .map_err(|err| PhysicsError::SnapshotDecode(err.to_string()))?;
            self.restore_field_values(
                snap.tick,
                snap.next_event_seq,
                snap.gravity,
                snap.integration_parameters,
                snap.islands,
                snap.broad_phase,
                snap.narrow_phase,
                snap.bodies,
                snap.colliders,
                snap.impulse_joints,
                snap.multibody_joints,
                snap.ccd_solver,
                snap.entity_to_body,
                snap.body_to_entity,
                snap.entity_to_collider,
                snap.collider_to_entity,
                snap.events,
            );
            self.one_way_platforms = BTreeSet::new();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn restore_field_values(
        &mut self,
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
    ) {
        self.tick = tick;
        self.next_event_seq = next_event_seq;
        self.gravity = RapierVec2::new(canonicalize_f32(gravity[0]), canonicalize_f32(gravity[1]));
        self.integration_parameters = integration_parameters;
        self.physics_pipeline = PhysicsPipeline::new();
        self.islands = islands;
        self.broad_phase = broad_phase;
        self.narrow_phase = narrow_phase;
        self.bodies = bodies;
        self.colliders = colliders;
        self.impulse_joints = impulse_joints;
        self.multibody_joints = multibody_joints;
        self.soft_bodies = SoftBodySet::new();
        self.ccd_solver = ccd_solver;
        self.entity_to_body = entity_to_body;
        self.body_to_entity = body_to_entity;
        self.entity_to_collider = entity_to_collider;
        self.collider_to_entity = collider_to_entity;
        self.events = events;
    }

    pub(super) fn state_hash_impl(&self) -> Result<StateHash, PhysicsError> {
        let bytes = self.snapshot_bytes_impl()?;
        Ok(StateHash::from_bytes(*blake3::hash(&bytes).as_bytes()))
    }
}
