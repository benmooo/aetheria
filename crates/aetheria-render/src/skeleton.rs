//! Deterministic 2D skeletal hierarchy, pose evaluation, and analytic two-bone IK.
//!
//! Local transforms are evaluated parent-first in index order using `libm`-backed wrappers from
//! [`aetheria_math`]. [`TwoBoneIk2D`] solves the elbow with the law of cosines, straightens toward
//! unreachable targets, and blends against the current pose by `weight`.

use aetheria_math::{Vec2, acos_f32, atan2_f32, canonicalize_f32, cos_f32, hypot_f32, sin_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Small epsilon for zero-length and coincident geometry checks.
const IK_EPS: f32 = 1e-6;
/// Half turn in radians.
const PI: f32 = core::f32::consts::PI;
/// Full turn in radians.
const TAU: f32 = core::f32::consts::TAU;

/// Validation or evaluation error for [`Skeleton2D`] and [`TwoBoneIk2D`].
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SkeletonError {
    /// Bone field is non-finite or outside its domain: `(bone_index, field_name)`.
    #[error("bone {0} has an invalid value for {1}")]
    InvalidBoneValue(usize, &'static str),
    /// Bone parent index is out of range: `(bone_index, parent_index)`.
    #[error("bone {0} references out-of-range parent {1}")]
    ParentOutOfRange(usize, usize),
    /// Bone participates in a parent cycle.
    #[error("bone {0} participates in a parent cycle")]
    ParentCycle(usize),
    /// IK constraint references an out-of-range bone: `(constraint_index, bone_index)`.
    #[error("IK constraint {0} references out-of-range bone {1}")]
    IkBoneOutOfRange(usize, usize),
    /// IK constraint is invalid: `(constraint_index, reason)`.
    #[error("IK constraint {0} is invalid: {1}")]
    InvalidIkConstraint(usize, &'static str),
    /// Root world transform supplied to evaluation was non-finite.
    #[error("skeleton root transform is not finite")]
    NonFiniteRoot,
}

/// Local transform and metadata for one bone in a [`Skeleton2D`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bone2D {
    /// Human-readable bone name.
    pub name: String,
    /// Parent bone index; `None` attaches to the skeleton root.
    pub parent: Option<usize>,
    /// Local translation relative to the parent origin (or skeleton root for root bones).
    pub translation: Vec2,
    /// Local rotation in radians relative to the parent rotation.
    pub rotation: f32,
    /// Uniform local scale multiplier (`> 0.0`, default `1.0`).
    pub scale: f32,
    /// Bone length in local units (`>= 0.0`).
    pub length: f32,
    /// Optional metadata flag marking participation in IK chains (default `true`).
    pub ik_chain: bool,
}

impl Bone2D {
    /// Creates a bone with unit scale and IK-chain participation enabled.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        parent: Option<usize>,
        translation: Vec2,
        rotation: f32,
        length: f32,
    ) -> Self {
        Self {
            name: name.into(),
            parent,
            translation,
            rotation,
            scale: 1.0,
            length,
            ik_chain: true,
        }
    }

    /// Sets the uniform local scale.
    #[must_use]
    pub const fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Sets whether this bone participates in IK chains.
    #[must_use]
    pub const fn with_ik_chain(mut self, ik_chain: bool) -> Self {
        self.ik_chain = ik_chain;
        self
    }
}

/// Deterministic 2D skeleton hierarchy made of named bones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Skeleton2D {
    /// Skeleton name or identifier.
    pub name: String,
    /// Bones stored in stable index order.
    pub bones: Vec<Bone2D>,
}

