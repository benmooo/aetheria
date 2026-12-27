//! Integration tests for deterministic 2D skeletal clips, pose blending, and blend trees.

use aetheria_math::Vec2;
use aetheria_render::{
    Bone2D, BoneKeyframe2D, BoneTrack2D, EvaluatedBone, Skeleton2D, SkeletonBlendTree,
    SkeletonClip2D, SkeletonError, SkeletonPose, TwoBoneIk2D, blend_skeleton_poses,
    evaluate_skeleton_2d, lerp_angle_shortest, wrap_angle,
};

const EPS: f32 = 1e-4;
const PI: f32 = core::f32::consts::PI;

fn assert_approx(actual: f32, expected: f32, eps: f32) {
    assert!(
        (actual - expected).abs() <= eps,
        "expected {expected}, got {actual}"
    );
}

fn assert_vec_approx(actual: Vec2, expected: Vec2, eps: f32) {
    assert!(
        (actual.x - expected.x).abs() <= eps && (actual.y - expected.y).abs() <= eps,
        "expected {expected:?}, got {actual:?}"
    );
}

fn degrees(value: f32) -> f32 {
    value * PI / 180.0
}

fn rig() -> Skeleton2D {
    let mut skeleton = Skeleton2D::new("hero");
    skeleton
        .add_bone(Bone2D::new("upper", None, Vec2::ZERO, 0.0, 100.0))
        .expect("upper");
    skeleton
        .add_bone(Bone2D::new(
            "lower",
            Some(0),
            Vec2::new(100.0, 0.0),
            0.0,
            80.0,
        ))
        .expect("lower");
    skeleton
        .add_bone(
            Bone2D::new("accessory", Some(0), Vec2::new(50.0, 0.0), 0.0, 20.0).with_ik_chain(false),
        )
        .expect("accessory");
    skeleton
}

fn keyframe(time: f32, translation: Option<Vec2>, rotation: f32, scale: f32) -> BoneKeyframe2D {
    BoneKeyframe2D::new(time, translation, rotation, scale)
}

fn skeleton_bits(skeleton: &Skeleton2D) -> Vec<u32> {
    let mut bits = Vec::new();
    for bone in &skeleton.bones {
        bits.extend([
            bone.translation.x.to_bits(),
            bone.translation.y.to_bits(),
            bone.rotation.to_bits(),
            bone.scale.to_bits(),
            bone.length.to_bits(),
        ]);
        bits.push(u32::from(bone.ik_chain));
    }
    bits
}

fn pose_bits(pose: &SkeletonPose) -> Vec<u32> {
    let mut bits = Vec::new();
    for bone in &pose.bones {
        bits.extend([
            bone.world_position.x.to_bits(),
            bone.world_position.y.to_bits(),
            bone.world_rotation.to_bits(),
            bone.world_scale.to_bits(),
            bone.tip_position.x.to_bits(),
            bone.tip_position.y.to_bits(),
        ]);
        bits.extend(bone.skinning_matrix.map(f32::to_bits));
    }
    bits
}

fn assert_validation_error<T: core::fmt::Debug>(result: Result<T, SkeletonError>) {
    assert!(
        matches!(result, Err(SkeletonError::InvalidBoneValue(_, _))),
        "expected InvalidBoneValue, got {result:?}"
    );
}

fn sample_clip() -> SkeletonClip2D {
    SkeletonClip2D::new("walk", 2.0, false)
        .with_track(
            0,
            vec![
                keyframe(0.5, Some(Vec2::new(10.0, 0.0)), 0.0, 1.0),
                keyframe(1.5, Some(Vec2::new(30.0, 20.0)), 1.0, 2.0),
            ],
        )
        .with_track(1, vec![keyframe(0.0, None, 0.5, 1.5)])
}

