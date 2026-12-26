//! Impulse joint creation, removal, and backward-compatible helpers.

use aetheria_math::{Vec2, canonicalize_f32};
use rapier2d::dynamics::{
    FixedJointBuilder, GenericJoint, ImpulseJointHandle, JointAxesMask, JointAxis,
    PrismaticJointBuilder, RevoluteJointBuilder, RopeJointBuilder, SpringJointBuilder,
};
use rapier2d::math::Vector as RapierVec2;

use super::Rapier2dBackend;
use crate::backend::PhysicsBackend;
use crate::joint_types::{JointDesc, JointId, JointMotorDesc};
use crate::types::{EntityKey, PhysicsError};

impl Rapier2dBackend {
    /// Attaches a fixed impulse joint between two existing entities.
    pub fn add_fixed_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
    ) -> Result<(), PhysicsError> {
        self.add_joint(
            entity_a,
            entity_b,
            JointDesc::Fixed {
                local_anchor_a,
                local_anchor_b,
            },
        )
        .map(|_| ())
    }

    /// Attaches a revolute (pin/hinge) impulse joint between two existing entities.
    pub fn add_revolute_joint(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
    ) -> Result<(), PhysicsError> {
        self.add_joint(
            entity_a,
            entity_b,
            JointDesc::Revolute {
                local_anchor_a,
                local_anchor_b,
                limits: None,
            },
        )
        .map(|_| ())
    }

    /// Returns the number of impulse joints currently registered.
    pub fn impulse_joint_count(&self) -> usize {
        self.joint_count()
    }

    pub(super) fn add_joint_impl(
        &mut self,
        entity_a: EntityKey,
        entity_b: EntityKey,
        desc: JointDesc,
    ) -> Result<JointId, PhysicsError> {
        desc.validate()?;
        if entity_a == entity_b {
            return Err(PhysicsError::JointError(
                "cannot attach a joint from an entity to itself".to_owned(),
            ));
        }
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

        let generic = match desc.canonicalized() {
            JointDesc::Fixed {
                local_anchor_a,
                local_anchor_b,
            } => GenericJoint::from(
                FixedJointBuilder::new()
                    .local_anchor1(RapierVec2::new(local_anchor_a.x, local_anchor_a.y))
                    .local_anchor2(RapierVec2::new(local_anchor_b.x, local_anchor_b.y))
                    .build(),
            ),
            JointDesc::Revolute {
                local_anchor_a,
                local_anchor_b,
                limits,
            } => {
                let mut builder = RevoluteJointBuilder::new()
                    .local_anchor1(RapierVec2::new(local_anchor_a.x, local_anchor_a.y))
                    .local_anchor2(RapierVec2::new(local_anchor_b.x, local_anchor_b.y));
                if let Some([min, max]) = limits {
                    builder = builder.limits([canonicalize_f32(min), canonicalize_f32(max)]);
                }
                GenericJoint::from(builder.build())
            }
            JointDesc::Prismatic {
                local_anchor_a,
                local_anchor_b,
                axis,
                limits,
            } => {
                let norm_axis = axis
                    .try_normalize()
                    .ok_or_else(|| {
                        PhysicsError::JointError("prismatic joint axis must be non-zero".to_owned())
                    })?
                    .canonicalized();
                let mut builder =
                    PrismaticJointBuilder::new(RapierVec2::new(norm_axis.x, norm_axis.y))
                        .local_anchor1(RapierVec2::new(local_anchor_a.x, local_anchor_a.y))
                        .local_anchor2(RapierVec2::new(local_anchor_b.x, local_anchor_b.y));
                if let Some([min, max]) = limits {
                    builder = builder.limits([canonicalize_f32(min), canonicalize_f32(max)]);
                }
                GenericJoint::from(builder.build())
            }
            JointDesc::Rope {
                local_anchor_a,
                local_anchor_b,
                max_distance,
            } => GenericJoint::from(
                RopeJointBuilder::new(canonicalize_f32(max_distance))
                    .local_anchor1(RapierVec2::new(local_anchor_a.x, local_anchor_a.y))
                    .local_anchor2(RapierVec2::new(local_anchor_b.x, local_anchor_b.y))
                    .build(),
            ),
            JointDesc::Spring {
                local_anchor_a,
                local_anchor_b,
                rest_length,
                stiffness,
                damping,
            } => GenericJoint::from(
                SpringJointBuilder::new(
                    canonicalize_f32(rest_length),
                    canonicalize_f32(stiffness),
                    canonicalize_f32(damping),
                )
                .local_anchor1(RapierVec2::new(local_anchor_a.x, local_anchor_a.y))
                .local_anchor2(RapierVec2::new(local_anchor_b.x, local_anchor_b.y))
                .build(),
            ),
        };

        let handle = self.impulse_joints.insert(h1, h2, generic, true);
        let (index, generation) = handle.into_raw_parts();
        Ok(JointId::from_parts(index, generation))
    }

    pub(super) fn remove_joint_impl(&mut self, joint: JointId) -> Result<(), PhysicsError> {
        let handle = ImpulseJointHandle::from_raw_parts(joint.index(), joint.generation());
        if self.impulse_joints.remove(handle, true).is_some() {
            Ok(())
        } else {
            Err(PhysicsError::JointError(format!("unknown joint: {joint}")))
        }
    }

    pub(super) fn set_joint_motor_impl(
        &mut self,
        joint: JointId,
        motor: JointMotorDesc,
    ) -> Result<(), PhysicsError> {
        motor.validate()?;
        let motor = motor.canonicalized();
        let handle = ImpulseJointHandle::from_raw_parts(joint.index(), joint.generation());
        let impulse_joint = self
            .impulse_joints
            .get_mut(handle, true)
            .ok_or_else(|| PhysicsError::JointError(format!("unknown joint: {joint}")))?;
        let axis = if impulse_joint.data.locked_axes == JointAxesMask::LOCKED_REVOLUTE_AXES {
            JointAxis::AngX
        } else if impulse_joint.data.locked_axes == JointAxesMask::LOCKED_PRISMATIC_AXES {
            JointAxis::LinX
        } else {
            return Err(PhysicsError::JointError(format!(
                "joint {joint} does not support motors (only revolute and prismatic joints are motorized)"
            )));
        };
        impulse_joint.data.set_motor(
            axis,
            motor.target_pos,
            motor.target_vel,
            motor.stiffness,
            motor.damping,
        );
        impulse_joint
            .data
            .set_motor_max_force(axis, motor.max_force);
        Ok(())
    }

    pub(super) fn joint_count_impl(&self) -> usize {
        self.impulse_joints.len()
    }
}
