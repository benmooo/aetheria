use aetheria_gameplay::{
    ActionGesture, ActionGestureConfig, ActionGestureEvent, ActionGestureKind, CoyoteTimer,
    InputBuffer,
};
use aetheria_math::Tick;

fn actions(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn input_buffer_consume_within_window_and_exact_boundary() {
    let mut buffer = InputBuffer::new(5);
    assert_eq!(buffer.window_ticks(), 5);
    assert!(buffer.is_empty());

    buffer.buffer_action("jump", Tick::new(10));
    assert_eq!(buffer.len(), 1);
    assert_eq!(buffer.peek("jump", Tick::new(10)), Some(Tick::new(10)));
    assert!(buffer.is_buffered("jump", Tick::new(15)));

    // Exact boundary: age == window_ticks is still valid.
    assert!(buffer.consume("jump", Tick::new(15)));
    assert!(!buffer.consume("jump", Tick::new(15)));
    assert!(!buffer.is_buffered("jump", Tick::new(15)));
    assert!(buffer.is_empty());

    // One tick past the window is expired.
    buffer.buffer_action("jump", Tick::new(20));
    assert!(!buffer.is_buffered("jump", Tick::new(26)));
    assert!(!buffer.consume("jump", Tick::new(26)));

    // A zero-tick window only accepts same-tick consumption.
    let mut instant = InputBuffer::new(0);
    instant.buffer_action("dash", Tick::new(7));
    assert!(instant.is_buffered("dash", Tick::new(7)));
    assert!(!instant.is_buffered("dash", Tick::new(8)));
    // Failed consume discards the expired entry for that action.
    assert!(!instant.consume("dash", Tick::new(8)));
    assert!(instant.is_empty());
    instant.buffer_action("dash", Tick::new(7));
    assert!(instant.consume("dash", Tick::new(7)));
}

#[test]
fn input_buffer_multiple_presses_prune_and_independent_actions() {
    let mut buffer = InputBuffer::with_capacity(4, 8);
    assert_eq!(buffer.max_entries(), 8);

    buffer.buffer_action("jump", Tick::new(1));
    buffer.buffer_action("jump", Tick::new(2));
    buffer.buffer_action("dash", Tick::new(5));
    assert_eq!(buffer.len(), 3);
    assert_eq!(buffer.len_for("jump"), 2);
    assert_eq!(buffer.len_for("dash"), 1);

    // Latest valid press wins and is removed first.
    assert_eq!(buffer.peek("jump", Tick::new(3)), Some(Tick::new(2)));
    assert!(buffer.consume("jump", Tick::new(3)));
    assert_eq!(buffer.peek("jump", Tick::new(3)), Some(Tick::new(1)));
    assert!(buffer.consume("jump", Tick::new(3)));
    assert!(!buffer.consume("jump", Tick::new(3)));
    assert_eq!(buffer.len_for("jump"), 0);
    assert_eq!(buffer.len_for("dash"), 1);

    // Prune removes expired presses only.
    buffer.buffer_action("jump", Tick::new(10));
    buffer.buffer_action("dash", Tick::new(11));
    // At tick 15: jump age 5 > 4 (expired), dash age 4 == 4 (valid).
    assert_eq!(buffer.prune(Tick::new(15)), 1);
    assert!(!buffer.is_buffered("jump", Tick::new(15)));
    assert!(buffer.is_buffered("dash", Tick::new(15)));
    assert_eq!(buffer.len(), 1);

    // Saturating arithmetic at u64::MAX must not overflow.
    assert_eq!(buffer.prune(Tick::new(u64::MAX)), 1);
    assert!(buffer.is_empty());
    buffer.buffer_action("jump", Tick::new(u64::MAX));
    assert!(buffer.consume("jump", Tick::new(u64::MAX)));
}

#[test]
fn input_buffer_capacity_eviction_and_duplicate_press_are_deterministic() {
    let mut buffer = InputBuffer::with_capacity(10, 2);
    buffer.buffer_action("b", Tick::new(1));
    buffer.buffer_action("a", Tick::new(1));
    assert_eq!(buffer.len(), 2);

    // Capacity is full: evict oldest tick; tie on tick breaks by smallest name.
    buffer.buffer_action("c", Tick::new(2));
    assert_eq!(buffer.len(), 2);
    assert!(!buffer.is_buffered("a", Tick::new(2)));
    assert!(buffer.is_buffered("b", Tick::new(2)));
    assert!(buffer.is_buffered("c", Tick::new(2)));

    // Oldest tick is evicted before newer ones.
    buffer.buffer_action("d", Tick::new(3));
    assert!(!buffer.is_buffered("b", Tick::new(3)));
    assert!(buffer.is_buffered("c", Tick::new(3)));
    assert!(buffer.is_buffered("d", Tick::new(3)));

    // Recording the same action twice at the same tick is a no-op.
    let mut duplicates = InputBuffer::with_capacity(5, 4);
    duplicates.buffer_action("jump", Tick::new(4));
    duplicates.buffer_action("jump", Tick::new(4));
    assert_eq!(duplicates.len(), 1);
    assert!(duplicates.consume("jump", Tick::new(4)));
    assert!(!duplicates.consume("jump", Tick::new(4)));

    // Zero capacity is clamped to one entry so the newest press survives.
    let mut tiny = InputBuffer::with_capacity(5, 0);
    assert_eq!(tiny.max_entries(), 1);
    tiny.buffer_action("a", Tick::new(1));
    tiny.buffer_action("b", Tick::new(2));
    assert_eq!(tiny.len(), 1);
    assert!(!tiny.is_buffered("a", Tick::new(2)));
    assert!(tiny.is_buffered("b", Tick::new(2)));
}

#[test]
fn input_buffer_snapshot_roundtrip_and_clear() {
    let mut buffer = InputBuffer::new(6);
    buffer.buffer_action("jump", Tick::new(3));
    buffer.buffer_action("attack", Tick::new(4));

    let encoded = serde_json::to_string(&buffer).unwrap();
    let mut decoded: InputBuffer = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, buffer);
    assert!(decoded.consume("jump", Tick::new(9)));
    assert_eq!(buffer.len(), 2);

    buffer.clear();
    assert!(buffer.is_empty());
    assert_eq!(buffer.len(), 0);
    assert!(!buffer.is_buffered("attack", Tick::new(4)));
}

