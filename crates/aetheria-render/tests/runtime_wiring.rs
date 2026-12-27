//! Integration tests for `RenderScene` runtime wiring to `MaterialRegistry` and `SkeletonPose`.

use aetheria_math::{Vec2, canonicalize_f32};
use aetheria_perception::{DrawLayer, Rgba8};
use aetheria_render::{
    Bone2D, EvaluatedBone, GpuPrimitiveInstance, MaterialEffect, MaterialRegistry, PrimitiveKind,
    RenderScene, Skeleton2D, SkeletonPose, evaluate_skeleton_2d, rgba8_to_f32,
};
use aetheria_spec::{MaterialAsset, MaterialBlendMode, MaterialRenderFlags, parse_material_toml};

fn scene_instance() -> GpuPrimitiveInstance {
    GpuPrimitiveInstance {
        center_half: [10.0, 20.0, 4.0, 6.0],
        geom: [10.0, 20.0, 0.0, 0.0],
        color: [1.0, 0.5, 0.25, 1.0],
        emissive: [0.0; 4],
        uv_rect: [0.0, 0.0, 1.0, 1.0],
        params: [0.0, 1.0, 0.0, 1.0],
        meta: [PrimitiveKind::Rect as u32, DrawLayer::Sprites as u32, 0, 0],
    }
}

fn registry_with_fancy_material() -> (MaterialRegistry, String, MaterialEffect) {
    let mut asset = MaterialAsset::new("fancy.runtime", "shaders/runtime.wgsl");
    asset.blend_mode = MaterialBlendMode::Multiply;
    asset.render_flags = MaterialRenderFlags {
        hit_flash: 1.0,
        pixel_outline: true,
        outline_width_px: 3,
        dissolve: 1.0,
        water_ripple: 1.0,
        rim_light: 1.0,
        ..MaterialRenderFlags::default()
    };
    asset.canonicalize();
    let toml = asset.to_canonical_toml().expect("serialize material");
    let parsed = parse_material_toml(&toml).expect("parse material toml");
    let mut registry = MaterialRegistry::new();
    registry.register(parsed).expect("register material");
    let expected = registry
        .material_effect("fancy.runtime")
        .expect("expected effect");
    (registry, "fancy.runtime".to_string(), expected)
}

#[test]
fn resolve_material_effect_delegates_to_registry() {
    let (registry, id, expected) = registry_with_fancy_material();

    assert_eq!(
        RenderScene::resolve_material_effect(&registry, &id),
        Some(expected)
    );
    assert_eq!(
        RenderScene::resolve_material_effect(&registry, &id),
        registry.material_effect(&id)
    );
    assert_eq!(
        RenderScene::resolve_material_effect(&registry, "missing.runtime"),
        None
    );
    assert_eq!(
        RenderScene::resolve_material_effect(&MaterialRegistry::new(), &id),
        None
    );
}

#[test]
fn apply_registered_material_handles_known_unknown_and_bounds() {
    let (registry, id, expected) = registry_with_fancy_material();
    let mut scene = RenderScene::new();
    scene.scene_instances.push(scene_instance());

    assert!(scene.apply_registered_material(0, &registry, &id));
    assert_eq!(scene.scene_instances[0].material_effect(), expected);
    let applied = scene.scene_instances[0];

    // Unknown material: false and no mutation.
    assert!(!scene.apply_registered_material(0, &registry, "missing.runtime"));
    assert_eq!(scene.scene_instances[0], applied);

    // Out-of-bounds index with a known material: false and no mutation.
    assert!(!scene.apply_registered_material(1, &registry, &id));
    assert_eq!(scene.scene_instances.len(), 1);
    assert_eq!(scene.scene_instances[0], applied);

    // Empty scene: false.
    let mut empty = RenderScene::new();
    assert!(!empty.apply_registered_material(0, &registry, &id));
    assert!(empty.scene_instances.is_empty());
}

#[test]
fn push_scene_instance_with_registered_material_pushes_only_known() {
    let (registry, id, expected) = registry_with_fancy_material();
    let mut scene = RenderScene::new();

    assert!(scene.push_scene_instance_with_registered_material(scene_instance(), &registry, &id));
    assert_eq!(scene.scene_instances.len(), 1);
    assert_eq!(scene.scene_instances[0].material_effect(), expected);
    assert_eq!(
        scene.scene_instances[0].center_half,
        scene_instance().center_half
    );

    assert!(!scene.push_scene_instance_with_registered_material(
        scene_instance(),
        &registry,
        "missing.runtime"
    ));
    assert_eq!(scene.scene_instances.len(), 1);
    assert_eq!(scene.scene_instances[0].material_effect(), expected);
}

fn three_bone_skeleton() -> Skeleton2D {
    let mut skeleton = Skeleton2D::new("runtime_rig");
    skeleton
        .add_bone(Bone2D::new("root", None, Vec2::new(10.0, 20.0), 0.0, 30.0))
        .expect("root");
    skeleton
        .add_bone(Bone2D::new(
            "child",
            Some(0),
            Vec2::new(30.0, 0.0),
            core::f32::consts::FRAC_PI_2,
            20.0,
        ))
        .expect("child");
    skeleton
        .add_bone(Bone2D::new(
            "grandchild",
            Some(1),
            Vec2::new(20.0, 0.0),
            0.0,
            10.0,
        ))
        .expect("grandchild");
    skeleton
}

