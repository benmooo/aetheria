//! Deterministic 2D skeletal pose blending and masked blend trees.
//!
//! All operations are pure and deterministic: container iteration is index-ordered (`Vec`/`BTreeSet`),
//! floating-point outputs are canonicalized (no negative zero), and rotation interpolation follows
//! the shortest arc with deltas wrapped into `(-PI, PI]`.

use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::skeleton::{
    EvaluatedBone, Skeleton2D, SkeletonError, SkeletonPose, TwoBoneIk2D, evaluate_skeleton_2d,
};
use crate::skeleton_clip::{
    SkeletonClip2D, lerp_angle_shortest, lerp_scalar, lerp_vec2, wrap_angle,
};

fn canonical_bone(bone: &EvaluatedBone) -> EvaluatedBone {
    EvaluatedBone {
        index: bone.index,
        parent: bone.parent,
        world_position: bone.world_position.canonicalized(),
        world_rotation: wrap_angle(bone.world_rotation),
        world_scale: canonicalize_f32(bone.world_scale),
        tip_position: bone.tip_position.canonicalized(),
        skinning_matrix: bone.skinning_matrix.map(canonicalize_f32),
    }
}

fn validate_pose_bone(index: usize, bone: &EvaluatedBone) -> Result<(), SkeletonError> {
    if !bone.world_position.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(
            index,
            "pose world position",
        ));
    }
    if !bone.world_rotation.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(
            index,
            "pose world rotation",
        ));
    }
    if !bone.world_scale.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(index, "pose world scale"));
    }
    if !bone.tip_position.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(index, "pose tip position"));
    }
    if !bone.skinning_matrix.iter().all(|value| value.is_finite()) {
        return Err(SkeletonError::InvalidBoneValue(
            index,
            "pose skinning matrix",
        ));
    }
    Ok(())
}

/// Blends two evaluated skeleton poses with shortest-arc rotation interpolation.
///
/// The effective per-bone weight is `clamp(weight, 0, 1) * mask.get(i).unwrap_or(1.0)`, clamped to
/// `[0, 1]`. Positions, scale, tips, and skinning matrices are linearly interpolated. Weights `0`
/// and `1` return canonicalized copies of `base` and `target` respectively.
///
/// # Errors
///
/// Returns [`SkeletonError::InvalidBoneValue`] when bone counts, bone index/parent metadata, pose
/// values, `weight`, or any provided mask value are invalid/non-finite.
pub fn blend_skeleton_poses(
    base: &SkeletonPose,
    target: &SkeletonPose,
    weight: f32,
    bone_mask: Option<&[f32]>,
) -> Result<SkeletonPose, SkeletonError> {
    if !weight.is_finite() {
        return Err(SkeletonError::InvalidBoneValue(0, "blend weight"));
    }
    let weight = canonicalize_f32(weight.clamp(0.0, 1.0));
    if base.bones.len() != target.bones.len() {
        return Err(SkeletonError::InvalidBoneValue(
            target.bones.len(),
            "pose bone count mismatch",
        ));
    }
    if let Some(mask) = bone_mask {
        for (index, value) in mask.iter().enumerate() {
            if !value.is_finite() {
                return Err(SkeletonError::InvalidBoneValue(index, "bone mask"));
            }
        }
    }
    let mut bones = Vec::with_capacity(base.bones.len());
    for (index, (a, b)) in base.bones.iter().zip(target.bones.iter()).enumerate() {
        validate_pose_bone(index, a)?;
        validate_pose_bone(index, b)?;
        if a.index != b.index || a.parent != b.parent {
            return Err(SkeletonError::InvalidBoneValue(
                index,
                "pose bone metadata mismatch",
            ));
        }
        let mask = bone_mask
            .and_then(|values| values.get(index).copied())
            .unwrap_or(1.0);
        let effective = canonicalize_f32((weight * mask).clamp(0.0, 1.0));
        let blended = if effective <= 0.0 {
            canonical_bone(a)
        } else if effective >= 1.0 {
            canonical_bone(b)
        } else {
            EvaluatedBone {
                index: a.index,
                parent: a.parent,
                world_position: lerp_vec2(a.world_position, b.world_position, effective),
                world_rotation: lerp_angle_shortest(a.world_rotation, b.world_rotation, effective),
                world_scale: lerp_scalar(a.world_scale, b.world_scale, effective),
                tip_position: lerp_vec2(a.tip_position, b.tip_position, effective),
                skinning_matrix: core::array::from_fn(|k| {
                    lerp_scalar(a.skinning_matrix[k], b.skinning_matrix[k], effective)
                }),
            }
        };
        bones.push(blended);
    }
    Ok(SkeletonPose { bones })
}