#[test]
fn coyote_timer_grounded_window_expiry_and_consumption() {
    let mut timer = CoyoteTimer::new(5);
    assert_eq!(timer.coyote_ticks(), 5);
    assert!(!timer.grounded());
    assert!(!timer.can_jump(Tick::new(0)));
    assert_eq!(timer.ticks_since_grounded(Tick::new(0)), None);
    assert!(!timer.try_jump(Tick::new(0)));

    // Grounded baseline allows a jump, which consumes the opportunity.
    timer.on_grounded(Tick::new(10));
    assert!(timer.grounded());
    assert_eq!(timer.ticks_since_grounded(Tick::new(10)), Some(0));
    assert!(timer.can_jump(Tick::new(10)));
    assert!(timer.try_jump(Tick::new(10)));
    assert!(!timer.grounded());
    assert!(!timer.can_jump(Tick::new(10)));
    assert!(!timer.try_jump(Tick::new(10)));
    assert!(!timer.can_jump(Tick::new(11)));

    // Leaving ground keeps an inclusive window from the last grounded tick.
    timer.on_grounded(Tick::new(20));
    timer.update_grounded(false, Tick::new(20));
    assert!(!timer.grounded());
    assert_eq!(timer.ticks_since_grounded(Tick::new(20)), Some(0));
    assert_eq!(timer.ticks_since_grounded(Tick::new(25)), Some(5));
    assert!(timer.is_coyote_window_open(Tick::new(25)));
    assert!(timer.can_jump(Tick::new(25)));
    // Exact expiration: age 6 > coyote_ticks 5.
    assert_eq!(timer.ticks_since_grounded(Tick::new(26)), Some(6));
    assert!(!timer.is_coyote_window_open(Tick::new(26)));
    assert!(!timer.can_jump(Tick::new(26)));

    // try_jump inside the window succeeds once, then stays closed.
    assert!(timer.try_jump(Tick::new(24)));
    assert!(!timer.grounded());
    assert!(!timer.try_jump(Tick::new(24)));
    assert!(!timer.can_jump(Tick::new(24)));
    assert!(!timer.is_coyote_window_open(Tick::new(24)));
}

