//! Integration tests for deterministic 2D skeletal evaluation and two-bone IK.

use aetheria_math::Vec2;
use aetheria_render::{
    Bone2D, EvaluatedBone, Skeleton2D, SkeletonError, SkeletonPose, TwoBoneIk2D,
    evaluate_skeleton_2d,
};

const EPS: f32 = 1e-4;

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

fn chain(l1: f32, l2: f32) -> Skeleton2D {
    let mut skeleton = Skeleton2D::new("chain");
    skeleton
        .add_bone(Bone2D::new("upper", None, Vec2::ZERO, 0.0, l1))
        .expect("upper");
    skeleton
        .add_bone(Bone2D::new("lower", Some(0), Vec2::new(l1, 0.0), 0.0, l2))
        .expect("lower");
    skeleton
}

fn bones_bits(bones: &[EvaluatedBone]) -> Vec<u32> {
    let mut bits = Vec::new();
    for bone in bones {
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

fn pose_bits(pose: &SkeletonPose) -> Vec<u32> {
    bones_bits(&pose.bones)
}

#[test]
fn hierarchical_pose_propagates_parent_rotation_and_scale() {
    let mut skeleton = Skeleton2D::new("hierarchy");
    skeleton
        .add_bone(Bone2D::new(
            "hip",
            None,
            Vec2::new(10.0, 20.0),
            core::f32::consts::FRAC_PI_2,
            30.0,
        ))
        .expect("hip");
    skeleton
        .add_bone(Bone2D::new(
            "knee",
            Some(0),
            Vec2::new(30.0, 0.0),
            0.0,
            20.0,
        ))
        .expect("knee");
    skeleton
        .add_bone(Bone2D::new("foot", Some(1), Vec2::new(20.0, 0.0), 0.0, 10.0).with_scale(2.0))
        .expect("foot");

    let pose = evaluate_skeleton_2d(&skeleton, &[], Vec2::new(5.0, 7.0), 0.0).expect("pose");
    assert_eq!(pose.bones.len(), 3);

    let hip = &pose.bones[0];
    assert_vec_approx(hip.world_position, Vec2::new(15.0, 27.0), EPS);
    assert_approx(hip.world_rotation, core::f32::consts::FRAC_PI_2, EPS);
    assert_approx(hip.world_scale, 1.0, EPS);
    assert_vec_approx(hip.tip_position, Vec2::new(15.0, 57.0), EPS);

    let knee = &pose.bones[1];
    assert_vec_approx(knee.world_position, Vec2::new(15.0, 57.0), EPS);
    assert_approx(knee.world_rotation, core::f32::consts::FRAC_PI_2, EPS);
    assert_vec_approx(knee.tip_position, Vec2::new(15.0, 77.0), EPS);

    let foot = &pose.bones[2];
    assert_vec_approx(foot.world_position, Vec2::new(15.0, 77.0), EPS);
    assert_approx(foot.world_rotation, core::f32::consts::FRAC_PI_2, EPS);
    assert_approx(foot.world_scale, 2.0, EPS);
    // Foot length 10 * world scale 2 points along +Y from the knee tip.
    assert_vec_approx(foot.tip_position, Vec2::new(15.0, 97.0), EPS);

    // 2x3 skinning matrix maps local origin to world position and local +X to scaled +Y.
    let m = foot.skinning_matrix;
    assert_approx(m[0], 0.0, EPS);
    assert_approx(m[1], -2.0, EPS);
    assert_approx(m[2], 15.0, EPS);
    assert_approx(m[3], 2.0, EPS);
    assert_approx(m[4], 0.0, EPS);
    assert_approx(m[5], 77.0, EPS);

    // Skeleton root rotation rotates root-level translation as well.
    let rotated = skeleton
        .evaluate(&[], Vec2::ZERO, core::f32::consts::FRAC_PI_2)
        .expect("rotated pose");
    assert_vec_approx(rotated.bones[0].world_position, Vec2::new(-20.0, 10.0), EPS);
    assert_approx(rotated.bones[0].world_rotation, core::f32::consts::PI, EPS);
}

#[test]
fn reachable_two_bone_ik_hits_target_with_weight_blending() {
    let skeleton = chain(100.0, 80.0);
    let base = evaluate_skeleton_2d(&skeleton, &[], Vec2::ZERO, 0.0).expect("base pose");

    let target = Vec2::new(100.0, 50.0);
    let constraint = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0));
    let pose = evaluate_skeleton_2d(&skeleton, &[constraint], Vec2::ZERO, 0.0).expect("ik pose");

    let upper = &pose.bones[0];
    let lower = &pose.bones[1];
    assert_vec_approx(upper.world_position, Vec2::ZERO, EPS);
    assert_approx(
        upper.world_position.distance(lower.world_position),
        100.0,
        1e-3,
    );
    assert_approx(
        lower.tip_position.distance(lower.world_position),
        80.0,
        1e-3,
    );
    assert_approx(lower.tip_position.distance(target), 1e-3, 1e-3);
    assert!(lower.world_position.y < 0.0, "pole up should bend elbow up");

    let zero = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0)).with_weight(0.0);
    let preserved = evaluate_skeleton_2d(&skeleton, &[zero], Vec2::ZERO, 0.0).expect("zero weight");
    assert_eq!(preserved, base);
    assert_eq!(pose_bits(&preserved), pose_bits(&base));

    let half = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0)).with_weight(0.5);
    let blended = evaluate_skeleton_2d(&skeleton, &[half], Vec2::ZERO, 0.0).expect("half weight");
    assert_approx(
        blended.bones[0].world_rotation,
        pose.bones[0].world_rotation * 0.5,
        EPS,
    );
    assert_approx(
        blended.bones[1].world_rotation,
        pose.bones[1].world_rotation * 0.5,
        EPS,
    );
    assert!(blended.bones[1].tip_position.distance(target) > 1.0);
}