fn validate_weight(index: usize, weight: f32) -> Result<(), SkeletonError> {
    if !weight.is_finite() || weight < 0.0 {
        return Err(SkeletonError::InvalidBoneValue(index, "blend weight"));
    }
    Ok(())
}

fn validate_mask(mask: &[f32]) -> Result<(), SkeletonError> {
    for (index, value) in mask.iter().enumerate() {
        if !value.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(index, "bone mask"));
        }
    }
    Ok(())
}

/// One weighted animation node inside a [`SkeletonBlendTree`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkeletonBlendEntry {
    clip: SkeletonClip2D,
    time: f32,
    weight: f32,
    bone_mask: Option<Vec<f32>>,
}

impl SkeletonBlendEntry {
    /// Creates a validated blend entry.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an invalid clip, weight, time, or mask.
    pub fn new(
        clip: SkeletonClip2D,
        time: f32,
        weight: f32,
        bone_mask: Option<Vec<f32>>,
    ) -> Result<Self, SkeletonError> {
        clip.validate()?;
        if !time.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(0, "entry time"));
        }
        validate_weight(0, weight)?;
        if let Some(mask) = &bone_mask {
            validate_mask(mask)?;
        }
        Ok(Self {
            clip,
            time,
            weight,
            bone_mask,
        })
    }

    /// Returns the clip sampled by this entry.
    #[must_use]
    pub fn clip(&self) -> &SkeletonClip2D {
        &self.clip
    }

    /// Returns the local clip time offset in seconds.
    #[must_use]
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Returns the raw (unnormalized) entry weight.
    #[must_use]
    pub fn weight(&self) -> f32 {
        self.weight
    }

    /// Returns the optional per-bone weight mask.
    #[must_use]
    pub fn bone_mask(&self) -> Option<&[f32]> {
        self.bone_mask.as_deref()
    }
}

/// Weighted collection of clips blended per bone with masks and shortest-arc rotation averaging.
///
/// Weights are normalized internally during evaluation relative to the total; each entry's
/// per-bone effective weight is `(entry_weight / total) * mask.get(i).unwrap_or(1.0)` clamped to
/// `[0, 1]`. The blended local `Skeleton2D` can be passed directly to [`evaluate_skeleton_2d`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkeletonBlendTree {
    entries: Vec<SkeletonBlendEntry>,
}

impl SkeletonBlendTree {
    /// Creates an empty blend tree.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Number of animation entries in the tree.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the tree has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns all entries in insertion order.
    #[must_use]
    pub fn entries(&self) -> &[SkeletonBlendEntry] {
        &self.entries
    }

    /// Returns the entry at `index`, if present.
    #[must_use]
    pub fn entry(&self, index: usize) -> Option<&SkeletonBlendEntry> {
        self.entries.get(index)
    }

    /// Adds a clip with a starting local time `0.0`, weight, and optional mask.
    ///
    /// Returns the new entry index.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an invalid clip, weight, or mask.
    pub fn add(
        &mut self,
        clip: SkeletonClip2D,
        weight: f32,
        bone_mask: Option<Vec<f32>>,
    ) -> Result<usize, SkeletonError> {
        clip.validate()?;
        let index = self.entries.len();
        validate_weight(index, weight)?;
        if let Some(mask) = &bone_mask {
            validate_mask(mask)?;
        }
        self.entries.push(SkeletonBlendEntry {
            clip,
            time: 0.0,
            weight,
            bone_mask,
        });
        Ok(index)
    }

    /// Removes and returns the entry at `index`, if present.
    pub fn remove(&mut self, index: usize) -> Option<SkeletonBlendEntry> {
        if index < self.entries.len() {
            Some(self.entries.remove(index))
        } else {
            None
        }
    }

    fn check_index(&self, index: usize) -> Result<(), SkeletonError> {
        if index >= self.entries.len() {
            return Err(SkeletonError::InvalidBoneValue(
                index,
                "blend entry index out of range",
            ));
        }
        Ok(())
    }