#[test]
fn coyote_timer_regrounding_refresh_invalidate_and_reset() {
    let mut timer = CoyoteTimer::new(5);
    timer.update_grounded(true, Tick::new(5));
    timer.update_grounded(false, Tick::new(6));
    assert_eq!(timer.ticks_since_grounded(Tick::new(10)), Some(5));
    assert!(timer.can_jump(Tick::new(10)));
    assert!(!timer.can_jump(Tick::new(11)));

    // Re-grounding at a later tick refreshes the window.
    timer.update_grounded(true, Tick::new(12));
    assert!(timer.grounded());
    assert_eq!(timer.ticks_since_grounded(Tick::new(12)), Some(0));
    timer.update_grounded(false, Tick::new(12));
    assert!(timer.can_jump(Tick::new(17)));
    assert!(!timer.can_jump(Tick::new(18)));
    assert!(timer.consume(Tick::new(17)));
    assert!(!timer.can_jump(Tick::new(17)));

    // Landing after a consumed jump re-arms the timer.
    timer.update_grounded(true, Tick::new(18));
    assert!(timer.can_jump(Tick::new(18)));
    assert!(timer.try_jump(Tick::new(18)));

    // Invalidate closes the window without reporting a jump.
    timer.update_grounded(true, Tick::new(20));
    timer.invalidate();
    assert!(!timer.grounded());
    assert!(!timer.can_jump(Tick::new(20)));
    assert!(!timer.try_jump(Tick::new(20)));
    timer.update_grounded(true, Tick::new(21));
    assert!(timer.can_jump(Tick::new(21)));

    // Reset returns to the never-grounded state.
    timer.reset();
    assert!(!timer.grounded());
    assert_eq!(timer.ticks_since_grounded(Tick::new(21)), None);
    assert!(!timer.can_jump(Tick::new(21)));

    // Zero-tick window only allows the leaving tick itself.
    let mut zero = CoyoteTimer::new(0);
    zero.update_grounded(true, Tick::new(3));
    zero.update_grounded(false, Tick::new(3));
    assert!(zero.can_jump(Tick::new(3)));
    assert!(!zero.can_jump(Tick::new(4)));

    // Saturating tick arithmetic at u64::MAX.
    let mut saturated = CoyoteTimer::new(0);
    saturated.on_grounded(Tick::new(u64::MAX));
    assert_eq!(saturated.ticks_since_grounded(Tick::new(u64::MAX)), Some(0));
    saturated.update_grounded(false, Tick::new(u64::MAX));
    assert!(saturated.can_jump(Tick::new(u64::MAX)));
}