#[test]
fn pole_flips_elbow_deterministically() {
    let skeleton = chain(100.0, 80.0);
    let target = Vec2::new(100.0, 0.0);
    let pole_up = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0));
    let pole_down = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, 1.0));

    let up_a = evaluate_skeleton_2d(&skeleton, &[pole_up], Vec2::ZERO, 0.0).expect("up a");
    let up_b = evaluate_skeleton_2d(&skeleton, &[pole_up], Vec2::ZERO, 0.0).expect("up b");
    let down = evaluate_skeleton_2d(&skeleton, &[pole_down], Vec2::ZERO, 0.0).expect("down");

    assert_eq!(pose_bits(&up_a), pose_bits(&up_b));
    let elbow_up = up_a.bones[1].world_position;
    let elbow_down = down.bones[1].world_position;
    assert!(elbow_up.y < -50.0);
    assert!(elbow_down.y > 50.0);
    assert_approx(elbow_up.x, elbow_down.x, EPS);
    assert_approx(elbow_up.y, -elbow_down.y, EPS);
    assert_approx(up_a.bones[1].tip_position.distance(target), 1e-3, 1e-3);
    assert_approx(down.bones[1].tip_position.distance(target), 1e-3, 1e-3);
    assert_approx(upper_angle(&up_a), -upper_angle(&down), EPS);

    // Zero pole is deterministic and chooses the canonical positive bend side.
    let neutral = TwoBoneIk2D::new(0, 1, target, Vec2::ZERO);
    let neutral_a =
        evaluate_skeleton_2d(&skeleton, &[neutral], Vec2::ZERO, 0.0).expect("neutral a");
    let neutral_b =
        evaluate_skeleton_2d(&skeleton, &[neutral], Vec2::ZERO, 0.0).expect("neutral b");
    assert_eq!(pose_bits(&neutral_a), pose_bits(&neutral_b));
    assert!(neutral_a.bones[1].world_position.y > 50.0);
}

fn upper_angle(pose: &SkeletonPose) -> f32 {
    pose.bones[1].world_position.angle()
}

