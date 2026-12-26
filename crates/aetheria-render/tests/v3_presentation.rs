use aetheria_render::{
    AnimationTrack, ColorGradingConfig, Keyframe, RenderSortKey, ScreenTransition,
    ScreenTransitionKind, SortableDrawItem, TimelinePlayer, TrackInterp, sort_and_batch_draws,
};

#[test]
fn sort_key_ordering_and_pack_u64_are_monotonic() {
    let keys = [
        RenderSortKey::new(-2048, -100_000, 0, 0, 0),
        RenderSortKey::new(-1, 0, 1, 2, 0),
        RenderSortKey::new(0, -500, 10, 10, 1),
        RenderSortKey::new(0, 100, 1, 1, 0),
        RenderSortKey::new(0, 100, 1, 1, 2),
        RenderSortKey::new(0, 100, 1, 2, 0),
        RenderSortKey::new(0, 100, 2, 0, 0),
        RenderSortKey::new(10, 200_000, 500, 700, 15),
        RenderSortKey::new(2047, 2_000_000, 8191, 8191, 15),
    ];

    for pair in keys.windows(2) {
        assert!(pair[0] < pair[1], "expected {:?} < {:?}", pair[0], pair[1]);
        assert!(
            pair[0].pack_u64() < pair[1].pack_u64(),
            "expected pack_u64 {:?} < {:?}",
            pair[0],
            pair[1]
        );
    }

    // Out-of-pack-range keys still order losslessly via Ord and pack monotonically.
    let hi_a = RenderSortKey::new(0, 0, 9000, 1, 0);
    let hi_b = RenderSortKey::new(0, 0, 10000, 1, 0);
    assert!(hi_a < hi_b);
    assert!(hi_a.pack_u64() <= hi_b.pack_u64());
}

#[test]
fn sort_and_batch_draws_preserves_stability_and_merges_contiguous_state() {
    let items = vec![
        // Layer 1 item placed first to verify layer sorting.
        SortableDrawItem::new(RenderSortKey::new(1, 0, 1, 1, 0), "fg"),
        // Layer 0, same state (1, 2, 0), different y values, with duplicate y to verify stability.
        SortableDrawItem::new(RenderSortKey::new(0, 300, 1, 2, 0), "y300_a"),
        SortableDrawItem::new(RenderSortKey::new(0, 100, 1, 2, 0), "y100_a"),
        SortableDrawItem::new(RenderSortKey::new(0, 100, 1, 2, 0), "y100_b"),
        // Interrupting texture in between y=100 and y=300 splits batch cleanly.
        SortableDrawItem::new(RenderSortKey::new(0, 200, 1, 9, 0), "y200_other_tex"),
        // Second identical y=200 other_tex merges with previous.
        SortableDrawItem::new(RenderSortKey::new(0, 200, 1, 9, 0), "y200_other_tex_2"),
        // Back to original state at y=300 -> new batch after state break.
        SortableDrawItem::new(RenderSortKey::new(0, 300, 1, 2, 0), "y300_b"),
    ];

    let (batches, report) = sort_and_batch_draws(items);
    assert_eq!(report.input_count, 7);
    assert_eq!(report.batch_count, 4);
    assert_eq!(report.state_switches_saved, 3);

    assert_eq!(batches[0].layer, 0);
    assert_eq!(batches[0].texture_id, 2);
    assert_eq!(batches[0].items, vec!["y100_a", "y100_b"]);

    assert_eq!(batches[1].layer, 0);
    assert_eq!(batches[1].texture_id, 9);
    assert_eq!(batches[1].items, vec!["y200_other_tex", "y200_other_tex_2"]);

    assert_eq!(batches[2].layer, 0);
    assert_eq!(batches[2].texture_id, 2);
    assert_eq!(batches[2].items, vec!["y300_a", "y300_b"]);

    assert_eq!(batches[3].layer, 1);
    assert_eq!(batches[3].items, vec!["fg"]);

    // Empty input edge case.
    let (empty, empty_report) = sort_and_batch_draws::<&str>(Vec::new());
    assert!(empty.is_empty());
    assert_eq!(empty_report.input_count, 0);
    assert_eq!(empty_report.batch_count, 0);
    assert_eq!(empty_report.state_switches_saved, 0);
}