#[test]
fn action_gesture_tap_hold_and_config_validation() {
    let config = ActionGestureConfig {
        hold_ticks: 5,
        tap_max_ticks: 3,
        double_tap_window_ticks: 5,
        chord_window_ticks: 0,
    };
    let mut gesture = ActionGesture::new(config).unwrap();
    assert_eq!(gesture.config(), &config);

    // Tap: press at 1, release at 3 => duration 2 <= tap_max_ticks 3.
    assert!(gesture.step(&actions(&["jump"]), Tick::new(1)).is_empty());
    assert!(gesture.step(&actions(&["jump"]), Tick::new(2)).is_empty());
    assert_eq!(
        gesture.step(&[], Tick::new(3)),
        vec![ActionGestureEvent {
            action: "jump".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(3),
            partner: None,
        }]
    );

    // Tap exact boundary: duration == tap_max_ticks is a tap.
    gesture.step(&actions(&["jump"]), Tick::new(10));
    assert_eq!(
        gesture.step(&[], Tick::new(13)),
        vec![ActionGestureEvent {
            action: "jump".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(13),
            partner: None,
        }]
    );
    // One tick over tap_max_ticks is not a tap.
    gesture.step(&actions(&["jump"]), Tick::new(20));
    assert!(gesture.step(&[], Tick::new(24)).is_empty());

    // Hold: threshold crossing emits exactly once; release does not emit a tap.
    assert!(
        gesture
            .step(&actions(&["attack"]), Tick::new(30))
            .is_empty()
    );
    assert!(
        gesture
            .step(&actions(&["attack"]), Tick::new(34))
            .is_empty()
    );
    assert_eq!(
        gesture.step(&actions(&["attack"]), Tick::new(35)),
        vec![ActionGestureEvent {
            action: "attack".to_string(),
            kind: ActionGestureKind::Hold,
            tick: Tick::new(35),
            partner: None,
        }]
    );
    assert!(
        gesture
            .step(&actions(&["attack"]), Tick::new(36))
            .is_empty()
    );
    assert!(gesture.step(&[], Tick::new(37)).is_empty());

    // Invalid configuration is rejected.
    let invalid = ActionGestureConfig {
        hold_ticks: 0,
        ..ActionGestureConfig::default()
    };
    assert!(ActionGesture::new(invalid).is_err());
}

#[test]
fn action_gesture_double_tap_inside_and_outside_window() {
    let mut gesture = ActionGesture::new(ActionGestureConfig {
        hold_ticks: 20,
        tap_max_ticks: 4,
        double_tap_window_ticks: 5,
        chord_window_ticks: 0,
    })
    .unwrap();

    // First tap releases at tick 2.
    gesture.step(&actions(&["dash"]), Tick::new(1));
    let first = gesture.step(&[], Tick::new(2));
    assert_eq!(
        first,
        vec![ActionGestureEvent {
            action: "dash".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(2),
            partner: None,
        }]
    );

    // Second tap releases at tick 7: delta 5 == window, emits Tap + DoubleTap.
    gesture.step(&actions(&["dash"]), Tick::new(5));
    let second = gesture.step(&[], Tick::new(7));
    assert_eq!(
        second,
        vec![
            ActionGestureEvent {
                action: "dash".to_string(),
                kind: ActionGestureKind::Tap,
                tick: Tick::new(7),
                partner: None,
            },
            ActionGestureEvent {
                action: "dash".to_string(),
                kind: ActionGestureKind::DoubleTap,
                tick: Tick::new(7),
                partner: None,
            },
        ]
    );

    // Pairing was consumed: the next tap emits Tap only and becomes the new anchor.
    gesture.step(&actions(&["dash"]), Tick::new(8));
    assert_eq!(
        gesture.step(&[], Tick::new(9)),
        vec![ActionGestureEvent {
            action: "dash".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(9),
            partner: None,
        }]
    );

    // Delta 6 > window 5: outside the window, emits Tap only.
    gesture.step(&actions(&["dash"]), Tick::new(14));
    assert_eq!(
        gesture.step(&[], Tick::new(15)),
        vec![ActionGestureEvent {
            action: "dash".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(15),
            partner: None,
        }]
    );

    // Delta 4 <= window 5: DoubleTap fires again.
    gesture.step(&actions(&["dash"]), Tick::new(18));
    let pair = gesture.step(&[], Tick::new(19));
    assert_eq!(pair.len(), 2);
    assert_eq!(pair[0].kind, ActionGestureKind::Tap);
    assert_eq!(pair[1].kind, ActionGestureKind::DoubleTap);

    // A non-tap release clears any pending first tap.
    // Press long enough to exceed tap_max_ticks (4), so no tap is emitted.
    gesture.step(&actions(&["dash"]), Tick::new(30));
    assert!(gesture.step(&[], Tick::new(35)).is_empty());
    // The following quick tap cannot pair with anything.
    gesture.step(&actions(&["dash"]), Tick::new(36));
    let anchor = gesture.step(&[], Tick::new(37));
    assert_eq!(anchor.len(), 1);
    assert_eq!(anchor[0].kind, ActionGestureKind::Tap);
}