#[test]
fn clip_sampling_interpolates_endpoints_looping_and_local_channels() {
    let base = rig();
    let clip = sample_clip();
    clip.validate().expect("valid clip");

    let at_start = clip.apply_at_time(&base, 0.0).expect("start");
    assert_eq!(at_start.name, "hero");
    assert_eq!(at_start.bones.len(), base.bones.len());
    assert_vec_approx(at_start.bones[0].translation, Vec2::new(10.0, 0.0), EPS);
    assert_approx(at_start.bones[0].rotation, 0.0, EPS);
    assert_approx(at_start.bones[0].scale, 1.0, EPS);
    // Translation `None` inherits the base bone translation.
    assert_vec_approx(at_start.bones[1].translation, Vec2::new(100.0, 0.0), EPS);
    assert_approx(at_start.bones[1].rotation, 0.5, EPS);
    assert_approx(at_start.bones[1].scale, 1.5, EPS);
    // Unanimated bones preserve base transforms and metadata.
    assert_eq!(at_start.bones[2], base.bones[2]);
    assert_eq!(at_start.bones[1].parent, Some(0));
    assert_eq!(at_start.bones[0].length, 100.0);
    assert_eq!(at_start.bones[1].length, 80.0);
    assert!(!at_start.bones[2].ik_chain);
    assert_eq!(at_start.bones[0].name, "upper");

    let mid = clip.apply_at_time(&base, 1.0).expect("mid");
    assert_vec_approx(mid.bones[0].translation, Vec2::new(20.0, 10.0), EPS);
    assert_approx(mid.bones[0].rotation, 0.5, EPS);
    assert_approx(mid.bones[0].scale, 1.5, EPS);
    assert_approx(mid.bones[1].rotation, 0.5, EPS);

    let at_end = clip.apply_at_time(&base, 2.0).expect("end");
    assert_vec_approx(at_end.bones[0].translation, Vec2::new(30.0, 20.0), EPS);
    assert_approx(at_end.bones[0].rotation, 1.0, EPS);
    assert_approx(at_end.bones[0].scale, 2.0, EPS);
    let after_end = clip.apply_at_time(&base, 9.0).expect("clamped end");
    assert_eq!(
        skeleton_bits(&after_end),
        skeleton_bits(&at_end),
        "non-looping clip clamps after the last keyframe"
    );

    let mut out = Skeleton2D::new("scratch");
    clip.sample_into(&base, 1.0, &mut out).expect("sample_into");
    assert_eq!(skeleton_bits(&out), skeleton_bits(&mid));

    let looping = SkeletonClip2D::new("loop", 1.0, true).with_track(
        0,
        vec![
            keyframe(0.0, Some(Vec2::ZERO), 0.0, 1.0),
            keyframe(0.5, Some(Vec2::new(10.0, 0.0)), 1.0, 1.0),
            keyframe(1.0, Some(Vec2::new(20.0, 0.0)), 2.0, 1.0),
        ],
    );
    let wrapped = looping.apply_at_time(&base, 1.25).expect("wrap");
    assert_vec_approx(wrapped.bones[0].translation, Vec2::new(5.0, 0.0), EPS);
    assert_approx(wrapped.bones[0].rotation, 0.5, EPS);
    let negative = looping.apply_at_time(&base, -0.75).expect("negative wrap");
    assert_eq!(skeleton_bits(&negative), skeleton_bits(&wrapped));
    let at_duration = looping.apply_at_time(&base, 1.0).expect("wrap to zero");
    assert_vec_approx(at_duration.bones[0].translation, Vec2::ZERO, EPS);
    assert_approx(at_duration.bones[0].rotation, 0.0, EPS);
}