impl Skeleton2D {
    /// Creates an empty skeleton with the given name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bones: Vec::new(),
        }
    }

    /// Number of bones in the skeleton.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bones.len()
    }

    /// Returns `true` when the skeleton has no bones.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bones.is_empty()
    }

    /// Returns the bone at `index`, if present.
    #[must_use]
    pub fn bone(&self, index: usize) -> Option<&Bone2D> {
        self.bones.get(index)
    }

    /// Appends a bone, validating its values and requiring its parent to already exist.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] or [`SkeletonError::ParentOutOfRange`].
    pub fn add_bone(&mut self, bone: Bone2D) -> Result<usize, SkeletonError> {
        let index = self.bones.len();
        validate_bone_values(index, &bone)?;
        if let Some(parent) = bone.parent
            && parent >= index
        {
            return Err(SkeletonError::ParentOutOfRange(index, parent));
        }
        self.bones.push(bone);
        Ok(index)
    }

    /// Validates bone values, parent ranges, and acyclicity.
    ///
    /// # Errors
    ///
    /// Returns the first [`SkeletonError`] found in index order.
    pub fn validate(&self) -> Result<(), SkeletonError> {
        let n = self.bones.len();
        for (i, bone) in self.bones.iter().enumerate() {
            validate_bone_values(i, bone)?;
            if let Some(parent) = bone.parent
                && parent >= n
            {
                return Err(SkeletonError::ParentOutOfRange(i, parent));
            }
        }
        let mut state = vec![0_u8; n];
        for start in 0..n {
            let mut cur = Some(start);
            let mut path = Vec::new();
            while let Some(idx) = cur {
                match state[idx] {
                    2 => break,
                    1 => return Err(SkeletonError::ParentCycle(idx)),
                    _ => {}
                }
                state[idx] = 1;
                path.push(idx);
                cur = self.bones[idx].parent;
            }
            for idx in path {
                state[idx] = 2;
            }
        }
        Ok(())
    }

    /// Evaluates the skeleton through [`evaluate_skeleton_2d`].
    ///
    /// # Errors
    ///
    /// Propagates skeleton and IK constraint validation errors.
    pub fn evaluate(
        &self,
        ik_constraints: &[TwoBoneIk2D],
        root_world: Vec2,
        root_rotation: f32,
    ) -> Result<SkeletonPose, SkeletonError> {
        evaluate_skeleton_2d(self, ik_constraints, root_world, root_rotation)
    }
}

/// Analytic two-bone IK constraint targeting the tip of `mid_bone`.
///
/// `mid_bone` must be a direct child of `root_bone`. The upper length is the world-scaled distance
/// between root and mid origins (`|mid_bone.translation| * root_world_scale`, equal to
/// `root_bone.length` for the canonical `(length, 0)` rig); the lower length is
/// `mid_bone.length * mid_world_scale`. The elbow bends toward the side of `pole`; collinear or
/// zero poles choose the positive bend side deterministically.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TwoBoneIk2D {
    /// Upper/root bone index (shoulder or hip).
    pub root_bone: usize,
    /// Lower/mid bone index (elbow or knee); must be a direct child of `root_bone`.
    pub mid_bone: usize,
    /// World-space target for the tip of `mid_bone`.
    pub target: Vec2,
    /// World-space pole/bend direction selecting the elbow side.
    pub pole: Vec2,
    /// Blend weight in `[0.0, 1.0]`: `0.0` preserves the pose, `1.0` applies full IK.
    pub weight: f32,
    /// Optional maximum reach clamp (`> 0.0`).
    pub max_reach: Option<f32>,
}

impl TwoBoneIk2D {
    /// Creates a full-weight constraint with no reach clamp.
    #[must_use]
    pub const fn new(root_bone: usize, mid_bone: usize, target: Vec2, pole: Vec2) -> Self {
        Self {
            root_bone,
            mid_bone,
            target,
            pole,
            weight: 1.0,
            max_reach: None,
        }
    }

    /// Sets the blend weight.
    #[must_use]
    pub const fn with_weight(mut self, weight: f32) -> Self {
        self.weight = weight;
        self
    }

    /// Sets the optional maximum reach clamp.
    #[must_use]
    pub const fn with_max_reach(mut self, max_reach: f32) -> Self {
        self.max_reach = Some(max_reach);
        self
    }