#[test]
fn action_gesture_chords_are_sorted_and_input_order_independent() {
    let config = ActionGestureConfig {
        hold_ticks: 20,
        tap_max_ticks: 5,
        double_tap_window_ticks: 10,
        chord_window_ticks: 0,
    };
    let mut forward = ActionGesture::new(config).unwrap();
    let mut reverse = ActionGesture::new(config).unwrap();

    let forward_events = forward.step(&actions(&["jump", "attack"]), Tick::new(1));
    let reverse_events = reverse.step(&actions(&["attack", "jump"]), Tick::new(1));
    assert_eq!(forward_events, reverse_events);
    assert_eq!(
        forward_events,
        vec![
            ActionGestureEvent {
                action: "attack".to_string(),
                kind: ActionGestureKind::Chord,
                tick: Tick::new(1),
                partner: Some("jump".to_string()),
            },
            ActionGestureEvent {
                action: "jump".to_string(),
                kind: ActionGestureKind::Chord,
                tick: Tick::new(1),
                partner: Some("attack".to_string()),
            },
        ]
    );

    // Chord members do not emit taps on release.
    assert!(forward.step(&[], Tick::new(2)).is_empty());

    // A single action never forms a chord, and duplicate inputs are deduplicated.
    let solo = forward.step(&actions(&["jump", "jump"]), Tick::new(5));
    assert!(solo.is_empty());
    assert_eq!(
        forward.step(&[], Tick::new(6)),
        vec![ActionGestureEvent {
            action: "jump".to_string(),
            kind: ActionGestureKind::Tap,
            tick: Tick::new(6),
            partner: None,
        }]
    );

    // Persistent state is reusable and repeated identical sequences match.
    let mut left = ActionGesture::new(config).unwrap();
    let mut right = ActionGesture::new(config).unwrap();
    let script: Vec<(Vec<String>, Tick)> = vec![
        (actions(&["b", "a"]), Tick::new(10)),
        (actions(&["b", "a"]), Tick::new(11)),
        (actions(&["b"]), Tick::new(12)),
        (actions(&[]), Tick::new(13)),
        (actions(&["a"]), Tick::new(14)),
        (actions(&[]), Tick::new(15)),
    ];
    let mut left_log = Vec::new();
    let mut right_log = Vec::new();
    for (active, tick) in &script {
        left_log.push(left.step(active, *tick));
        right_log.push(right.step(active, *tick));
    }
    assert_eq!(left_log, right_log);
}