#[test]
fn shortest_arc_interpolation_crosses_pi_and_angles_wrap() {
    assert_approx(
        lerp_angle_shortest(degrees(170.0), degrees(-170.0), 0.5),
        PI,
        EPS,
    );
    assert!(lerp_angle_shortest(degrees(170.0), degrees(-170.0), 0.5) > 0.0);
    assert_approx(
        lerp_angle_shortest(degrees(170.0), degrees(-170.0), 0.25),
        degrees(175.0),
        EPS,
    );
    assert_approx(
        lerp_angle_shortest(degrees(170.0), degrees(-170.0), 0.75),
        degrees(-175.0),
        EPS,
    );
    assert_approx(lerp_angle_shortest(0.0, 1.0, 0.0), 0.0, EPS);
    assert_approx(lerp_angle_shortest(0.0, 1.0, 1.0), 1.0, EPS);
    assert_approx(wrap_angle(3.0 * PI), PI, EPS);
    assert_approx(wrap_angle(-PI), PI, EPS);

    let base = rig();
    let boundary_clip = SkeletonClip2D::new("seam", 1.0, false).with_track(
        0,
        vec![
            keyframe(0.0, None, degrees(170.0), 1.0),
            keyframe(1.0, None, degrees(-170.0), 1.0),
        ],
    );
    let mid = boundary_clip.apply_at_time(&base, 0.5).expect("seam mid");
    assert_approx(mid.bones[0].rotation, PI, EPS);
    assert!(mid.bones[0].rotation > 0.0);

    // Evaluated pose blending follows the same shortest arc across the ±PI seam.
    let mut plus = Skeleton2D::new("plus");
    plus.add_bone(Bone2D::new("root", None, Vec2::ZERO, degrees(170.0), 10.0))
        .expect("plus");
    let mut minus = Skeleton2D::new("minus");
    minus
        .add_bone(Bone2D::new("root", None, Vec2::ZERO, degrees(-170.0), 10.0))
        .expect("minus");
    let plus_pose = evaluate_skeleton_2d(&plus, &[], Vec2::ZERO, 0.0).expect("plus pose");
    let minus_pose = evaluate_skeleton_2d(&minus, &[], Vec2::ZERO, 0.0).expect("minus pose");
    let blended = blend_skeleton_poses(&plus_pose, &minus_pose, 0.5, None).expect("blend");
    assert_approx(blended.bones[0].world_rotation, PI, EPS);
    assert!(blended.bones[0].world_rotation > 0.0);
}

#[test]
fn clip_validation_rejects_malformed_data() {
    let base = rig();
    let valid = sample_clip();
    valid.validate().expect("baseline valid");

    let mut bad_duration = valid.clone();
    bad_duration.duration = 0.0;
    assert_validation_error(bad_duration.validate());
    bad_duration.duration = -1.0;
    assert_validation_error(bad_duration.validate());
    bad_duration.duration = f32::NAN;
    assert_validation_error(bad_duration.validate());
    bad_duration.duration = f32::INFINITY;
    assert_validation_error(bad_duration.validate());

    let mut empty_track = valid.clone();
    empty_track.tracks[0].keyframes.clear();
    assert_validation_error(empty_track.validate());

    let mut duplicate_track = valid.clone();
    duplicate_track
        .tracks
        .push(BoneTrack2D::new(0, vec![keyframe(0.0, None, 0.0, 1.0)]));
    assert_validation_error(duplicate_track.validate());

    for bad_time in [-0.1, f32::NAN, f32::INFINITY] {
        let mut clip = valid.clone();
        clip.tracks[0].keyframes[0].time = bad_time;
        assert_validation_error(clip.validate());
    }

    let mut unordered = valid.clone();
    unordered.tracks[0].keyframes[0].time = 1.6;
    unordered.tracks[0].keyframes[1].time = 1.5;
    assert_validation_error(unordered.validate());

    let mut duplicate_time = valid.clone();
    duplicate_time.tracks[0].keyframes[1].time = 0.5;
    assert_validation_error(duplicate_time.validate());

    let mut bad_translation = valid.clone();
    bad_translation.tracks[0].keyframes[0].translation = Some(Vec2::new(f32::NAN, 0.0));
    assert_validation_error(bad_translation.validate());

    let mut bad_rotation = valid.clone();
    bad_rotation.tracks[0].keyframes[0].rotation = f32::INFINITY;
    assert_validation_error(bad_rotation.validate());

    for bad_scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let mut clip = valid.clone();
        clip.tracks[0].keyframes[0].scale = bad_scale;
        assert_validation_error(clip.validate());
    }

    let out_of_range = SkeletonClip2D::new("bad_bone", 1.0, false)
        .with_track(9, vec![keyframe(0.0, None, 0.0, 1.0)]);
    assert_validation_error(out_of_range.apply_at_time(&base, 0.0));

    for bad_sample_time in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_validation_error(valid.apply_at_time(&base, bad_sample_time));
    }
}