    /// Validates this constraint against `skeleton`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::IkBoneOutOfRange`] or [`SkeletonError::InvalidIkConstraint`].
    pub fn validate(&self, skeleton: &Skeleton2D, constraint: usize) -> Result<(), SkeletonError> {
        let bones = &skeleton.bones;
        if self.root_bone >= bones.len() {
            return Err(SkeletonError::IkBoneOutOfRange(constraint, self.root_bone));
        }
        if self.mid_bone >= bones.len() {
            return Err(SkeletonError::IkBoneOutOfRange(constraint, self.mid_bone));
        }
        let invalid = |reason| Err(SkeletonError::InvalidIkConstraint(constraint, reason));
        if self.root_bone == self.mid_bone {
            return invalid("root and mid bones must be distinct");
        }
        if bones[self.mid_bone].parent != Some(self.root_bone) {
            return invalid("mid bone must be a direct child of root bone");
        }
        if !self.target.is_finite() {
            return invalid("target must be finite");
        }
        if !self.pole.is_finite() {
            return invalid("pole must be finite");
        }
        if !self.weight.is_finite() || !(0.0..=1.0).contains(&self.weight) {
            return invalid("weight must be within 0..=1");
        }
        if let Some(max_reach) = self.max_reach
            && (!max_reach.is_finite() || max_reach <= 0.0)
        {
            return invalid("max_reach must be positive and finite");
        }
        Ok(())
    }
}

/// Evaluated world-space data for one bone, indexed in sorted bone order.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EvaluatedBone {
    /// Bone index in the source [`Skeleton2D`].
    pub index: usize,
    /// Parent bone index, if any.
    pub parent: Option<usize>,
    /// World-space bone origin.
    pub world_position: Vec2,
    /// World rotation in radians, canonicalized to `(-PI, PI]`.
    pub world_rotation: f32,
    /// Accumulated uniform world scale.
    pub world_scale: f32,
    /// World-space tip at `world_position + dir(world_rotation) * length * world_scale`.
    pub tip_position: Vec2,
    /// Row-major 2x3 skinning matrix `[m00, m01, tx, m10, m11, ty]`.
    pub skinning_matrix: [f32; 6],
}

/// Deterministic evaluated pose of a [`Skeleton2D`], one [`EvaluatedBone`] per source bone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkeletonPose {
    /// Evaluated bones in ascending source bone index order.
    pub bones: Vec<EvaluatedBone>,
}

impl SkeletonPose {
    /// Returns the evaluated bone at `index`, if present.
    #[must_use]
    pub fn bone(&self, index: usize) -> Option<&EvaluatedBone> {
        self.bones.get(index)
    }
}

/// Evaluates a 2D skeleton hierarchy from `root_world`/`root_rotation`, then applies
/// `ik_constraints` in slice order against the current world pose.
///
/// # Errors
///
/// Returns a [`SkeletonError`] for a non-finite root, invalid skeleton, or invalid constraint.
pub fn evaluate_skeleton_2d(
    skeleton: &Skeleton2D,
    ik_constraints: &[TwoBoneIk2D],
    root_world: Vec2,
    root_rotation: f32,
) -> Result<SkeletonPose, SkeletonError> {
    if !root_world.is_finite() || !root_rotation.is_finite() {
        return Err(SkeletonError::NonFiniteRoot);
    }
    skeleton.validate()?;
    for (i, constraint) in ik_constraints.iter().enumerate() {
        constraint.validate(skeleton, i)?;
    }
    let root_world = root_world.canonicalized();
    let root_rotation = wrap_angle(root_rotation);
    let order = evaluation_order(&skeleton.bones);
    let mut local_rotations: Vec<f32> = skeleton
        .bones
        .iter()
        .map(|bone| canonicalize_f32(bone.rotation))
        .collect();
    let mut world = compute_world(
        skeleton,
        &order,
        &local_rotations,
        root_world,
        root_rotation,
    );
    for constraint in ik_constraints {
        apply_ik(
            skeleton,
            constraint,
            &mut local_rotations,
            &mut world,
            &order,
            root_world,
            root_rotation,
        );
    }
    Ok(build_pose(skeleton, &world))
}