fn evaluated_bone(index: usize, world_position: Vec2, tip_position: Vec2) -> EvaluatedBone {
    EvaluatedBone {
        index,
        parent: None,
        world_position,
        world_rotation: 0.0,
        world_scale: 1.0,
        tip_position,
        skinning_matrix: [1.0, 0.0, world_position.x, 0.0, 1.0, world_position.y],
    }
}

fn instance_bits(inst: &GpuPrimitiveInstance) -> Vec<u32> {
    let mut bits = Vec::new();
    for field in [
        inst.center_half,
        inst.geom,
        inst.color,
        inst.emissive,
        inst.uv_rect,
        inst.params,
    ] {
        bits.extend(field.map(f32::to_bits));
    }
    bits.extend(inst.meta);
    bits
}

#[test]
fn append_skeleton_debug_quads_matches_pose_and_is_deterministic() {
    let skeleton = three_bone_skeleton();
    let pose =
        evaluate_skeleton_2d(&skeleton, &[], Vec2::new(5.0, 7.0), 0.0).expect("evaluate pose");
    assert_eq!(pose.bones.len(), 3);

    let color = Rgba8::new(64, 192, 255, 200);
    let mut scene = RenderScene::new();
    let appended = scene.append_skeleton_debug_quads(&pose, color);

    assert_eq!(appended, 3);
    assert_eq!(scene.overlay_instances.len(), 3);
    assert!(scene.scene_instances.is_empty());
    assert!(scene.particle_instances.is_empty());

    for (inst, bone) in scene.overlay_instances.iter().zip(&pose.bones) {
        let x0 = canonicalize_f32(bone.world_position.x);
        let y0 = canonicalize_f32(bone.world_position.y);
        let x1 = canonicalize_f32(bone.tip_position.x);
        let y1 = canonicalize_f32(bone.tip_position.y);
        assert_eq!(inst.geom, [x0, y0, x1, y1]);
        assert_eq!(
            inst.meta,
            [
                PrimitiveKind::Line as u32,
                DrawLayer::Velocities as u32,
                0,
                0
            ]
        );
        assert_eq!(inst.color, rgba8_to_f32(color));
        assert_eq!(inst.emissive, [0.0; 4]);
        assert_eq!(inst.uv_rect, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(inst.params, [2.0, 0.0, 0.0, 1.0]);

        let min_x = x0.min(x1);
        let min_y = y0.min(y1);
        let max_x = x0.max(x1);
        let max_y = y0.max(y1);
        let expected_cx = canonicalize_f32((min_x + max_x) * 0.5);
        let expected_cy = canonicalize_f32((min_y + max_y) * 0.5);
        let expected_hw = canonicalize_f32(((max_x - min_x) * 0.5).max(1.0));
        let expected_hh = canonicalize_f32(((max_y - min_y) * 0.5).max(1.0));
        assert_eq!(
            inst.center_half,
            [expected_cx, expected_cy, expected_hw, expected_hh]
        );
    }

    let mut repeat = RenderScene::new();
    let repeat_appended = repeat.append_skeleton_debug_quads(&pose, color);
    assert_eq!(repeat_appended, appended);
    assert_eq!(
        repeat.overlay_instances.len(),
        scene.overlay_instances.len()
    );
    for (a, b) in scene
        .overlay_instances
        .iter()
        .zip(&repeat.overlay_instances)
    {
        assert_eq!(instance_bits(a), instance_bits(b));
    }
}

#[test]
fn append_skeleton_debug_quads_skips_non_finite_and_degenerate_bones() {
    let pose = SkeletonPose {
        bones: vec![
            evaluated_bone(0, Vec2::new(0.0, 0.0), Vec2::new(30.0, 40.0)),
            evaluated_bone(1, Vec2::new(f32::NAN, 0.0), Vec2::new(10.0, 10.0)),
            evaluated_bone(2, Vec2::new(5.0, 5.0), Vec2::new(5.0, 5.0)),
            evaluated_bone(3, Vec2::new(1.0, 1.0), Vec2::new(f32::INFINITY, 2.0)),
            evaluated_bone(4, Vec2::new(-10.0, 3.0), Vec2::new(-10.0, 9.0)),
        ],
    };
    let mut scene = RenderScene::new();
    let appended = scene.append_skeleton_debug_quads(&pose, Rgba8::WHITE);

    assert_eq!(appended, 2);
    assert_eq!(scene.overlay_instances.len(), 2);
    assert_eq!(scene.overlay_instances[0].geom, [0.0, 0.0, 30.0, 40.0]);
    assert_eq!(scene.overlay_instances[1].geom, [-10.0, 3.0, -10.0, 9.0]);
    assert_eq!(
        scene.overlay_instances[1].center_half,
        [-10.0, 6.0, 1.0, 3.0]
    );

    // Empty pose appends nothing.
    let mut empty = RenderScene::new();
    assert_eq!(
        empty.append_skeleton_debug_quads(&SkeletonPose { bones: vec![] }, Rgba8::WHITE),
        0
    );
    assert!(empty.overlay_instances.is_empty());
}
