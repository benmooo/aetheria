use aetheria_math::DT_SECS;

use super::*;

#[test]
fn config_validation_and_reachability_bounds() {
    let cfg = PlatformerConfig::default();
    assert!(cfg.validate().is_ok());
    assert!(cfg.max_jump_height() > 0.0);
    assert!(cfg.max_jump_distance() > 0.0);

    let mut invalid = cfg;
    invalid.jump_cut_multiplier = 1.5;
    assert!(invalid.validate().is_err());
}

#[test]
fn coyote_jump_and_jump_cut_behave_deterministically() {
    let cfg = PlatformerConfig::default();
    let mut state = PlatformerBodyState::default();

    // Stand on ground for one tick to arm coyote time.
    let grounded = PlatformerContacts {
        on_ground: true,
        ..Default::default()
    };
    let _ = step_platformer_body(
        &cfg,
        &mut state,
        PlatformerInput::default(),
        grounded,
        DT_SECS,
    );
    assert_eq!(state.coyote_ticks, cfg.coyote_ticks);

    // Step off ledge and trigger jump within coyote window.
    let airborne = PlatformerContacts::default();
    let jump_out = step_platformer_body(
        &cfg,
        &mut state,
        PlatformerInput {
            jump_held: true,
            jump_just_pressed: true,
            ..Default::default()
        },
        airborne,
        DT_SECS,
    );
    assert!(jump_out.jumped);
    assert!(jump_out.velocity.y < 0.0);

    // Release jump early to verify variable jump cut.
    let cut_out = step_platformer_body(
        &cfg,
        &mut state,
        PlatformerInput {
            jump_held: false,
            ..Default::default()
        },
        airborne,
        DT_SECS,
    );
    assert!(cut_out.jump_cut);
}

#[test]
fn one_way_ledge_and_moving_platform_step() {
    let ledge = OneWayLedge {
        id: "l1".to_owned(),
        x: 0.0,
        y: 100.0,
        width: 50.0,
    };
    assert_eq!(
        ledge.check_landing(10.0, 20.0, 98.0, 102.0, false, 0.5),
        Some(100.0)
    );
    assert_eq!(
        ledge.check_landing(10.0, 20.0, 98.0, 102.0, true, 0.5),
        None
    );

    let mut plat = MovingPlatform::new(
        "p1",
        16.0,
        4.0,
        vec![
            PlatformWaypoint {
                x: 0.0,
                y: 0.0,
                wait_ticks: 0,
            },
            PlatformWaypoint {
                x: 60.0,
                y: 0.0,
                wait_ticks: 0,
            },
        ],
        60.0,
        true,
        true,
    );
    let delta = step_moving_platform(&mut plat, 0.5);
    assert!((delta.x - 30.0).abs() < 1e-4);
    assert_eq!(plat.left_x(), 14.0);
    assert_eq!(plat.right_x(), 46.0);
}