#[test]
fn unreachable_target_straightens_and_max_reach_clamps() {
    let skeleton = chain(100.0, 80.0);
    let target = Vec2::new(300.0, 400.0);
    let constraint = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0));
    let pose = evaluate_skeleton_2d(&skeleton, &[constraint], Vec2::ZERO, 0.0).expect("straight");

    let dir = Vec2::new(0.6, 0.8);
    assert_vec_approx(pose.bones[1].world_position, dir * 100.0, 1e-3);
    assert_vec_approx(pose.bones[1].tip_position, dir * 180.0, 1e-3);
    assert_approx(
        pose.bones[0].world_rotation,
        pose.bones[1].world_rotation,
        EPS,
    );
    assert_approx(pose.bones[1].tip_position.distance(target), 320.0, 1e-2);

    let clamped = TwoBoneIk2D::new(0, 1, target, Vec2::new(0.0, -1.0)).with_max_reach(120.0);
    let pose = evaluate_skeleton_2d(&skeleton, &[clamped], Vec2::ZERO, 0.0).expect("clamped");
    assert_vec_approx(pose.bones[1].tip_position, dir * 120.0, 1e-3);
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
}

#[test]
fn degenerate_zero_length_and_coincident_geometry_is_finite() {
    // Coincident target with equal-length bones folds back onto the root.
    let equal = chain(50.0, 50.0);
    let coincident = TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::new(1.0, 0.0));
    let pose = evaluate_skeleton_2d(&equal, &[coincident], Vec2::ZERO, 0.0).expect("coincident");
    assert_vec_approx(pose.bones[1].tip_position, Vec2::ZERO, 1e-3);
    assert!(pose.bones.iter().all(|bone| {
        bone.world_position.is_finite()
            && bone.world_rotation.is_finite()
            && bone.tip_position.is_finite()
    }));

    // Zero-length lower bone keeps the reachable direction finite.
    let mut lower_zero = Skeleton2D::new("lower_zero");
    lower_zero
        .add_bone(Bone2D::new("upper", None, Vec2::ZERO, 0.0, 100.0))
        .expect("upper");
    lower_zero
        .add_bone(Bone2D::new(
            "lower",
            Some(0),
            Vec2::new(100.0, 0.0),
            0.0,
            0.0,
        ))
        .expect("lower");
    let far = TwoBoneIk2D::new(0, 1, Vec2::new(150.0, 0.0), Vec2::new(0.0, 1.0));
    let pose = evaluate_skeleton_2d(&lower_zero, &[far], Vec2::ZERO, 0.0).expect("lower zero");
    assert_vec_approx(pose.bones[1].tip_position, Vec2::new(100.0, 0.0), 1e-3);
    assert!(pose.bones[1].world_rotation.is_finite());

    // Zero-length upper bone lets the lower bone aim the tip at the target.
    let mut upper_zero = Skeleton2D::new("upper_zero");
    upper_zero
        .add_bone(Bone2D::new("upper", None, Vec2::ZERO, 0.0, 0.0))
        .expect("upper");
    upper_zero
        .add_bone(Bone2D::new("lower", Some(0), Vec2::ZERO, 0.0, 50.0))
        .expect("lower");
    let reach = TwoBoneIk2D::new(0, 1, Vec2::new(0.0, 50.0), Vec2::new(0.0, 1.0));
    let pose = evaluate_skeleton_2d(&upper_zero, &[reach], Vec2::ZERO, 0.0).expect("upper zero");
    assert_vec_approx(pose.bones[1].tip_position, Vec2::new(0.0, 50.0), 1e-3);

    // Both bones zero length: no NaN and pose is preserved.
    let mut double_zero = Skeleton2D::new("double_zero");
    double_zero
        .add_bone(Bone2D::new("a", None, Vec2::ZERO, 0.25, 0.0))
        .expect("a");
    double_zero
        .add_bone(Bone2D::new("b", Some(0), Vec2::ZERO, -0.5, 0.0))
        .expect("b");
    let noop = TwoBoneIk2D::new(0, 1, Vec2::new(10.0, 10.0), Vec2::new(0.0, 1.0));
    let base = evaluate_skeleton_2d(&double_zero, &[], Vec2::ZERO, 0.0).expect("base");
    let pose = evaluate_skeleton_2d(&double_zero, &[noop], Vec2::ZERO, 0.0).expect("noop");
    assert_eq!(pose, base);
}

