use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, RectF32, Rgba8};

use super::*;
use crate::types::MaterialEffect;

#[test]
fn font_atlas_and_gpu_records_build_deterministically() {
    let atlas = SpriteAtlas::build_font_atlas();
    assert_eq!(atlas.width, FONT_ATLAS_WIDTH);
    assert_eq!(atlas.height, FONT_ATLAS_HEIGHT);
    assert_eq!(
        atlas.rgba.len(),
        (FONT_ATLAS_WIDTH * FONT_ATLAS_HEIGHT * 4) as usize
    );
    assert!(atlas.regions.contains_key("A"));

    let light = SceneLight2D::point(10.0, 20.0, 0.5, [1.0, 0.5, 0.25], -2.0, true);
    let gpu_light = light.to_gpu();
    assert_eq!(gpu_light.pos_radius[2], 1.0);
    assert_eq!(gpu_light.color_int[3], 0.0);
    assert_eq!(gpu_light.dir_cone[3], 1.0);

    let occ = ShadowOccluder2D {
        min_x: -0.0,
        min_y: 2.0,
        max_x: 10.0,
        max_y: 12.0,
    };
    assert_eq!(occ.to_gpu().aabb[0].to_bits(), 0.0f32.to_bits());
}

#[test]
fn scene_extraction_splits_layers_and_extracts_lights() {
    let list = DrawList {
        viewport: RectF32::new(0.0, 0.0, 320.0, 180.0),
        background: Rgba8::new(10, 12, 16, 255),
        commands: vec![
            DrawCmd {
                layer: DrawLayer::Tiles,
                z_order: 0,
                entity_id: None,
                seq: 0,
                shape: DrawShape::FillRect {
                    rect: RectF32::new(0.0, 0.0, 16.0, 16.0),
                    color: Rgba8::WALL,
                },
            },
            DrawCmd {
                layer: DrawLayer::Sprites,
                z_order: 0,
                entity_id: None,
                seq: 1,
                shape: DrawShape::FillCircle {
                    cx: 48.0,
                    cy: 48.0,
                    radius: 6.0,
                    color: Rgba8::PLAYER,
                },
            },
            DrawCmd {
                layer: DrawLayer::Hitboxes,
                z_order: 0,
                entity_id: None,
                seq: 2,
                shape: DrawShape::StrokeRect {
                    rect: RectF32::new(40.0, 40.0, 16.0, 16.0),
                    color: Rgba8::HITBOX,
                    width: 1.0,
                },
            },
        ],
        legend: Vec::new(),
    };

    let mut scene = RenderScene::from_draw_list(&list, None, true);
    assert_eq!(scene.scene_instances.len(), 2);
    assert_eq!(scene.overlay_instances.len(), 1);
    assert_eq!(scene.occluders.len(), 1);
    assert_eq!(scene.lights.len(), 1);
    assert!(scene.apply_material_effect(0, &MaterialEffect::default()));
    assert!(!scene.apply_material_effect(99, &MaterialEffect::default()));
}