fn validate_bone_values(index: usize, bone: &Bone2D) -> Result<(), SkeletonError> {
    if !bone.translation.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(index, "translation"));
    }
    if !bone.rotation.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(index, "rotation"));
    }
    if !bone.scale.is_finite() || bone.scale <= 0.0 {
        return Err(SkeletonError::InvalidBoneValue(index, "scale"));
    }
    if !bone.length.is_finite() || bone.length < 0.0 {
        return Err(SkeletonError::InvalidBoneValue(index, "length"));
    }
    Ok(())
}

fn evaluation_order(bones: &[Bone2D]) -> Vec<usize> {
    let n = bones.len();
    let mut order = Vec::with_capacity(n);
    let mut done = vec![false; n];
    while order.len() < n {
        let before = order.len();
        for (i, bone) in bones.iter().enumerate() {
            if !done[i] && bone.parent.is_none_or(|parent| done[parent]) {
                done[i] = true;
                order.push(i);
            }
        }
        if order.len() == before {
            break;
        }
    }
    order
}

#[derive(Copy, Clone, Debug)]
struct WorldTransform {
    position: Vec2,
    rotation: f32,
    scale: f32,
}

fn compute_world(
    skeleton: &Skeleton2D,
    order: &[usize],
    local_rotations: &[f32],
    root_world: Vec2,
    root_rotation: f32,
) -> Vec<WorldTransform> {
    let init = WorldTransform {
        position: Vec2::ZERO,
        rotation: 0.0,
        scale: 1.0,
    };
    let mut world = vec![init; skeleton.bones.len()];
    for &index in order {
        let bone = &skeleton.bones[index];
        let (parent_position, parent_rotation, parent_scale) = match bone.parent {
            Some(parent) => (
                world[parent].position,
                world[parent].rotation,
                world[parent].scale,
            ),
            None => (root_world, root_rotation, 1.0),
        };
        let offset = rotate_vec(bone.translation, parent_rotation) * parent_scale;
        world[index] = WorldTransform {
            position: (parent_position + offset).canonicalized(),
            rotation: wrap_angle(parent_rotation + local_rotations[index]),
            scale: canonicalize_f32(parent_scale * bone.scale),
        };
    }
    world
}