#[test]
fn blend_poses_respects_weights_masks_and_errors() {
    let base = rig();
    let base_pose = evaluate_skeleton_2d(&base, &[], Vec2::ZERO, 0.0).expect("base pose");
    let target_clip = SkeletonClip2D::new("target", 1.0, false)
        .with_track(0, vec![keyframe(0.0, Some(Vec2::new(20.0, 4.0)), 0.8, 1.2)])
        .with_track(1, vec![keyframe(0.0, None, -0.4, 1.5)])
        .with_track(2, vec![keyframe(0.0, Some(Vec2::new(5.0, 5.0)), 0.6, 2.0)]);
    let target_skeleton = target_clip.apply_at_time(&base, 0.0).expect("target skel");
    let target_pose =
        evaluate_skeleton_2d(&target_skeleton, &[], Vec2::ZERO, 0.0).expect("target pose");

    let zero = blend_skeleton_poses(&base_pose, &target_pose, 0.0, None).expect("zero");
    assert_eq!(pose_bits(&zero), pose_bits(&base_pose));
    let negative = blend_skeleton_poses(&base_pose, &target_pose, -3.0, None).expect("negative");
    assert_eq!(pose_bits(&negative), pose_bits(&base_pose));

    let one = blend_skeleton_poses(&base_pose, &target_pose, 1.0, None).expect("one");
    assert_eq!(pose_bits(&one), pose_bits(&target_pose));
    let over = blend_skeleton_poses(&base_pose, &target_pose, 4.0, None).expect("over");
    assert_eq!(pose_bits(&over), pose_bits(&target_pose));

    let half = blend_skeleton_poses(&base_pose, &target_pose, 0.5, None).expect("half");
    let half_repeat = blend_skeleton_poses(&base_pose, &target_pose, 0.5, None).expect("repeat");
    assert_eq!(pose_bits(&half), pose_bits(&half_repeat));
    for bone in 0..3 {
        let a = &base_pose.bones[bone];
        let b = &target_pose.bones[bone];
        let out = &half.bones[bone];
        assert_vec_approx(
            out.world_position,
            a.world_position.lerp(b.world_position, 0.5),
            EPS,
        );
        assert_vec_approx(
            out.tip_position,
            a.tip_position.lerp(b.tip_position, 0.5),
            EPS,
        );
        assert_approx(
            out.world_rotation,
            lerp_angle_shortest(a.world_rotation, b.world_rotation, 0.5),
            EPS,
        );
        assert_approx(out.world_scale, 0.5 * (a.world_scale + b.world_scale), EPS);
        for k in 0..6 {
            assert_approx(
                out.skinning_matrix[k],
                0.5 * (a.skinning_matrix[k] + b.skinning_matrix[k]),
                EPS,
            );
        }
        assert_eq!(out.index, bone);
        assert_eq!(out.parent, a.parent);
    }

    let masked = blend_skeleton_poses(&base_pose, &target_pose, 1.0, Some(&[0.0, 1.0, 0.25]))
        .expect("masked");
    assert_eq!(
        pose_bits(&SkeletonPose {
            bones: vec![masked.bones[0]],
        }),
        pose_bits(&SkeletonPose {
            bones: vec![base_pose.bones[0]],
        })
    );
    assert_eq!(masked.bones[1], target_pose.bones[1]);
    assert_approx(
        masked.bones[2].world_rotation,
        lerp_angle_shortest(
            base_pose.bones[2].world_rotation,
            target_pose.bones[2].world_rotation,
            0.25,
        ),
        EPS,
    );
    assert_vec_approx(
        masked.bones[2].world_position,
        base_pose.bones[2]
            .world_position
            .lerp(target_pose.bones[2].world_position, 0.25),
        EPS,
    );

    let short_mask =
        blend_skeleton_poses(&base_pose, &target_pose, 1.0, Some(&[0.0])).expect("short mask");
    assert_eq!(short_mask.bones[0], {
        let mut canonical = base_pose.bones[0];
        canonical.world_rotation = wrap_angle(canonical.world_rotation);
        canonical
    });
    assert_eq!(short_mask.bones[1], target_pose.bones[1]);
    let clamped_mask = blend_skeleton_poses(&base_pose, &target_pose, 1.0, Some(&[2.0, -1.0, 1.0]))
        .expect("clamped mask");
    assert_eq!(clamped_mask.bones[0], target_pose.bones[0]);
    assert_eq!(clamped_mask.bones[1], base_pose.bones[1]);

    assert_validation_error(blend_skeleton_poses(
        &base_pose,
        &target_pose,
        f32::NAN,
        None,
    ));
    assert_validation_error(blend_skeleton_poses(
        &base_pose,
        &target_pose,
        f32::INFINITY,
        None,
    ));
    assert_validation_error(blend_skeleton_poses(
        &base_pose,
        &target_pose,
        0.5,
        Some(&[1.0, f32::NAN]),
    ));
    let truncated = SkeletonPose {
        bones: base_pose.bones[..1].to_vec(),
    };
    assert_validation_error(blend_skeleton_poses(&base_pose, &truncated, 0.5, None));
    let mut nonfinite = base_pose.clone();
    nonfinite.bones[0].world_position.x = f32::NAN;
    assert_validation_error(blend_skeleton_poses(&nonfinite, &target_pose, 0.5, None));
    let mut metadata_mismatch = target_pose.clone();
    metadata_mismatch.bones[0].parent = Some(7);
    assert_validation_error(blend_skeleton_poses(
        &base_pose,
        &metadata_mismatch,
        0.5,
        None,
    ));
}

