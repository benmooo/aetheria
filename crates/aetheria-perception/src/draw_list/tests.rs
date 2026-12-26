use super::{DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, RectF32, Rgba8};

#[test]
fn rect_normalizes_negative_zero_and_center() {
    let r = RectF32::new(-0.0, 2.0, 10.0, 6.0);
    assert_eq!(r.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(r.center(), (5.0, 5.0));
    assert!(r.is_finite());
}

#[test]
fn layer_mask_bit_operations() {
    let m = LayerMask::empty()
        .with(LayerMask::TILES)
        .with(LayerMask::SPRITES)
        .without(LayerMask::TILES);
    assert!(!m.contains(LayerMask::TILES));
    assert!(m.contains(LayerMask::SPRITES));
    assert!(LayerMask::ALL.contains(LayerMask::NAVGRID));
}

#[test]
fn draw_list_sorts_canonically() {
    let mut dl = DrawList {
        viewport: RectF32::new(0.0, 0.0, 32.0, 32.0),
        background: Rgba8::BG_SLATE,
        commands: vec![
            DrawCmd {
                layer: DrawLayer::Ids,
                z_order: 0,
                entity_id: None,
                seq: 0,
                shape: DrawShape::Label {
                    x: 1.0,
                    y: 2.0,
                    text: "a".to_string(),
                    color: Rgba8::WHITE,
                    bg: None,
                },
            },
            DrawCmd {
                layer: DrawLayer::Tiles,
                z_order: 0,
                entity_id: None,
                seq: 1,
                shape: DrawShape::FillRect {
                    rect: RectF32::new(0.0, 0.0, 16.0, 16.0),
                    color: Rgba8::FLOOR,
                },
            },
        ],
        legend: Vec::new(),
    };
    dl.sort_canonical();
    assert_eq!(dl.commands[0].layer, DrawLayer::Tiles);
    assert_eq!(dl.commands[1].layer, DrawLayer::Ids);
}
