use super::{Rgb8, RgbaImage, generate_auto_collider};

#[test]
fn rgb8_parse_hex_and_distance() {
    let a = Rgb8::parse_hex("#112233").expect("hex");
    let b = Rgb8::parse_hex("#112233ff").expect("hex rgba");
    assert_eq!(a, b);
    assert_eq!(a.to_hex(), "#112233");
    assert_eq!(a.distance_sq(Rgb8::new(0x11, 0x22, 0x35)), 4);
}

#[test]
fn auto_collider_extracts_aabb_and_hull() {
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for y in 1..3 {
        for x in 1..3 {
            let idx = (y * 4 + x) * 4;
            rgba[idx + 3] = 255;
        }
    }
    let img = RgbaImage {
        width: 4,
        height: 4,
        rgba,
    };
    let col = generate_auto_collider(&img, 1, 16, 8).expect("collider");
    assert_eq!(col.aabb.half_width, 1.0);
    assert_eq!(col.aabb.half_height, 1.0);
    assert_eq!(col.vertex_count, 4);
    assert!(!col.simplified);
}
