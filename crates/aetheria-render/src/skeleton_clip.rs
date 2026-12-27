//! Deterministic 2D skeletal keyframe clips and shortest-arc angle interpolation.
//!
//! Sampling is pure, index-ordered, and canonicalizes all floats (no negative zero).

use std::collections::BTreeSet;

use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::skeleton::{Bone2D, Skeleton2D, SkeletonError};

/// Half turn in radians.
const PI: f32 = core::f32::consts::PI;
/// Full turn in radians.
const TAU: f32 = core::f32::consts::TAU;

/// Wraps `angle` deterministically into `(-PI, PI]`.
#[must_use]
pub fn wrap_angle(angle: f32) -> f32 {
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

/// Interpolates rotation angles along the shortest arc.
///
/// `t` is clamped to `[0, 1]`. Crossing the `±PI` seam travels through `PI`/`-PI` instead of
/// taking the long way around; `wrap_angle` normalizes the result into `(-PI, PI]`.
#[must_use]
pub fn lerp_angle_shortest(from: f32, to: f32, t: f32) -> f32 {
    if !from.is_finite() || !to.is_finite() || !t.is_finite() {
        return 0.0;
    }
    let a = wrap_angle(from);
    let b = wrap_angle(to);
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let delta = wrap_angle(b - a);
    wrap_angle(a + delta * t)
}

pub(crate) fn lerp_scalar(a: f32, b: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return canonicalize_f32(a);
    }
    if t >= 1.0 {
        return canonicalize_f32(b);
    }
    canonicalize_f32(a + (b - a) * t)
}

pub(crate) fn lerp_vec2(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    if t <= 0.0 {
        return a.canonicalized();
    }
    if t >= 1.0 {
        return b.canonicalized();
    }
    Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t).canonicalized()
}

/// Keyframe for one bone local transform inside a [`SkeletonClip2D`] track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoneKeyframe2D {
    /// Keyframe time in seconds from clip start (`>= 0.0`, strictly increasing per track).
    pub time: f32,
    /// Optional local translation override; `None` inherits the base bone translation.
    pub translation: Option<Vec2>,
    /// Local rotation in radians (finite).
    pub rotation: f32,
    /// Local uniform scale (`> 0.0`, finite).
    pub scale: f32,
}

impl BoneKeyframe2D {
    /// Creates a keyframe with the given time, optional translation, rotation, and scale.
    #[must_use]
    pub const fn new(time: f32, translation: Option<Vec2>, rotation: f32, scale: f32) -> Self {
        Self {
            time,
            translation,
            rotation,
            scale,
        }
    }
}

/// Keyframed local transform track for a single bone index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoneTrack2D {
    /// Target bone index in the base [`Skeleton2D`].
    pub bone: usize,
    /// Non-empty keyframes sorted by strictly increasing time.
    pub keyframes: Vec<BoneKeyframe2D>,
}

impl BoneTrack2D {
    /// Creates a track for `bone` from `keyframes`.
    #[must_use]
    pub fn new(bone: usize, keyframes: Vec<BoneKeyframe2D>) -> Self {
        Self { bone, keyframes }
    }
}

/// Deterministic keyframed bone-local animation clip.
///
/// Sampling returns a cloned [`Skeleton2D`] with animated local transforms applied while preserving
/// hierarchy, names, parents, lengths, and IK-chain flags from the base skeleton. Bones without a
/// track are left unchanged; keyframes with `translation: None` inherit the base bone translation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkeletonClip2D {
    /// Clip name or identifier.
    pub name: String,
    /// Clip duration in seconds (`> 0.0`, finite).
    pub duration: f32,
    /// When true, sample times wrap into `[0, duration)`; otherwise they clamp to `[0, duration]`.
    pub looping: bool,
    /// Bone tracks; each bone index may appear at most once.
    pub tracks: Vec<BoneTrack2D>,
}

impl SkeletonClip2D {
    /// Creates an empty clip with the given name, duration, and looping flag.
    #[must_use]
    pub fn new(name: impl Into<String>, duration: f32, looping: bool) -> Self {
        Self {
            name: name.into(),
            duration,
            looping,
            tracks: Vec::new(),
        }
    }

    /// Appends a bone track without validating; validation happens in [`Self::validate`] and sampling.
    pub fn add_track(&mut self, bone: usize, keyframes: Vec<BoneKeyframe2D>) -> &mut Self {
        self.tracks.push(BoneTrack2D::new(bone, keyframes));
        self
    }

    /// Builder form of [`Self::add_track`].
    #[must_use]
    pub fn with_track(mut self, bone: usize, keyframes: Vec<BoneKeyframe2D>) -> Self {
        self.add_track(bone, keyframes);
        self
    }