#[test]
fn action_gesture_chord_window_and_three_action_partner_order() {
    let mut lenient = ActionGesture::new(ActionGestureConfig {
        hold_ticks: 20,
        tap_max_ticks: 4,
        double_tap_window_ticks: 10,
        chord_window_ticks: 2,
    })
    .unwrap();

    // Press "a" at tick 1, add "b" at tick 3 => press delta 2 == window.
    assert!(lenient.step(&actions(&["a"]), Tick::new(1)).is_empty());
    let chord = lenient.step(&actions(&["a", "b"]), Tick::new(3));
    assert_eq!(chord.len(), 2);
    assert!(
        chord
            .iter()
            .all(|event| event.kind == ActionGestureKind::Chord)
    );
    assert_eq!(chord[0].action, "a");
    assert_eq!(chord[0].partner.as_deref(), Some("b"));
    assert_eq!(chord[1].action, "b");
    assert_eq!(chord[1].partner.as_deref(), Some("a"));
    assert!(lenient.step(&[], Tick::new(4)).is_empty());

    // Outside the chord window no chord is formed.
    let mut strict = ActionGesture::new(ActionGestureConfig {
        hold_ticks: 20,
        tap_max_ticks: 4,
        double_tap_window_ticks: 10,
        chord_window_ticks: 1,
    })
    .unwrap();
    strict.step(&actions(&["a"]), Tick::new(1));
    assert!(strict.step(&actions(&["a", "b"]), Tick::new(3)).is_empty());

    // Three simultaneous actions produce one deterministic Chord per member.
    let mut triple = ActionGesture::new(ActionGestureConfig {
        hold_ticks: 20,
        tap_max_ticks: 4,
        double_tap_window_ticks: 10,
        chord_window_ticks: 0,
    })
    .unwrap();
    let events = triple.step(&actions(&["c", "a", "b"]), Tick::new(1));
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].action, "a");
    assert_eq!(events[0].partner.as_deref(), Some("b"));
    assert_eq!(events[1].action, "b");
    assert_eq!(events[1].partner.as_deref(), Some("a"));
    assert_eq!(events[2].action, "c");
    assert_eq!(events[2].partner.as_deref(), Some("a"));
}

#[test]
fn action_gesture_handles_tick_jumps_reset_and_event_serde() {
    let config = ActionGestureConfig {
        hold_ticks: 4,
        tap_max_ticks: 2,
        double_tap_window_ticks: 5,
        chord_window_ticks: 0,
    };
    let mut gesture = ActionGesture::new(config).unwrap();

    // Tick jump: press at 1, next observation at 10 crosses hold threshold.
    assert!(gesture.step(&actions(&["attack"]), Tick::new(1)).is_empty());
    let hold = gesture.step(&actions(&["attack"]), Tick::new(10));
    assert_eq!(
        hold,
        vec![ActionGestureEvent {
            action: "attack".to_string(),
            kind: ActionGestureKind::Hold,
            tick: Tick::new(10),
            partner: None,
        }]
    );
    assert!(gesture.step(&[], Tick::new(11)).is_empty());

    // Tick jump also measures tap duration by tick delta: 4 - 1 = 3 > 2.
    gesture.step(&actions(&["jump"]), Tick::new(1));
    assert!(gesture.step(&[], Tick::new(4)).is_empty());
    // Within tap_max_ticks: 6 - 5 = 1 <= 2.
    gesture.step(&actions(&["jump"]), Tick::new(5));
    let tap = gesture.step(&[], Tick::new(6));
    assert_eq!(tap.len(), 1);
    assert_eq!(tap[0].kind, ActionGestureKind::Tap);

    // Events round-trip through serde deterministically.
    let encoded = serde_json::to_string(&tap[0]).unwrap();
    let decoded: ActionGestureEvent = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, tap[0]);

    // Reset drops tracked presses without emitting release gestures.
    gesture.step(&actions(&["jump"]), Tick::new(20));
    gesture.reset();
    assert!(gesture.step(&[], Tick::new(21)).is_empty());
    gesture.step(&actions(&["jump"]), Tick::new(22));
    let fresh = gesture.step(&[], Tick::new(23));
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].kind, ActionGestureKind::Tap);

    // Saturation at u64::MAX does not overflow duration math.
    gesture.step(&actions(&["jump"]), Tick::new(u64::MAX));
    let saturated = gesture.step(&[], Tick::new(u64::MAX));
    assert_eq!(saturated.len(), 1);
    assert_eq!(saturated[0].kind, ActionGestureKind::Tap);
}