#[test]
fn color_grading_sanitization_identity_and_parity_vectors() {
    let default_cfg = ColorGradingConfig::default();
    let sample = [0.25_f32, 0.5, 0.75];
    assert_eq!(default_cfg.apply_rgb(sample), sample);

    // Non-finite and out-of-range values sanitize safely.
    let dirty = ColorGradingConfig {
        exposure_ev: f32::NAN,
        contrast: 99.0,
        saturation: -3.0,
        tint_rgb: [f32::INFINITY, -1.0, 10.0],
        vignette_strength: 2.0,
        chromatic_aberration: 1.0,
    };
    let clean = dirty.sanitized();
    assert_eq!(clean.exposure_ev, 0.0);
    assert_eq!(clean.contrast, 4.0);
    assert_eq!(clean.saturation, 0.0);
    assert_eq!(clean.tint_rgb, [1.0, 0.0, 4.0]);
    assert_eq!(clean.vignette_strength, 1.0);
    assert_eq!(clean.chromatic_aberration, 0.1);

    // Exact shared parity vector mirrored in viewer/src/engine/__tests__/v3Presentation.test.ts.
    let graded_cfg = ColorGradingConfig {
        exposure_ev: 1.0,
        contrast: 1.2,
        saturation: 0.5,
        tint_rgb: [1.0, 0.9, 0.8],
        vignette_strength: 0.25,
        chromatic_aberration: 0.005,
    };
    let out = graded_cfg.apply_rgb([0.2, 0.3, 0.4]);
    let expected = [0.450_473_6, 0.534_473_6, 0.594_473_6];
    for i in 0..3 {
        assert!(
            (out[i] - expected[i]).abs() < 1e-5,
            "channel {i}: got {}, expected {}",
            out[i],
            expected[i]
        );
    }

    // Zero saturation yields uniform luminance across all RGB channels.
    let mono = ColorGradingConfig {
        saturation: 0.0,
        ..ColorGradingConfig::default()
    }
    .apply_rgb([0.8, 0.4, 0.2]);
    assert!((mono[0] - mono[1]).abs() < 1e-6);
    assert!((mono[1] - mono[2]).abs() < 1e-6);
}

