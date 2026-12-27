//! Integration tests for the deterministic 2D visibility polygon subsystem.

use aetheria_math::Vec2;
use aetheria_physics::{
    OccluderSegment2D, PhysicsError, VisibilityBounds2D, VisibilityPolygon2D, compute_visibility_2d,
};

fn bounds(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> VisibilityBounds2D {
    VisibilityBounds2D::new(Vec2::new(min_x, min_y), Vec2::new(max_x, max_y))
        .expect("valid test bounds")
}

fn seg(ax: f32, ay: f32, bx: f32, by: f32) -> OccluderSegment2D {
    OccluderSegment2D::new(Vec2::new(ax, ay), Vec2::new(bx, by)).expect("valid test segment")
}

fn bit_signature(poly: &VisibilityPolygon2D) -> Vec<(u32, u32)> {
    poly.vertices()
        .iter()
        .map(|v| (v.x.to_bits(), v.y.to_bits()))
        .collect()
}

fn assert_finite_canonical(poly: &VisibilityPolygon2D) {
    assert!(poly.origin.is_finite());
    assert!(poly.max_radius.is_finite() && poly.max_radius > 0.0);
    for v in poly.vertices() {
        assert!(v.is_finite(), "non-finite vertex {v:?}");
        if v.x == 0.0 {
            assert!(!v.x.is_sign_negative(), "negative zero x");
        }
        if v.y == 0.0 {
            assert!(!v.y.is_sign_negative(), "negative zero y");
        }
    }
}

#[test]
fn rejects_invalid_inputs() {
    let b = bounds(-10.0, -10.0, 10.0, 10.0);
    let origin = Vec2::ZERO;

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = compute_visibility_2d(Vec2::new(bad, 0.0), 5.0, &b, &[]).unwrap_err();
        assert!(matches!(err, PhysicsError::NonFiniteInput { .. }));
        let err = compute_visibility_2d(Vec2::new(0.0, bad), 5.0, &b, &[]).unwrap_err();
        assert!(matches!(err, PhysicsError::NonFiniteInput { .. }));
        let err = compute_visibility_2d(origin, bad, &b, &[]).unwrap_err();
        assert!(matches!(err, PhysicsError::NonFiniteInput { .. }));
    }

    for bad_radius in [0.0, -0.0, -1.0] {
        let err = compute_visibility_2d(origin, bad_radius, &b, &[]).unwrap_err();
        assert!(matches!(err, PhysicsError::InvalidDimension { .. }));
    }

    // Degenerate or inverted bounds.
    let zero_width = VisibilityBounds2D {
        min: Vec2::new(1.0, -1.0),
        max: Vec2::new(1.0, 1.0),
    };
    assert!(matches!(
        compute_visibility_2d(origin, 1.0, &zero_width, &[]),
        Err(PhysicsError::InvalidDimension { .. })
    ));
    let inverted = VisibilityBounds2D {
        min: Vec2::new(2.0, 0.0),
        max: Vec2::new(-2.0, 1.0),
    };
    assert!(matches!(
        compute_visibility_2d(origin, 1.0, &inverted, &[]),
        Err(PhysicsError::InvalidDimension { .. })
    ));
    assert!(matches!(
        VisibilityBounds2D::new(Vec2::new(f32::NAN, 0.0), Vec2::new(1.0, 1.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    assert!(VisibilityBounds2D::new(Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)).is_ok());
    assert!(matches!(
        VisibilityBounds2D::new(Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0)),
        Err(PhysicsError::InvalidDimension { .. })
    ));

    // Zero-length / non-finite segments rejected both at construction and compute.
    assert!(matches!(
        OccluderSegment2D::new(Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)),
        Err(PhysicsError::InvalidDimension { .. })
    ));
    assert!(matches!(
        OccluderSegment2D::new(Vec2::new(f32::INFINITY, 1.0), Vec2::new(1.0, 1.0)),
        Err(PhysicsError::NonFiniteInput { .. })
    ));
    let zero_seg = OccluderSegment2D {
        a: Vec2::new(1.0, 1.0),
        b: Vec2::new(1.0, 1.0),
    };
    assert!(matches!(
        compute_visibility_2d(origin, 5.0, &b, &[zero_seg]),
        Err(PhysicsError::InvalidDimension { .. })
    ));
    let nan_seg = OccluderSegment2D {
        a: Vec2::new(f32::NAN, 1.0),
        b: Vec2::new(1.0, 3.0),
    };
    assert!(matches!(
        compute_visibility_2d(origin, 5.0, &b, &[nan_seg]),
        Err(PhysicsError::NonFiniteInput { .. })
    ));

    // Origin outside bounds is rejected.
    let outside = compute_visibility_2d(Vec2::new(11.0, 0.0), 2.0, &b, &[]).unwrap_err();
    assert!(matches!(outside, PhysicsError::InvalidDimension { .. }));
}

#[test]
fn no_occluders_unclipped_circle_is_deterministic() {
    let b = bounds(-100.0, -100.0, 100.0, 100.0);
    let radius = 10.0_f32;
    let poly = compute_visibility_2d(Vec2::ZERO, radius, &b, &[]).unwrap();

    assert_finite_canonical(&poly);
    assert_eq!(poly.origin, Vec2::ZERO);
    assert_eq!(poly.max_radius, radius);
    assert_eq!(poly.segment_count, 0);
    assert!(poly.rays_cast >= 64);
    assert_eq!(poly.rays_cast as usize, poly.vertex_count());
    assert!(poly.vertex_count() >= 16);

    for v in poly.vertices() {
        let r = v.length();
        assert!(
            (r - radius).abs() <= 1.0e-3,
            "vertex radius {r} != {radius}"
        );
    }

    // 96-gon approximates pi*r^2 to well under 1%.
    let expected = core::f32::consts::PI * radius * radius;
    assert!((poly.area() - expected).abs() < expected * 0.01);
    assert!(poly.contains_point(Vec2::new(5.0, 0.0)));
    assert!(poly.contains_point(Vec2::new(-3.0, 4.0)));
    assert!(!poly.contains_point(Vec2::new(11.0, 0.0)));
    assert!(poly.line_of_sight(Vec2::new(5.0, 5.0)));
    assert!(!poly.line_of_sight(Vec2::new(20.0, 0.0)));

    // Vertices are ordered counter-clockwise by polar angle around origin.
    let mut previous = -1.0_f32;
    for v in poly.vertices() {
        let angle = v.angle();
        let normalized = if angle < 0.0 {
            angle + core::f32::consts::TAU
        } else {
            angle
        };
        assert!(normalized >= previous - 1.0e-3);
        previous = normalized;
    }

    // Bit-identical across repeated calls.
    let again = compute_visibility_2d(Vec2::ZERO, radius, &b, &[]).unwrap();
    assert_eq!(poly, again);
    assert_eq!(bit_signature(&poly), bit_signature(&again));
    assert_eq!(poly.rays_cast, again.rays_cast);
}

#[test]
fn bounds_clip_large_radius_to_box() {
    let b = bounds(-5.0, -3.0, 7.0, 4.0);
    let poly = compute_visibility_2d(Vec2::new(1.0, 0.5), 1000.0, &b, &[]).unwrap();

    assert_finite_canonical(&poly);
    let expected_area = 12.0 * 7.0;
    assert!(poly.area() > 0.0);
    assert!(
        (poly.area() - expected_area).abs() < 0.05,
        "area {}",
        poly.area()
    );
    assert!(poly.vertex_count() >= 4);
    for v in poly.vertices() {
        assert!(v.x >= -5.0 - 1.0e-3 && v.x <= 7.0 + 1.0e-3);
        assert!(v.y >= -3.0 - 1.0e-3 && v.y <= 4.0 + 1.0e-3);
    }
    // Corners are on the boundary and thus contained; outside is not.
    for corner in [
        Vec2::new(-5.0, -3.0),
        Vec2::new(7.0, -3.0),
        Vec2::new(7.0, 4.0),
        Vec2::new(-5.0, 4.0),
    ] {
        assert!(poly.contains_point(corner));
    }
    assert!(poly.contains_point(Vec2::new(1.0, 0.5)));
    assert!(!poly.contains_point(Vec2::new(7.1, 0.0)));
    assert!(!poly.contains_point(Vec2::new(0.0, -3.1)));
}

#[test]
fn single_wall_casts_shadow_and_blocks_line_of_sight() {
    let b = bounds(-20.0, -20.0, 20.0, 20.0);
    let radius = 50.0;
    let wall = seg(5.0, -3.0, 5.0, 3.0);
    let empty = compute_visibility_2d(Vec2::ZERO, radius, &b, &[]).unwrap();
    let poly = compute_visibility_2d(Vec2::ZERO, radius, &b, &[wall]).unwrap();

    assert_finite_canonical(&poly);
    assert_eq!(poly.segment_count, 1);
    assert!(poly.vertex_count() >= 4);
    assert!(poly.area() > 0.0);
    assert!(poly.area() < empty.area() - 1.0);
    assert!(poly.area() <= empty.area() + 1.0e-3);

    assert!(poly.contains_point(Vec2::new(2.0, 0.0)));
    assert!(poly.line_of_sight(Vec2::new(2.0, 0.0)));
    assert!(!poly.contains_point(Vec2::new(10.0, 0.0)));
    assert!(!poly.line_of_sight(Vec2::new(10.0, 0.0)));
    assert!(!poly.contains_point(Vec2::new(15.0, 1.0)));
    // Outside the finite wall's angular span is still visible.
    assert!(poly.line_of_sight(Vec2::new(10.0, 12.0)));
    assert!(poly.contains_point(Vec2::new(2.0, 10.0)));
    // Points immediately behind the wall and in the umbra are blocked.
    assert!(!poly.line_of_sight(Vec2::new(5.5, 0.0)));
    assert!(poly.line_of_sight(Vec2::new(4.0, 0.0)));

    // Segment behind the origin blocks only the -X side, not the +X target.
    let behind = seg(-5.0, -3.0, -5.0, 3.0);
    let poly_behind = compute_visibility_2d(Vec2::ZERO, radius, &b, &[behind]).unwrap();
    assert!(poly_behind.line_of_sight(Vec2::new(10.0, 0.0)));
    assert!(!poly_behind.line_of_sight(Vec2::new(-10.0, 0.0)));
    assert!(poly_behind.area() < empty.area() - 1.0);
    assert!((poly_behind.area() - poly.area()).abs() < 1.0e-2);

    let again = compute_visibility_2d(Vec2::ZERO, radius, &b, &[wall]).unwrap();
    assert_eq!(poly, again);
    assert_eq!(bit_signature(&poly), bit_signature(&again));
}

#[test]
fn partial_enclosure_room_with_gap() {
    let b = bounds(-20.0, -20.0, 20.0, 20.0);
    let walls = [
        seg(-4.0, 4.0, 4.0, 4.0),
        seg(-4.0, -4.0, 4.0, -4.0),
        seg(-4.0, -4.0, -4.0, 4.0),
        seg(4.0, -4.0, 4.0, -1.0),
        seg(4.0, 1.0, 4.0, 4.0),
    ];
    let poly = compute_visibility_2d(Vec2::ZERO, 100.0, &b, &walls).unwrap();

    assert_finite_canonical(&poly);
    assert_eq!(poly.segment_count, 5);
    assert!(poly.area() > 0.0 && poly.area() < 1600.0);
    assert!(poly.vertex_count() >= 8);

    // Looking through the right-hand doorway (y in [-1, 1] at x = 4) is visible.
    assert!(poly.line_of_sight(Vec2::new(10.0, 0.0)));
    assert!(poly.contains_point(Vec2::new(10.0, 0.5)));
    // The solid parts of the right wall block the view.
    assert!(!poly.line_of_sight(Vec2::new(10.0, 3.0)));
    assert!(!poly.contains_point(Vec2::new(4.5, 2.0)));
    // Left, top, and bottom walls block outward sight.
    assert!(!poly.line_of_sight(Vec2::new(-10.0, 0.0)));
    assert!(!poly.line_of_sight(Vec2::new(0.0, 10.0)));
    assert!(!poly.line_of_sight(Vec2::new(0.0, -10.0)));
    assert!(poly.contains_point(Vec2::new(1.0, 1.0)));

    let again = compute_visibility_2d(Vec2::ZERO, 100.0, &b, &walls).unwrap();
    assert_eq!(bit_signature(&poly), bit_signature(&again));
}

#[test]
fn crossing_segments_pick_nearest_intersection_deterministically() {
    let b = bounds(-20.0, -20.0, 20.0, 20.0);
    let segments = [
        seg(2.0, -2.0, 5.0, 5.0),
        seg(2.0, 2.0, 5.0, -5.0),
        // Overlapping/collinear duplicate wall further out to test tie-breaks.
        seg(2.0, -2.0, 5.0, 5.0),
        seg(8.0, -8.0, 8.0, 8.0),
    ];
    let poly = compute_visibility_2d(Vec2::ZERO, 12.0, &b, &segments).unwrap();

    assert_finite_canonical(&poly);
    assert_eq!(poly.segment_count, 4);
    assert!(poly.area().is_finite() && poly.area() > 0.0);
    assert!(poly.vertex_count() >= 4);

    // The two diagonal walls cross at (20/7, 0) ≈ (2.857, 0), blocking +X there.
    assert!(!poly.line_of_sight(Vec2::new(6.0, 0.0)));
    assert!(!poly.contains_point(Vec2::new(4.0, 0.0)));
    // Looking upward between the arms remains visible to near the horizon.
    assert!(poly.contains_point(Vec2::new(0.0, 3.0)));
    assert!(!poly.line_of_sight(Vec2::new(8.0, 0.0)));
    assert!(!poly.line_of_sight(Vec2::new(10.0, 0.0)));

    // Near the crossing point, the nearest of the two crossing segments bounds the ray.
    let mut min_hit = f32::INFINITY;
    for v in poly.vertices() {
        if v.y.abs() < 1.0e-2 && v.x > 0.0 {
            min_hit = min_hit.min(v.x);
        }
    }
    assert!(min_hit.is_finite());
    assert!(
        (min_hit - 20.0 / 7.0).abs() < 0.05,
        "nearest crossing vertex {min_hit}"
    );

    let again = compute_visibility_2d(Vec2::ZERO, 12.0, &b, &segments).unwrap();
    assert_eq!(poly, again);
    assert_eq!(bit_signature(&poly), bit_signature(&again));
}

#[test]
fn near_origin_wall_blocks_and_aligned_segment_remains_valid() {
    let b = bounds(-10.0, -10.0, 10.0, 10.0);

    // Wall very close to the observer still blocks points behind it.
    let near = seg(0.01, -1.0, 0.01, 1.0);
    let poly = compute_visibility_2d(Vec2::ZERO, 5.0, &b, &[near]).unwrap();
    assert_finite_canonical(&poly);
    assert!(poly.area() > 0.0);
    assert!(poly.line_of_sight(Vec2::new(0.005, 0.0)));
    assert!(!poly.line_of_sight(Vec2::new(1.0, 0.0)));
    assert!(!poly.contains_point(Vec2::new(2.0, 0.2)));

    // A segment with an endpoint exactly at the origin must not panic or degenerate.
    let touching = seg(0.0, 0.0, 5.0, 0.0);
    let poly_touch = compute_visibility_2d(Vec2::ZERO, 5.0, &b, &[touching]).unwrap();
    assert_finite_canonical(&poly_touch);
    assert!(poly_touch.area() > 0.0);
    assert!(poly_touch.vertex_count() >= 3);

    // Segment passing through the origin: rays start on the segment, ignore t <= eps.
    let through = seg(-3.0, -3.0, 3.0, 3.0);
    let poly_through = compute_visibility_2d(Vec2::ZERO, 5.0, &b, &[through]).unwrap();
    assert_finite_canonical(&poly_through);
    assert!(poly_through.area() > 0.0);
    assert!(poly_through.vertex_count() >= 3);
}

#[test]
fn clipping_near_bounds_edges() {
    let b = bounds(-10.0, -10.0, 10.0, 10.0);

    // Origin 1 unit from the right edge with radius 5: circle clipped on +X.
    let poly = compute_visibility_2d(Vec2::new(9.0, 0.0), 5.0, &b, &[]).unwrap();
    assert_finite_canonical(&poly);
    for v in poly.vertices() {
        assert!(v.x <= 10.0 + 1.0e-3);
        assert!(v.x >= -10.0 - 1.0e-3);
        assert!(v.y >= -10.0 - 1.0e-3 && v.y <= 10.0 + 1.0e-3);
    }
    let full_circle = core::f32::consts::PI * 25.0;
    assert!(poly.area() > full_circle * 0.5);
    assert!(poly.area() < full_circle * 0.8);
    assert!(poly.contains_point(Vec2::new(10.0, 0.0)));
    assert!(!poly.contains_point(Vec2::new(10.5, 0.0)));
    assert!(!poly.contains_point(Vec2::new(9.0, 6.0)));
    assert!(poly.contains_point(Vec2::new(5.0, 0.0)));

    // Origin near a corner: clipped on both axes, still positive finite area.
    let corner = compute_visibility_2d(Vec2::new(9.0, 9.0), 5.0, &b, &[]).unwrap();
    assert_finite_canonical(&corner);
    assert!(corner.area() > 0.0);
    assert!(corner.area() < full_circle);
    assert!(corner.contains_point(Vec2::new(10.0, 10.0)));
    assert!(!corner.contains_point(Vec2::new(10.5, 9.0)));
    assert!(!corner.contains_point(Vec2::new(9.0, 10.5)));

    // Origin exactly on the boundary is accepted.
    let on_edge = compute_visibility_2d(Vec2::new(10.0, 0.0), 2.0, &b, &[]).unwrap();
    assert_finite_canonical(&on_edge);
    assert!(on_edge.vertex_count() >= 3);
    assert!(on_edge.area() > 0.0);
    assert!(!on_edge.contains_point(Vec2::new(10.5, 0.0)));
}