#[test]
fn multi_chain_ik_constraints_are_independent_and_deterministic() {
    let mut skeleton = Skeleton2D::new("multi");
    skeleton
        .add_bone(Bone2D::new("a_upper", None, Vec2::ZERO, 0.0, 60.0))
        .expect("a_upper");
    skeleton
        .add_bone(Bone2D::new(
            "a_lower",
            Some(0),
            Vec2::new(60.0, 0.0),
            0.2,
            40.0,
        ))
        .expect("a_lower");
    skeleton
        .add_bone(Bone2D::new(
            "b_upper",
            None,
            Vec2::new(200.0, 0.0),
            0.0,
            100.0,
        ))
        .expect("b_upper");
    skeleton
        .add_bone(Bone2D::new(
            "b_lower",
            Some(2),
            Vec2::new(100.0, 0.0),
            0.0,
            80.0,
        ))
        .expect("b_lower");
    skeleton
        .add_bone(Bone2D::new(
            "unrelated",
            None,
            Vec2::new(50.0, 100.0),
            0.3,
            20.0,
        ))
        .expect("unrelated");

    let base = evaluate_skeleton_2d(&skeleton, &[], Vec2::ZERO, 0.0).expect("base");
    let constraint_a = TwoBoneIk2D::new(0, 1, Vec2::new(70.0, 30.0), Vec2::new(0.0, -1.0));
    let constraint_b = TwoBoneIk2D::new(2, 3, Vec2::new(260.0, 40.0), Vec2::new(0.0, 1.0));
    let only_a = evaluate_skeleton_2d(&skeleton, &[constraint_a], Vec2::ZERO, 0.0).expect("only a");
    let both_ab = evaluate_skeleton_2d(&skeleton, &[constraint_a, constraint_b], Vec2::ZERO, 0.0)
        .expect("ab");
    let both_ba = evaluate_skeleton_2d(&skeleton, &[constraint_b, constraint_a], Vec2::ZERO, 0.0)
        .expect("ba");

    assert_eq!(pose_bits(&both_ab), pose_bits(&both_ba));
    assert_approx(
        both_ab.bones[1].tip_position.distance(constraint_a.target),
        0.0,
        1e-3,
    );
    assert_approx(
        both_ab.bones[3].tip_position.distance(constraint_b.target),
        0.0,
        1e-3,
    );
    // Applying chain A does not perturb chain B or the unrelated bone.
    assert_eq!(bones_bits(&only_a.bones[2..]), bones_bits(&base.bones[2..]));
    let repeat = evaluate_skeleton_2d(&skeleton, &[constraint_a, constraint_b], Vec2::ZERO, 0.0)
        .expect("repeat");
    assert_eq!(pose_bits(&both_ab), pose_bits(&repeat));
}