#[allow(clippy::too_many_arguments)]
fn apply_ik(
    skeleton: &Skeleton2D,
    constraint: &TwoBoneIk2D,
    local_rotations: &mut [f32],
    world: &mut [WorldTransform],
    order: &[usize],
    root_world: Vec2,
    root_rotation: f32,
) {
    let root_index = constraint.root_bone;
    let mid_index = constraint.mid_bone;
    let weight = canonicalize_f32(constraint.weight);
    if weight <= 0.0 {
        return;
    }
    let root_tf = world[root_index];
    let mid_tf = world[mid_index];
    let offset = skeleton.bones[mid_index].translation;
    let l1 = canonicalize_f32(hypot_f32(offset.x, offset.y) * root_tf.scale);
    let l2 = canonicalize_f32(skeleton.bones[mid_index].length * mid_tf.scale);
    if l1 + l2 <= IK_EPS {
        return;
    }
    let offset_angle = if l1 > 0.0 {
        atan2_f32(offset.y, offset.x)
    } else {
        0.0
    };
    let to_target = constraint.target - root_tf.position;
    let raw_distance = hypot_f32(to_target.x, to_target.y);
    let direction = if raw_distance > IK_EPS {
        Vec2::new(to_target.x / raw_distance, to_target.y / raw_distance).canonicalized()
    } else {
        constraint
            .pole
            .try_normalize()
            .or_else(|| Vec2::from_angle(root_tf.rotation + offset_angle).try_normalize())
            .unwrap_or(Vec2::X)
            .canonicalized()
    };
    let min_reach = canonicalize_f32((l1 - l2).abs());
    let max_reach = canonicalize_f32(l1 + l2);
    let reach_limit = match constraint.max_reach {
        Some(limit) => canonicalize_f32(max_reach.min(limit)),
        None => max_reach,
    }
    .max(min_reach);
    let distance = raw_distance.clamp(min_reach, reach_limit);
    let phi = atan2_f32(direction.y, direction.x);
    let alpha = if l1 <= IK_EPS || distance <= IK_EPS {
        0.0
    } else {
        let cos_alpha =
            ((distance * distance + l1 * l1 - l2 * l2) / (2.0 * distance * l1)).clamp(-1.0, 1.0);
        acos_f32(canonicalize_f32(cos_alpha))
    };
    let bend = if l1 <= IK_EPS || l2 <= IK_EPS {
        0.0
    } else {
        let cos_beta =
            ((l1 * l1 + l2 * l2 - distance * distance) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
        canonicalize_f32(PI - acos_f32(canonicalize_f32(cos_beta)))
    };
    let side = if direction.cross(constraint.pole) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let elbow_angle = phi + side * alpha;
    let root_desired = elbow_angle - offset_angle;
    let mid_desired = elbow_angle - side * bend;
    let parent_rotation = match skeleton.bones[root_index].parent {
        Some(parent) => world[parent].rotation,
        None => root_rotation,
    };
    let new_root = blend_angle(root_tf.rotation, root_desired, weight);
    let new_mid = blend_angle(mid_tf.rotation, mid_desired, weight);
    local_rotations[root_index] = wrap_angle(new_root - parent_rotation);
    local_rotations[mid_index] = wrap_angle(new_mid - new_root);
    world.copy_from_slice(&compute_world(
        skeleton,
        order,
        local_rotations,
        root_world,
        root_rotation,
    ));
}

fn build_pose(skeleton: &Skeleton2D, world: &[WorldTransform]) -> SkeletonPose {
    let bones = skeleton
        .bones
        .iter()
        .zip(world.iter())
        .enumerate()
        .map(|(index, (bone, tf))| {
            let c = cos_f32(tf.rotation);
            let s = sin_f32(tf.rotation);
            let tip = (tf.position + Vec2::new(c, s) * (bone.length * tf.scale)).canonicalized();
            EvaluatedBone {
                index,
                parent: bone.parent,
                world_position: tf.position,
                world_rotation: tf.rotation,
                world_scale: tf.scale,
                tip_position: tip,
                skinning_matrix: [
                    canonicalize_f32(tf.scale * c),
                    canonicalize_f32(-tf.scale * s),
                    canonicalize_f32(tf.position.x),
                    canonicalize_f32(tf.scale * s),
                    canonicalize_f32(tf.scale * c),
                    canonicalize_f32(tf.position.y),
                ],
            }
        })
        .collect();
    SkeletonPose { bones }
}

fn rotate_vec(v: Vec2, angle: f32) -> Vec2 {
    let c = cos_f32(angle);
    let s = sin_f32(angle);
    Vec2::new(
        canonicalize_f32(v.x * c - v.y * s),
        canonicalize_f32(v.x * s + v.y * c),
    )
}

fn wrap_angle(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let mut wrapped = angle % TAU;
    if wrapped > PI {
        wrapped -= TAU;
    } else if wrapped <= -PI {
        wrapped += TAU;
    }
    canonicalize_f32(wrapped)
}

fn blend_angle(current: f32, desired: f32, weight: f32) -> f32 {
    if weight >= 1.0 {
        wrap_angle(desired)
    } else {
        wrap_angle(current + weight * wrap_angle(desired - current))
    }
}