#[test]
fn screen_transition_alpha_parity_vectors() {
    let fade = ScreenTransition::new(ScreenTransitionKind::Fade, 0.5, [0.0, 0.0, 0.0, 0.8]);
    assert!((fade.alpha_at(0.25, 0.75) - 0.4).abs() < 1e-6);

    let wipe_l = ScreenTransition::new(ScreenTransitionKind::WipeLeft, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((wipe_l.alpha_at(0.0, 0.5) - 1.0).abs() < 1e-6);
    assert!((wipe_l.alpha_at(0.5, 0.5) - 0.5).abs() < 1e-6);
    assert!((wipe_l.alpha_at(1.0, 0.5) - 0.0).abs() < 1e-6);

    let wipe_r = ScreenTransition::new(ScreenTransitionKind::WipeRight, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((wipe_r.alpha_at(0.0, 0.5) - 0.0).abs() < 1e-6);
    assert!((wipe_r.alpha_at(0.5, 0.5) - 0.5).abs() < 1e-6);
    assert!((wipe_r.alpha_at(1.0, 0.5) - 1.0).abs() < 1e-6);

    let iris = ScreenTransition::new(ScreenTransitionKind::Iris, 0.5, [0.0, 0.0, 0.0, 1.0]);
    assert!((iris.alpha_at(0.5, 0.5) - 0.0).abs() < 1e-6);
    assert!((iris.alpha_at(0.0, 0.0) - 1.0).abs() < 1e-6);
    assert!((iris.alpha_at(1.0, 1.0) - 1.0).abs() < 1e-6);

    // Boundary progress clamps.
    let closed = ScreenTransition::new(ScreenTransitionKind::Iris, 1.5, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(closed.alpha_at(0.5, 0.5), 1.0);
    let open = ScreenTransition::new(ScreenTransitionKind::Iris, -0.5, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(open.alpha_at(0.0, 0.0), 0.0);
}

#[test]
fn animation_track_interpolation_and_looping_events() {
    // Out-of-order keyframes are sorted stably by AnimationTrack::new.
    let track = AnimationTrack::new(
        "opacity",
        60,
        true,
        vec![
            Keyframe::new(60, 0.0, TrackInterp::Linear),
            Keyframe::new(0, 0.0, TrackInterp::Step).with_event("loop_start"),
            Keyframe::new(20, 1.0, TrackInterp::CubicBezier { c1: 0.0, c2: 1.0 })
                .with_event("flash_on"),
            Keyframe::new(40, 0.0, TrackInterp::Linear).with_event("flash_off"),
        ],
    );

    assert_eq!(track.sample_at(0), 0.0);
    assert_eq!(track.sample_at(10), 0.0); // Step holds 0.0
    assert_eq!(track.sample_at(20), 1.0);
    // Smoothstep cubic bezier midpoint between 1.0 and 0.0 is 0.5.
    assert!((track.sample_at(30) - 0.5).abs() < 1e-6);
    // Cubic bezier at u=0.25: 3*0.75*0.0625 + 0.015625 = 0.15625 -> 1.0 - 0.15625 = 0.84375.
    assert!((track.sample_at(25) - 0.84375).abs() < 1e-6);
    assert_eq!(track.sample_at(60), 0.0); // Wraps to tick 0

    // Events across wrap boundary (50 -> 65 wraps 50..60 then 0..5).
    assert_eq!(track.events_between(50, 65), vec!["loop_start"]);
    assert_eq!(track.events_between(15, 45), vec!["flash_on", "flash_off"]);
    assert_eq!(track.events_between(0, 20), vec!["flash_on"]);
    assert_eq!(track.events_between(60, 70), Vec::<String>::new());
    // Exact boundary wrap (50 -> 60 hits tick 0 of next cycle).
    assert_eq!(track.events_between(50, 60), vec!["loop_start"]);
    // Full span wrapping once fires every event exactly once in chronological order.
    assert_eq!(
        track.events_between(20, 80),
        vec!["flash_off", "loop_start", "flash_on"]
    );
}

#[test]
fn timeline_player_steps_deterministically_in_btree_order() {
    let mut player = TimelinePlayer::new();
    player.insert_track(AnimationTrack::new(
        "z_track",
        40,
        false,
        vec![
            Keyframe::new(0, 0.0, TrackInterp::Linear),
            Keyframe::new(10, 10.0, TrackInterp::Linear).with_event("z_hit"),
            Keyframe::new(20, 20.0, TrackInterp::Linear),
        ],
    ));
    player.insert_track(AnimationTrack::new(
        "a_track",
        40,
        false,
        vec![
            Keyframe::new(0, 100.0, TrackInterp::Linear),
            Keyframe::new(10, 50.0, TrackInterp::Linear).with_event("a_hit"),
        ],
    ));

    let events = player.step(10);
    assert_eq!(
        events,
        vec![
            ("a_track".to_owned(), "a_hit".to_owned()),
            ("z_track".to_owned(), "z_hit".to_owned()),
        ]
    );
    assert_eq!(player.sample("a_track"), Some(50.0));
    assert_eq!(player.sample("z_track"), Some(10.0));
    assert_eq!(player.sample("missing"), None);

    // Pause stops tick advancement and event emission.
    player.pause();
    assert!(player.step(10).is_empty());
    assert_eq!(player.current_tick, 10);

    // Seek jumps without emitting intermediate events.
    player.play();
    player.seek(25);
    assert_eq!(player.sample("z_track"), Some(20.0));
    assert!(player.step(5).is_empty());
}
