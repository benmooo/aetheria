use aetheria_gameplay::{
    CooldownBank, Hsm, HsmError, HsmState, HsmTransition, PROGRESS_FULL_BP, SimTimer,
};

#[test]
fn sim_timer_one_shot_and_repeating_progress() {
    let mut once = SimTimer::one_shot(4);
    assert_eq!(once.progress_bp(), 0);
    assert!(!once.is_finished());

    assert!(!once.tick());
    assert_eq!(once.progress_bp(), 2_500);
    assert!(!once.tick());
    assert_eq!(once.progress_bp(), 5_000);
    assert!(!once.tick());
    assert_eq!(once.progress_bp(), 7_500);
    assert!(once.tick());
    assert_eq!(once.progress_bp(), PROGRESS_FULL_BP);
    assert!(once.is_finished());
    // Further ticks do not re-fire.
    assert!(!once.tick());

    once.reset();
    assert_eq!(once.remaining_ticks, 4);
    assert_eq!(once.progress_bp(), 0);

    let mut rep = SimTimer::repeating(3);
    let mut fired = Vec::new();
    for t in 1..=9 {
        if rep.tick() {
            fired.push(t);
            assert_eq!(rep.remaining_ticks, 3);
            assert_eq!(rep.progress_bp(), 0);
        }
    }
    assert_eq!(fired, vec![3, 6, 9]);

    // Serde round-trip.
    let encoded = serde_json::to_string(&rep).unwrap();
    let decoded: SimTimer = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, rep);
}

#[test]
fn cooldown_bank_tracks_and_expires_deterministically() {
    let mut bank = CooldownBank::new();
    assert!(bank.is_ready("dash"));
    assert_eq!(bank.remaining("dash"), 0);

    bank.start("slash", 2);
    bank.start("dash", 4);
    bank.start("instant", 0);
    assert_eq!(bank.active_ids(), vec!["dash", "slash"]);
    assert!(bank.is_ready("instant"));
    assert!(!bank.is_ready("dash"));

    bank.tick_all();
    assert_eq!(bank.remaining("slash"), 1);
    assert_eq!(bank.remaining("dash"), 3);

    bank.tick_all();
    assert!(bank.is_ready("slash"));
    assert_eq!(bank.active_ids(), vec!["dash"]);
    assert_eq!(bank.remaining("dash"), 2);

    bank.clear();
    assert!(bank.is_empty());
    assert!(bank.is_ready("dash"));
}

#[test]
fn hsm_bubbles_events_and_computes_lca_entry_exit_paths() {
    let states = vec![
        HsmState::root("alive"),
        HsmState::child("grounded", "alive"),
        HsmState::child("idle", "grounded"),
        HsmState::child("run", "grounded"),
        HsmState::child("airborne", "alive"),
        HsmState::child("jump", "airborne"),
        HsmState::root("dead"),
    ];
    let transitions = vec![
        HsmTransition::new("idle", "move", "run"),
        HsmTransition::new("grounded", "jump", "jump"),
        HsmTransition::new("alive", "die", "dead"),
        HsmTransition::new("dead", "respawn", "idle"),
        HsmTransition::new("run", "move", "run"),
    ];

    let mut hsm = Hsm::new(states, transitions, "idle").unwrap();
    assert_eq!(hsm.current(), "idle");
    assert_eq!(hsm.active_path(), vec!["alive", "grounded", "idle"]);
    assert!(hsm.is_in_state("alive"));
    assert!(hsm.is_in_state("grounded"));
    assert!(!hsm.is_in_state("airborne"));

    // Unhandled event is a no-op.
    let miss = hsm.trigger("unknown");
    assert!(!miss.handled);
    assert_eq!(miss.current, "idle");

    // Sibling transition exits idle, enters run (LCA = grounded).
    let to_run = hsm.trigger("move");
    assert!(to_run.handled);
    assert_eq!(to_run.source.as_deref(), Some("idle"));
    assert_eq!(to_run.exited, vec!["idle"]);
    assert_eq!(to_run.entered, vec!["run"]);

    // Self-transition exits and re-enters run.
    let self_tr = hsm.trigger("move");
    assert_eq!(self_tr.exited, vec!["run"]);
    assert_eq!(self_tr.entered, vec!["run"]);

    // Ancestor-bubbled transition from run -> grounded handles "jump" -> jump (LCA = alive).
    let to_jump = hsm.trigger("jump");
    assert_eq!(to_jump.source.as_deref(), Some("grounded"));
    assert_eq!(to_jump.exited, vec!["run", "grounded"]);
    assert_eq!(to_jump.entered, vec!["airborne", "jump"]);
    assert!(hsm.is_in_state("airborne"));
    assert!(!hsm.is_in_state("grounded"));

    // Root ancestor handles "die" across full stack.
    let die = hsm.trigger("die");
    assert_eq!(die.source.as_deref(), Some("alive"));
    assert_eq!(die.exited, vec!["jump", "airborne", "alive"]);
    assert_eq!(die.entered, vec!["dead"]);

    // Respawn enters full ancestor chain down to idle.
    let respawn = hsm.trigger("respawn");
    assert_eq!(respawn.exited, vec!["dead"]);
    assert_eq!(respawn.entered, vec!["alive", "grounded", "idle"]);

    // Serde round-trip preserves full HSM state.
    let json = serde_json::to_string(&hsm).unwrap();
    let roundtrip: Hsm = serde_json::from_str(&json).unwrap();
    assert_eq!(roundtrip, hsm);
    assert!(roundtrip.validate().is_ok());
}

#[test]
fn hsm_rejects_parent_cycles_and_invalid_links() {
    let cyclic = vec![
        HsmState::child("a", "b"),
        HsmState::child("b", "c"),
        HsmState::child("c", "a"),
    ];
    assert!(matches!(
        Hsm::new(cyclic, vec![], "a").unwrap_err(),
        HsmError::CycleDetected(path) if path.first() == path.last() && path.len() == 4
    ));

    let self_parent = vec![HsmState::child("loop", "loop")];
    assert_eq!(
        Hsm::new(self_parent, vec![], "loop").unwrap_err(),
        HsmError::CycleDetected(vec!["loop".into(), "loop".into()])
    );

    let missing_parent = vec![HsmState::child("child", "ghost")];
    assert_eq!(
        Hsm::new(missing_parent, vec![], "child").unwrap_err(),
        HsmError::UnknownParent {
            state: "child".into(),
            parent: "ghost".into(),
        }
    );

    let unknown_target = vec![HsmState::root("a")];
    assert_eq!(
        Hsm::new(
            unknown_target,
            vec![HsmTransition::new("a", "go", "missing")],
            "a"
        )
        .unwrap_err(),
        HsmError::UnknownState("missing".into())
    );
}