fn clip_with_rotations(name: &str, bone0: f32, bone1: f32) -> SkeletonClip2D {
    SkeletonClip2D::new(name, 1.0, true)
        .with_track(0, vec![keyframe(0.0, None, bone0, 1.0)])
        .with_track(1, vec![keyframe(0.0, None, bone1, 1.0)])
}

#[test]
fn blend_tree_weights_masks_crossfade_and_determinism() {
    let base = rig();
    let clip_a = clip_with_rotations("a", 0.5, 0.4);
    let clip_b = clip_with_rotations("b", -0.3, 0.8);
    let mut tree = SkeletonBlendTree::new();
    assert!(tree.is_empty());
    assert_eq!(tree.len(), 0);
    assert_eq!(
        skeleton_bits(&tree.evaluate(&base, 0.0).expect("empty")),
        skeleton_bits(&base)
    );
    assert_eq!(tree.add(clip_a.clone(), 1.0, None).expect("add a"), 0);
    assert_eq!(
        tree.add(clip_b.clone(), 1.0, Some(vec![1.0, 0.0]))
            .expect("add b"),
        1
    );
    assert_eq!(tree.len(), 2);
    assert!(!tree.is_empty());
    assert_eq!(tree.entry(0).expect("entry 0").weight(), 1.0);
    assert_eq!(
        tree.entry(1).expect("entry 1").bone_mask(),
        Some(&[1.0, 0.0][..])
    );
    assert_eq!(tree.entry(1).expect("entry 1").clip().name, "b");
    assert_eq!(tree.entry(0).expect("entry 0").time(), 0.0);

    let masked = tree.evaluate(&base, 0.0).expect("masked evaluate");
    assert_approx(masked.bones[0].rotation, 0.1, EPS);
    assert_approx(masked.bones[1].rotation, 0.2, EPS);
    assert_approx(masked.bones[2].rotation, 0.0, EPS);
    let repeat = tree.evaluate(&base, 0.0).expect("repeat");
    assert_eq!(skeleton_bits(&masked), skeleton_bits(&repeat));
    assert_eq!(
        skeleton_bits(&tree.sample(&base, 0.0).expect("sample alias")),
        skeleton_bits(&masked)
    );

    // Clear mask, crossfade 50/50: both bones become shortest-arc midpoints.
    tree.set_bone_mask(1, None).expect("clear mask");
    tree.crossfade(0, 1, 0.5).expect("crossfade");
    assert_approx(tree.entry(0).expect("a").weight(), 0.5, EPS);
    assert_approx(tree.entry(1).expect("b").weight(), 0.5, EPS);
    let faded = tree.evaluate(&base, 0.0).expect("faded");
    assert_approx(faded.bones[0].rotation, 0.1, EPS);
    assert_approx(faded.bones[1].rotation, 0.6, EPS);

    tree.set_weight(0, 2.0).expect("weight a");
    tree.set_weight(1, 6.0).expect("weight b");
    tree.normalize().expect("normalize");
    assert_approx(tree.entry(0).expect("a").weight(), 0.25, EPS);
    assert_approx(tree.entry(1).expect("b").weight(), 0.75, EPS);
    let weighted = tree.evaluate(&base, 0.0).expect("weighted");
    assert_approx(
        weighted.bones[0].rotation,
        lerp_angle_shortest(0.5, -0.3, 0.75),
        EPS,
    );
    assert_approx(
        weighted.bones[1].rotation,
        lerp_angle_shortest(0.4, 0.8, 0.75),
        EPS,
    );

    // Time offsets and advance shift clip sampling deterministically.
    let timed_clip = SkeletonClip2D::new("timed", 1.0, true).with_track(
        0,
        vec![keyframe(0.0, None, 0.0, 1.0), keyframe(0.5, None, 1.0, 1.0)],
    );
    let mut timed_tree = SkeletonBlendTree::new();
    timed_tree.add(timed_clip, 1.0, None).expect("timed add");
    timed_tree.set_time(0, 0.25).expect("set time");
    let before_advance = timed_tree.evaluate(&base, 0.0).expect("timed eval");
    assert_approx(before_advance.bones[0].rotation, 0.5, EPS);
    timed_tree.advance(0.0).expect("advance zero");
    let after_zero = timed_tree.evaluate(&base, 0.0).expect("timed eval zero");
    assert_approx(after_zero.bones[0].rotation, 0.5, EPS);

    // Degenerate normalize gives equal weights; zero weights preserve base until normalized.
    let mut zero_tree = SkeletonBlendTree::new();
    zero_tree.add(clip_a.clone(), 0.0, None).expect("zero a");
    zero_tree.add(clip_b.clone(), 0.0, None).expect("zero b");
    assert_eq!(
        skeleton_bits(&zero_tree.evaluate(&base, 0.0).expect("zero eval")),
        skeleton_bits(&base)
    );
    zero_tree.normalize().expect("zero normalize");
    assert_approx(zero_tree.entry(0).expect("a").weight(), 0.5, EPS);
    assert_approx(zero_tree.entry(1).expect("b").weight(), 0.5, EPS);

    // Crossfade across the ±PI seam rotates through PI, not through zero.
    let mut seam_tree = SkeletonBlendTree::new();
    seam_tree
        .add(clip_with_rotations("plus", degrees(170.0), 0.0), 1.0, None)
        .expect("plus");
    seam_tree
        .add(
            clip_with_rotations("minus", degrees(-170.0), 0.0),
            1.0,
            None,
        )
        .expect("minus");
    seam_tree.crossfade(0, 1, 0.5).expect("seam fade");
    let seam = seam_tree.evaluate(&base, 0.0).expect("seam eval");
    assert_approx(seam.bones[0].rotation, PI, EPS);
    assert!(seam.bones[0].rotation > 0.0);

    // Remove returns the entry and drops its influence.
    let removed = tree.remove(1).expect("remove b");
    assert_eq!(removed.clip().name, "b");
    assert!(tree.remove(9).is_none());
    let only_a = tree.evaluate(&base, 0.0).expect("only a");
    assert_approx(only_a.bones[0].rotation, 0.5, EPS);
    assert_approx(only_a.bones[1].rotation, 0.4, EPS);

    let mut invalid_tree = SkeletonBlendTree::new();
    assert_validation_error(invalid_tree.add(clip_a.clone(), -1.0, None));
    assert_validation_error(invalid_tree.add(clip_a.clone(), f32::NAN, None));
    assert_validation_error(invalid_tree.add(clip_a.clone(), 1.0, Some(vec![f32::NAN])));
    invalid_tree.add(clip_a, 1.0, None).expect("valid add");
    assert_validation_error(invalid_tree.set_weight(4, 1.0));
    assert_validation_error(invalid_tree.set_weight(0, -1.0));
    assert_validation_error(invalid_tree.set_time(0, f32::NAN));
    assert_validation_error(invalid_tree.set_bone_mask(0, Some(vec![f32::INFINITY])));
    assert_validation_error(invalid_tree.crossfade(0, 4, 0.5));
    assert_validation_error(invalid_tree.crossfade(0, 0, f32::NAN));
    assert_validation_error(invalid_tree.advance(f32::INFINITY));
    let out_of_bounds_clip =
        SkeletonClip2D::new("oob", 1.0, true).with_track(8, vec![keyframe(0.0, None, 0.0, 1.0)]);
    let mut oob_tree = SkeletonBlendTree::new();
    oob_tree
        .add(out_of_bounds_clip, 1.0, None)
        .expect("add oob");
    assert_validation_error(oob_tree.evaluate(&base, 0.0));
}