#[test]
fn validation_rejects_invalid_skeletons_and_constraints() {
    // Parent out of range and cycles (constructed directly to bypass add_bone).
    let out_of_range = Skeleton2D {
        name: "bad_parent".into(),
        bones: vec![Bone2D::new("a", Some(5), Vec2::ZERO, 0.0, 10.0)],
    };
    assert_eq!(
        out_of_range.validate(),
        Err(SkeletonError::ParentOutOfRange(0, 5))
    );
    let cycle = Skeleton2D {
        name: "cycle".into(),
        bones: vec![
            Bone2D::new("a", Some(1), Vec2::ZERO, 0.0, 10.0),
            Bone2D::new("b", Some(0), Vec2::ZERO, 0.0, 10.0),
        ],
    };
    assert!(matches!(
        cycle.validate(),
        Err(SkeletonError::ParentCycle(_))
    ));
    // Non-finite and domain-invalid bone values.
    let nan_translation = Skeleton2D {
        name: "nan".into(),
        bones: vec![Bone2D::new("a", None, Vec2::new(f32::NAN, 0.0), 0.0, 10.0)],
    };
    assert_eq!(
        nan_translation.validate(),
        Err(SkeletonError::InvalidBoneValue(0, "translation"))
    );
    let inf_rotation = Skeleton2D {
        name: "inf".into(),
        bones: vec![Bone2D::new("a", None, Vec2::ZERO, f32::INFINITY, 10.0)],
    };
    assert_eq!(
        inf_rotation.validate(),
        Err(SkeletonError::InvalidBoneValue(0, "rotation"))
    );
    let bad_scale = Skeleton2D {
        name: "scale".into(),
        bones: vec![Bone2D::new("a", None, Vec2::ZERO, 0.0, 10.0).with_scale(0.0)],
    };
    assert_eq!(
        bad_scale.validate(),
        Err(SkeletonError::InvalidBoneValue(0, "scale"))
    );
    let bad_length = Skeleton2D {
        name: "length".into(),
        bones: vec![Bone2D::new("a", None, Vec2::ZERO, 0.0, -1.0)],
    };
    assert_eq!(
        bad_length.validate(),
        Err(SkeletonError::InvalidBoneValue(0, "length"))
    );

    let mut builder = Skeleton2D::new("builder");
    assert_eq!(
        builder.add_bone(Bone2D::new("a", Some(0), Vec2::ZERO, 0.0, 1.0)),
        Err(SkeletonError::ParentOutOfRange(0, 0))
    );
    assert_eq!(
        builder.add_bone(Bone2D::new("a", None, Vec2::ZERO, 0.0, 1.0)),
        Ok(0)
    );

    let skeleton = chain(100.0, 80.0);
    assert_eq!(
        evaluate_skeleton_2d(&skeleton, &[], Vec2::new(f32::NAN, 0.0), 0.0),
        Err(SkeletonError::NonFiniteRoot)
    );
    assert_eq!(
        evaluate_skeleton_2d(&skeleton, &[], Vec2::ZERO, f32::INFINITY),
        Err(SkeletonError::NonFiniteRoot)
    );

    let bad_constraints = [
        TwoBoneIk2D::new(0, 9, Vec2::ZERO, Vec2::ONE),
        TwoBoneIk2D::new(9, 1, Vec2::ZERO, Vec2::ONE),
        TwoBoneIk2D::new(0, 0, Vec2::ZERO, Vec2::ONE),
        TwoBoneIk2D::new(0, 1, Vec2::new(f32::NAN, 0.0), Vec2::ONE),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::new(f32::INFINITY, 0.0)),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_weight(-0.1),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_weight(1.1),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_weight(f32::NAN),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_max_reach(0.0),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_max_reach(-5.0),
        TwoBoneIk2D::new(0, 1, Vec2::ZERO, Vec2::ONE).with_max_reach(f32::INFINITY),
    ];
    for constraint in bad_constraints {
        assert!(evaluate_skeleton_2d(&skeleton, &[constraint], Vec2::ZERO, 0.0).is_err());
    }

    // Mid bone must be a direct child of the root bone.
    let mut deep = Skeleton2D::new("deep");
    deep.add_bone(Bone2D::new("a", None, Vec2::ZERO, 0.0, 10.0))
        .expect("a");
    deep.add_bone(Bone2D::new("b", Some(0), Vec2::new(10.0, 0.0), 0.0, 10.0))
        .expect("b");
    deep.add_bone(Bone2D::new("c", Some(1), Vec2::new(10.0, 0.0), 0.0, 10.0))
        .expect("c");
    assert_eq!(
        evaluate_skeleton_2d(
            &deep,
            &[TwoBoneIk2D::new(0, 2, Vec2::ZERO, Vec2::ONE)],
            Vec2::ZERO,
            0.0,
        ),
        Err(SkeletonError::InvalidIkConstraint(
            0,
            "mid bone must be a direct child of root bone"
        ))
    );
}