    /// Replaces the weight of entry `index`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an out-of-range index or invalid weight.
    pub fn set_weight(&mut self, index: usize, weight: f32) -> Result<(), SkeletonError> {
        self.check_index(index)?;
        validate_weight(index, weight)?;
        self.entries[index].weight = weight;
        Ok(())
    }

    /// Replaces the local clip time offset of entry `index`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an out-of-range index or non-finite time.
    pub fn set_time(&mut self, index: usize, time: f32) -> Result<(), SkeletonError> {
        self.check_index(index)?;
        if !time.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(index, "entry time"));
        }
        self.entries[index].time = time;
        Ok(())
    }

    /// Replaces the per-bone weight mask of entry `index`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an out-of-range index or non-finite mask.
    pub fn set_bone_mask(
        &mut self,
        index: usize,
        bone_mask: Option<Vec<f32>>,
    ) -> Result<(), SkeletonError> {
        self.check_index(index)?;
        if let Some(mask) = &bone_mask {
            validate_mask(mask)?;
        }
        self.entries[index].bone_mask = bone_mask;
        Ok(())
    }

    /// Replaces the clip of entry `index`, preserving its time, weight, and mask.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for an out-of-range index or invalid clip.
    pub fn set_clip(&mut self, index: usize, clip: SkeletonClip2D) -> Result<(), SkeletonError> {
        self.check_index(index)?;
        clip.validate()?;
        self.entries[index].clip = clip;
        Ok(())
    }

    /// Normalizes entry weights so they sum to `1.0`.
    ///
    /// If all weights sum to zero (or overflow), entries receive equal weights `1 / len`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] if any stored weight is invalid.
    pub fn normalize(&mut self) -> Result<(), SkeletonError> {
        for (index, entry) in self.entries.iter().enumerate() {
            validate_weight(index, entry.weight)?;
        }
        if self.entries.is_empty() {
            return Ok(());
        }
        let total = canonicalize_f32(self.entries.iter().map(|entry| entry.weight).sum());
        if total > 0.0 && total.is_finite() {
            for entry in &mut self.entries {
                entry.weight = canonicalize_f32(entry.weight / total);
            }
        } else {
            let equal = canonicalize_f32(1.0 / self.entries.len() as f32);
            for entry in &mut self.entries {
                entry.weight = equal;
            }
        }
        Ok(())
    }

    /// Sets all weights to zero except `from` and `to`, which receive `1 - alpha` and `alpha`.
    ///
    /// `alpha` is clamped to `[0, 1]`. A degenerate `from == to` gives that entry weight `1.0`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for out-of-range indices or non-finite `alpha`.
    pub fn crossfade(&mut self, from: usize, to: usize, alpha: f32) -> Result<(), SkeletonError> {
        self.check_index(from)?;
        self.check_index(to)?;
        if !alpha.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(to, "crossfade alpha"));
        }
        let a = canonicalize_f32(alpha.clamp(0.0, 1.0));
        for entry in &mut self.entries {
            entry.weight = 0.0;
        }
        if from == to {
            self.entries[from].weight = 1.0;
        } else {
            self.entries[from].weight = canonicalize_f32(1.0 - a);
            self.entries[to].weight = a;
        }
        Ok(())
    }

    /// Advances every entry's stored local time by `delta_time` seconds.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for non-finite input or overflowed time.
    pub fn advance(&mut self, delta_time: f32) -> Result<(), SkeletonError> {
        if !delta_time.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(0, "delta time"));
        }
        for entry in &mut self.entries {
            let time = canonicalize_f32(entry.time + delta_time);
            if !time.is_finite() {
                return Err(SkeletonError::InvalidBoneValue(0, "entry time"));
            }
            entry.time = time;
        }
        Ok(())
    }

    /// Evaluates the blended local skeleton with `time` added to each entry's stored local time.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError`] for invalid base skeletons, clips, entry times, weights, masks, or
    /// out-of-range clip track bones.
    pub fn evaluate(&self, base: &Skeleton2D, time: f32) -> Result<Skeleton2D, SkeletonError> {
        base.validate()?;
        if !time.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(0, "sample time"));
        }
        let mut total: f32 = 0.0;
        for (index, entry) in self.entries.iter().enumerate() {
            entry.clip.validate()?;
            validate_weight(index, entry.weight)?;
            if !entry.time.is_finite() {
                return Err(SkeletonError::InvalidBoneValue(index, "entry time"));
            }
            if let Some(mask) = &entry.bone_mask {
                validate_mask(mask)?;
            }
            for track in &entry.clip.tracks {
                if track.bone >= base.bones.len() {
                    return Err(SkeletonError::InvalidBoneValue(
                        track.bone,
                        "clip bone index out of range",
                    ));
                }
            }
            total += entry.weight;
        }
        if self.entries.is_empty() || total <= 0.0 {
            return Ok(base.clone());
        }
        if !total.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(0, "blend weight sum"));
        }
        let bone_count = base.bones.len();
        let mut coverage = vec![0.0_f32; bone_count];
        let mut translation_sum = vec![Vec2::ZERO; bone_count];
        let mut scale_sum = vec![0.0_f32; bone_count];
        let mut rotation_acc = vec![0.0_f32; bone_count];
        for (entry_index, entry) in self.entries.iter().enumerate() {
            if entry.weight <= 0.0 {
                continue;
            }
            let sample_time = entry.time + time;
            if !sample_time.is_finite() {
                return Err(SkeletonError::InvalidBoneValue(entry_index, "entry time"));
            }
            let sampled = entry.clip.apply_at_time(base, sample_time)?;
            let normalized = canonicalize_f32(entry.weight / total);
            for bone in 0..bone_count {
                let mask = entry
                    .bone_mask
                    .as_deref()
                    .and_then(|values| values.get(bone).copied())
                    .unwrap_or(1.0);
                let effective = canonicalize_f32((normalized * mask).clamp(0.0, 1.0));
                if effective <= 0.0 {
                    continue;
                }
                let sampled_bone = &sampled.bones[bone];
                let previous_coverage = coverage[bone];
                let new_coverage = canonicalize_f32(previous_coverage + effective);
                if previous_coverage <= 0.0 {
                    rotation_acc[bone] = wrap_angle(sampled_bone.rotation);
                } else {
                    let fraction = canonicalize_f32(effective / new_coverage);
                    rotation_acc[bone] =
                        lerp_angle_shortest(rotation_acc[bone], sampled_bone.rotation, fraction);
                }
                coverage[bone] = new_coverage;
                translation_sum[bone] = Vec2::new(
                    translation_sum[bone].x + sampled_bone.translation.x * effective,
                    translation_sum[bone].y + sampled_bone.translation.y * effective,
                )
                .canonicalized();
                scale_sum[bone] =
                    canonicalize_f32(scale_sum[bone] + sampled_bone.scale * effective);
            }
        }
        let mut out = base.clone();
        for bone in 0..bone_count {
            let cov = coverage[bone];
            if cov <= 0.0 {
                continue;
            }
            let inverse = canonicalize_f32(1.0 / cov);
            let target_translation = Vec2::new(
                translation_sum[bone].x * inverse,
                translation_sum[bone].y * inverse,
            )
            .canonicalized();
            let target_scale = canonicalize_f32(scale_sum[bone] * inverse);
            let t = canonicalize_f32(cov.clamp(0.0, 1.0));
            let base_bone = &base.bones[bone];
            let local = &mut out.bones[bone];
            local.translation = lerp_vec2(base_bone.translation, target_translation, t);
            local.rotation = lerp_angle_shortest(base_bone.rotation, rotation_acc[bone], t);
            local.scale = lerp_scalar(base_bone.scale, target_scale, t);
        }
        Ok(out)
    }

    /// Evaluates the blended skeleton at `delta_time` added to each entry's stored local time.
    ///
    /// # Errors
    ///
    /// Propagates [`SkeletonError`] from [`Self::evaluate`].
    pub fn sample(&self, base: &Skeleton2D, delta_time: f32) -> Result<Skeleton2D, SkeletonError> {
        self.evaluate(base, delta_time)
    }

    /// Evaluates the blended skeleton and then applies IK/root transforms via [`evaluate_skeleton_2d`].
    ///
    /// # Errors
    ///
    /// Propagates [`SkeletonError`] from [`Self::sample`] and [`evaluate_skeleton_2d`].
    pub fn sample_pose(
        &self,
        base: &Skeleton2D,
        ik_constraints: &[TwoBoneIk2D],
        root_world: Vec2,
        root_rotation: f32,
        delta_time: f32,
    ) -> Result<SkeletonPose, SkeletonError> {
        let blended = self.sample(base, delta_time)?;
        evaluate_skeleton_2d(&blended, ik_constraints, root_world, root_rotation)
    }
}