    /// Validates duration, track uniqueness, and keyframe finiteness/ordering/domains.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError::InvalidBoneValue`] for invalid duration, empty/duplicate tracks,
    /// or invalid keyframe time, translation, rotation, or scale.
    pub fn validate(&self) -> Result<(), SkeletonError> {
        if !self.duration.is_finite() || self.duration <= 0.0 {
            return Err(SkeletonError::InvalidBoneValue(0, "clip duration"));
        }
        let mut seen = BTreeSet::new();
        for track in &self.tracks {
            if !seen.insert(track.bone) {
                return Err(SkeletonError::InvalidBoneValue(
                    track.bone,
                    "duplicate clip track",
                ));
            }
            if track.keyframes.is_empty() {
                return Err(SkeletonError::InvalidBoneValue(
                    track.bone,
                    "empty clip track",
                ));
            }
            let mut previous: Option<f32> = None;
            for keyframe in &track.keyframes {
                if !keyframe.time.is_finite() || keyframe.time < 0.0 {
                    return Err(SkeletonError::InvalidBoneValue(track.bone, "keyframe time"));
                }
                if previous.is_some_and(|p| keyframe.time <= p) {
                    return Err(SkeletonError::InvalidBoneValue(
                        track.bone,
                        "keyframe order",
                    ));
                }
                if let Some(translation) = keyframe.translation
                    && !translation.is_finite()
                {
                    return Err(SkeletonError::InvalidBoneValue(
                        track.bone,
                        "keyframe translation",
                    ));
                }
                if !keyframe.rotation.is_finite() {
                    return Err(SkeletonError::InvalidBoneValue(
                        track.bone,
                        "keyframe rotation",
                    ));
                }
                if !keyframe.scale.is_finite() || keyframe.scale <= 0.0 {
                    return Err(SkeletonError::InvalidBoneValue(
                        track.bone,
                        "keyframe scale",
                    ));
                }
                previous = Some(keyframe.time);
            }
        }
        Ok(())
    }

    fn resolve_time(&self, time: f32) -> Result<f32, SkeletonError> {
        if !time.is_finite() {
            return Err(SkeletonError::InvalidBoneValue(0, "sample time"));
        }
        let mut t = time;
        if self.looping {
            t %= self.duration;
            if t < 0.0 {
                t += self.duration;
            }
            if t >= self.duration {
                t = 0.0;
            }
        } else {
            t = t.clamp(0.0, self.duration);
        }
        Ok(canonicalize_f32(t))
    }

    fn sample_track(&self, track: &BoneTrack2D, base: &Bone2D, time: f32) -> (Vec2, f32, f32) {
        let keyframes = &track.keyframes;
        let resolve = |keyframe: &BoneKeyframe2D| {
            (
                keyframe
                    .translation
                    .unwrap_or(base.translation)
                    .canonicalized(),
                wrap_angle(keyframe.rotation),
                canonicalize_f32(keyframe.scale),
            )
        };
        let first = &keyframes[0];
        if time <= first.time {
            return resolve(first);
        }
        let last = &keyframes[keyframes.len() - 1];
        if time >= last.time {
            return resolve(last);
        }
        let mut index = 0;
        for (i, keyframe) in keyframes.iter().enumerate() {
            if keyframe.time <= time {
                index = i;
            } else {
                break;
            }
        }
        let a = &keyframes[index];
        let b = &keyframes[index + 1];
        let span = b.time - a.time;
        let alpha = canonicalize_f32(((time - a.time) / span).clamp(0.0, 1.0));
        let (ta, ra, sa) = resolve(a);
        let (tb, rb, sb) = resolve(b);
        (
            lerp_vec2(ta, tb, alpha),
            lerp_angle_shortest(ra, rb, alpha),
            lerp_scalar(sa, sb, alpha),
        )
    }

    /// Samples this clip into `out` (which becomes a clone of `base` plus animated local transforms).
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError`] when the clip or base skeleton is invalid, a track references an
    /// out-of-range bone, or `time` is non-finite.
    pub fn sample_into(
        &self,
        base: &Skeleton2D,
        time: f32,
        out: &mut Skeleton2D,
    ) -> Result<(), SkeletonError> {
        self.validate()?;
        base.validate()?;
        let t = self.resolve_time(time)?;
        for track in &self.tracks {
            if track.bone >= base.bones.len() {
                return Err(SkeletonError::InvalidBoneValue(
                    track.bone,
                    "clip bone index out of range",
                ));
            }
        }
        *out = base.clone();
        for track in &self.tracks {
            let (translation, rotation, scale) =
                self.sample_track(track, &base.bones[track.bone], t);
            let bone = &mut out.bones[track.bone];
            bone.translation = translation;
            bone.rotation = rotation;
            bone.scale = scale;
        }
        Ok(())
    }

    /// Returns a copy of `base` with this clip sampled at `time`.
    ///
    /// # Errors
    ///
    /// Returns [`SkeletonError`] when the clip or base skeleton is invalid, a track bone index is
    /// out of range, or `time` is non-finite.
    pub fn apply_at_time(&self, base: &Skeleton2D, time: f32) -> Result<Skeleton2D, SkeletonError> {
        let mut out = base.clone();
        self.sample_into(base, time, &mut out)?;
        Ok(out)
    }
}