#[test]
fn blend_tree_evaluates_with_ik_on_blended_skeleton() {
    let base = rig();
    let clip_a = clip_with_rotations("a", 0.3, -0.2);
    let clip_b = clip_with_rotations("b", -0.4, 0.6);
    let mut tree = SkeletonBlendTree::new();
    tree.add(clip_a, 1.0, None).expect("add a");
    tree.add(clip_b, 1.0, None).expect("add b");
    tree.crossfade(0, 1, 0.5).expect("fade");

    let blended = tree.evaluate(&base, 0.0).expect("blended skeleton");
    assert_eq!(blended.name, base.name);
    assert_eq!(blended.bones.len(), base.bones.len());
    assert_eq!(blended.bones[1].parent, Some(0));
    assert_eq!(blended.bones[2].parent, Some(0));
    assert_eq!(blended.bones[1].length, 80.0);
    assert!(!blended.bones[2].ik_chain);

    let target = Vec2::new(70.0, 30.0);
    let constraint = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0));
    let pose = evaluate_skeleton_2d(&blended, &[constraint], Vec2::ZERO, 0.0).expect("ik pose");
    assert!(
        pose.bones[1].tip_position.distance(target) <= 1e-3,
        "IK tip {:?} did not reach {target:?}",
        pose.bones[1].tip_position
    );
    assert!(
        pose.bones[1].world_position.y < 0.0,
        "pole should bend elbow up"
    );
    assert_approx(
        pose.bones[0]
            .world_position
            .distance(pose.bones[1].world_position),
        100.0,
        1e-3,
    );
    assert_approx(
        pose.bones[1]
            .world_position
            .distance(pose.bones[1].tip_position),
        80.0,
        1e-3,
    );

    let direct = tree
        .sample_pose(&base, &[constraint], Vec2::ZERO, 0.0, 0.0)
        .expect("sample_pose");
    assert_eq!(pose_bits(&pose), pose_bits(&direct));
    let repeat = evaluate_skeleton_2d(&blended, &[constraint], Vec2::ZERO, 0.0).expect("repeat");
    assert_eq!(pose_bits(&pose), pose_bits(&repeat));
}

#[test]
fn blend_types_expose_serde_and_schema_contracts() {
    fn assert_contract<T: serde::Serialize + serde::de::DeserializeOwned + schemars::JsonSchema>() {
    }
    assert_contract::<BoneKeyframe2D>();
    assert_contract::<BoneTrack2D>();
    assert_contract::<SkeletonClip2D>();
    assert_contract::<SkeletonBlendTree>();
    let schema = format!("{:?}", schemars::schema_for!(SkeletonBlendTree));
    assert!(schema.contains("SkeletonBlendTree") || schema.contains("entries"));
    let entry_schema = format!("{:?}", schemars::schema_for!(EvaluatedBone));
    assert!(!entry_schema.is_empty());
}
