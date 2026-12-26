use aetheria_perception::{
    VisualDiffError, VisualDiffRegion, VisualDiffReport, diff_frames_with_regions,
};

fn solid_frame(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..(width * height) {
        buf.extend_from_slice(&rgba);
    }
    buf
}

fn set_pixel(buf: &mut [u8], width: u32, x: u32, y: u32, rgba: [u8; 4]) {
    let idx = ((y * width + x) * 4) as usize;
    buf[idx..idx + 4].copy_from_slice(&rgba);
}

#[test]
fn identical_frames_report_no_regions() {
    let frame = solid_frame(16, 16, [40, 80, 120, 255]);
    let report = diff_frames_with_regions(16, 16, &frame, &frame, 0, 4).expect("identical diff");

    assert!(report.identical);
    assert_eq!(report.width, 16);
    assert_eq!(report.height, 16);
    assert_eq!(report.total_pixels, 256);
    assert_eq!(report.changed_pixels, 0);
    assert_eq!(report.changed_pct, 0.0);
    assert!(!report.changed_pct.is_sign_negative());
    assert_eq!(report.max_luma_delta, 0);
    assert_eq!(report.mean_luma_delta, 0.0);
    assert!(report.regions.is_empty());

    let json = serde_json::to_string(&report).expect("serialize report");
    let roundtrip: VisualDiffReport = serde_json::from_str(&json).expect("deserialize report");
    assert_eq!(report, roundtrip);
}

#[test]
fn clusters_separate_regions_sorted_with_tight_bboxes() {
    let width = 32u32;
    let height = 32u32;
    let base = solid_frame(width, height, [10, 10, 10, 255]);
    let mut cand = base.clone();

    // Bottom-right patch spanning two adjacent 8x8 tiles: pixels (22..=25, 21..=23).
    for y in 21..=23 {
        for x in 22..=25 {
            set_pixel(&mut cand, width, x, y, [10, 210, 10, 255]);
        }
    }
    // Top-left single pixel: (2, 3), white vs near-black.
    set_pixel(&mut cand, width, 2, 3, [255, 255, 255, 255]);

    let report = diff_frames_with_regions(width, height, &base, &cand, 5, 8).expect("diff");
    assert!(!report.identical);
    assert_eq!(report.changed_pixels, 13);
    assert_eq!(report.regions.len(), 2);

    // Must be sorted ascending by (y, x): top-left first, bottom-right second.
    assert_eq!(
        report.regions[0],
        VisualDiffRegion {
            x: 2,
            y: 3,
            width: 1,
            height: 1,
            changed_pixels: 1,
            max_luma_delta: 245,
        }
    );
    // Expected Rec.709 delta for (dr=0, dg=200, db=0): (7152 * 200) / 10000 = 143.
    assert_eq!(
        report.regions[1],
        VisualDiffRegion {
            x: 22,
            y: 21,
            width: 4,
            height: 3,
            changed_pixels: 12,
            max_luma_delta: 143,
        }
    );
    assert_eq!(report.max_luma_delta, 245);
    assert!((report.changed_pct - (13.0f32 / 1024.0f32 * 100.0f32)).abs() < 1e-4);
    assert!(report.mean_luma_delta > 0.0);
}

#[test]
fn luma_threshold_filters_subtle_changes_and_detects_alpha_changes() {
    let base = solid_frame(8, 8, [100, 100, 100, 255]);
    let mut cand = base.clone();

    // Blue-only delta of 50 -> Rec.709 luma = (722 * 50) / 10000 = 3.
    set_pixel(&mut cand, 8, 1, 1, [100, 100, 150, 255]);
    let filtered = diff_frames_with_regions(8, 8, &base, &cand, 4, 4).expect("filtered");
    assert!(filtered.identical);
    assert_eq!(filtered.changed_pixels, 0);
    assert_eq!(filtered.max_luma_delta, 3);

    let sensitive = diff_frames_with_regions(8, 8, &base, &cand, 2, 0).expect("tile_size=0 clamps");
    assert!(!sensitive.identical);
    assert_eq!(sensitive.changed_pixels, 1);
    assert_eq!(sensitive.regions[0].x, 1);
    assert_eq!(sensitive.regions[0].y, 1);

    // Pure alpha delta must also be flagged.
    let mut alpha_cand = base.clone();
    set_pixel(&mut alpha_cand, 8, 5, 6, [100, 100, 100, 100]);
    let alpha_report = diff_frames_with_regions(8, 8, &base, &alpha_cand, 10, 2).expect("alpha");
    assert_eq!(alpha_report.changed_pixels, 1);
    assert_eq!(alpha_report.max_luma_delta, 155);
    assert_eq!(alpha_report.regions[0].x, 5);
    assert_eq!(alpha_report.regions[0].y, 6);
}

#[test]
fn validates_dimensions_and_buffer_lengths() {
    assert_eq!(
        diff_frames_with_regions(0, 8, &[], &[], 0, 4),
        Err(VisualDiffError::DimensionMismatch {
            width: 0,
            height: 8
        })
    );

    let good = solid_frame(2, 2, [0, 0, 0, 255]);
    let short = vec![0u8; 12];
    assert_eq!(
        diff_frames_with_regions(2, 2, &short, &good, 0, 2),
        Err(VisualDiffError::BufferLengthMismatch {
            label: "frame_a_rgba",
            expected: 16,
            actual: 12,
        })
    );
    assert_eq!(
        diff_frames_with_regions(2, 2, &good, &short, 0, 2),
        Err(VisualDiffError::BufferLengthMismatch {
            label: "frame_b_rgba",
            expected: 16,
            actual: 12,
        })
    );
}
