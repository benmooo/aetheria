//! Integration tests for `aetheria-blueprint` (`AKA-181`).

use aetheria_blueprint::{
    BENCHMARK_LEVEL_ID, BENCHMARK_SEED, BENCHMARK_TOTAL_TICKS, BlueprintState, Cooldowns, Door,
    Health, Inventory, KeyItem, PlayerState, Projectile, RoomBounds, Stamina, Transform2D,
    blueprint_schema_registry, build_blueprint_sim, canonical_benchmark_scenario,
    compile_default_project, entity_key,
};
use aetheria_math::{Tick, Vec2};
use aetheria_physics::PhysicsBackend;
use aetheria_sim::{BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, InputFrame, Severity, SimRunner};

#[test]
fn embedded_project_compiles_cleanly() {
    let project = compile_default_project().expect("embedded blueprint project must compile");
    assert_eq!(project.manifest.project.id, "aetheria-blueprint");
    assert!(project.levels.contains_key("floor_01_hub"));
    assert!(project.levels.contains_key("floor_01_benchmark"));
    assert_eq!(project.weapons.len(), 2);
    assert_eq!(project.enemies.len(), 3);
    assert_eq!(project.loot_tables.len(), 3);
    assert!(project.prefabs.len() >= 10);
}

#[test]
fn schema_registration_and_hash_are_deterministic() {
    let r1 = blueprint_schema_registry();
    let r2 = blueprint_schema_registry();
    assert_eq!(r1.len(), 16);
    assert_eq!(r1.schema_hash(), r2.schema_hash());
}

#[test]
fn benchmark_level_has_expected_entities_and_rooms() {
    let sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 60, 16)
        .expect("build benchmark sim");
    let rooms = sim.world().iter::<RoomBounds>();
    assert_eq!(rooms.len(), 4);
    let keys = sim.world().iter::<KeyItem>();
    assert_eq!(keys.len(), 1);
    let doors = sim.world().iter::<Door>();
    assert_eq!(doors.len(), 2); // 1 locked door + 1 exit portal
    let enemies = sim.world().iter::<aetheria_blueprint::AiBrain>();
    assert_eq!(enemies.len(), 18);
}

#[test]
fn player_dash_grants_iframes_and_consumes_stamina() {
    let mut sim = build_blueprint_sim("floor_01_hub", 42, 60, 16).expect("build hub sim");
    let (pid, _) = sim
        .world()
        .iter::<Inventory>()
        .into_iter()
        .next()
        .expect("player exists");
    let initial_stamina = sim.world().get::<Stamina>(pid).unwrap().stamina_bp;
    let initial_pos = *sim.world().get::<Transform2D>(pid).unwrap();

    let dash = InputFrame::new(0, 1, 0, 32767, 0, BUTTON_DASH);
    let report = sim.step(&[dash]);
    assert!(
        report.violations.is_empty(),
        "violations: {:?}",
        report.violations
    );
    assert!(
        report
            .presentation_cues
            .iter()
            .any(|c| c.cue_id == "sfx_dash")
    );

    let after_stamina = sim.world().get::<Stamina>(pid).unwrap().stamina_bp;
    let after_hp = sim.world().get::<Health>(pid).unwrap();
    let after_cd = sim.world().get::<Cooldowns>(pid).unwrap();
    let after_pos = *sim.world().get::<Transform2D>(pid).unwrap();

    assert!(after_stamina < initial_stamina);
    assert!(after_hp.invuln_ticks > 0);
    assert!(after_cd.dash_ticks > 0);
    assert!(after_pos.x > initial_pos.x);
}

#[test]
fn weapon_burst_spawns_projectiles_and_cues() {
    let mut sim = build_blueprint_sim("floor_01_hub", 42, 60, 16).expect("build hub sim");
    let fire = InputFrame::new(0, 0, 0, 32767, 0, BUTTON_PRIMARY);
    let mut max_proj = 0usize;
    let mut saw_fire_cue = false;

    for _ in 0..12 {
        let report = sim.step(&[fire]);
        max_proj = max_proj.max(sim.world().iter::<Projectile>().len());
        saw_fire_cue |= report
            .presentation_cues
            .iter()
            .any(|c| c.cue_id == "sfx_pulse_fire");
        assert!(
            report
                .violations
                .iter()
                .all(|v| v.severity != Severity::Fatal && v.severity != Severity::Error),
            "unexpected violations: {:?}",
            report.violations
        );
    }
    assert!(max_proj >= 2, "expected burst projectiles, saw {max_proj}");
    assert!(saw_fire_cue);
}

#[test]
fn key_pickup_and_door_unlock_flow() {
    let mut sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, 7, 60, 16).expect("build benchmark");
    let (pid, _) = sim
        .world()
        .iter::<Inventory>()
        .into_iter()
        .next()
        .expect("player exists");
    let (kid, key_comp) = sim
        .world()
        .iter::<KeyItem>()
        .into_iter()
        .next()
        .map(|(id, k)| (id, k.key_id.clone()))
        .expect("key exists");
    let key_tf = *sim.world().get::<Transform2D>(kid).unwrap();
    let (did, _) = sim
        .world()
        .iter::<Door>()
        .into_iter()
        .find(|(_, d)| d.required_key.as_deref() == Some(key_comp.as_str()))
        .expect("locked door exists");
    let door_tf = *sim.world().get::<Transform2D>(did).unwrap();

    // Move player directly onto key sensor to pick it up.
    let _ = sim
        .physics_mut()
        .set_position(entity_key(pid), Vec2::new(key_tf.x, key_tf.y));
    sim.step(&[InputFrame::default()]);
    sim.step(&[InputFrame::default()]);
    assert!(
        sim.world()
            .get::<Inventory>(pid)
            .unwrap()
            .keys
            .contains(&key_comp),
        "player should have picked up key"
    );

    // Move player next to locked door and press INTERACT.
    let _ = sim
        .physics_mut()
        .set_position(entity_key(pid), Vec2::new(door_tf.x, door_tf.y - 14.0));
    let interact = InputFrame::new(0, 0, 1, 0, 32767, BUTTON_INTERACT);
    let mut saw_unlock_cue = false;
    for _ in 0..4 {
        let r = sim.step(&[interact]);
        saw_unlock_cue |= r
            .presentation_cues
            .iter()
            .any(|c| c.cue_id == "sfx_door_open");
    }
    assert!(sim.world().get::<Door>(did).unwrap().is_open);
    assert!(saw_unlock_cue);
}

#[test]
fn weapon_damage_enemy_kill_and_loot_drop_are_deterministic() {
    let run_once = || {
        let mut sim = build_blueprint_sim("floor_01_hub", 12345, 60, 16).expect("build hub");
        let (pid, _) = sim
            .world()
            .iter::<Inventory>()
            .into_iter()
            .next()
            .expect("player exists");
        let (eid, _) = sim
            .world()
            .iter::<aetheria_blueprint::AiBrain>()
            .into_iter()
            .next()
            .expect("enemy exists");
        let ptf = *sim.world().get::<Transform2D>(pid).unwrap();
        // Position the enemy directly East of the player inside line of fire.
        let _ = sim
            .physics_mut()
            .set_position(entity_key(eid), Vec2::new(ptf.x + 40.0, ptf.y));
        let fire = InputFrame::new(0, 0, 0, 32767, 0, BUTTON_PRIMARY);
        let mut saw_hit = false;
        let mut saw_kill = false;
        for _ in 0..80 {
            let r = sim.step(&[fire]);
            saw_hit |= r.events.iter().any(|e| e.kind == "damage_applied");
            saw_kill |= r.events.iter().any(|e| e.kind == "enemy_killed");
            if saw_kill {
                break;
            }
        }
        assert!(saw_hit, "expected damage_applied event");
        assert!(saw_kill, "expected enemy_killed event");
        sim.last_hash()
    };

    let h1 = run_once();
    let h2 = run_once();
    assert_eq!(h1, h2);
}

#[test]
fn blueprint_state_postcard_round_trip() {
    let state = BlueprintState::new(BENCHMARK_LEVEL_ID.to_string(), 768.0, 448.0);
    let bytes = postcard::to_allocvec(&state).expect("encode BlueprintState");
    let decoded: BlueprintState = postcard::from_bytes(&bytes).expect("decode BlueprintState");
    assert_eq!(decoded, state);
    assert_eq!(decoded.player_state, PlayerState::Idle);
}

#[test]
fn canonical_10000_tick_benchmark_is_deterministic_and_clean() {
    let run1 = canonical_benchmark_scenario().expect("benchmark run 1");
    let run2 = canonical_benchmark_scenario().expect("benchmark run 2");

    assert_eq!(
        run1.checkpoints.len(),
        11,
        "expected 11 checkpoints (0..=10000 step 1000)"
    );
    assert_eq!(run1.checkpoints.first().unwrap().0, Tick::ZERO);
    assert_eq!(
        run1.checkpoints.last().unwrap().0,
        Tick::new(BENCHMARK_TOTAL_TICKS)
    );
    assert_eq!(run1.checkpoints, run2.checkpoints);
    assert_eq!(run1.final_hash, run2.final_hash);

    let bad: Vec<_> = run1
        .violations
        .iter()
        .filter(|v| matches!(v.severity, Severity::Fatal | Severity::Error))
        .collect();
    assert!(bad.is_empty(), "unexpected fatal/error violations: {bad:?}");
    assert!(
        run1.stats.projectiles_spawned > 0,
        "benchmark should fire projectiles"
    );

    eprintln!("CANONICAL_BENCHMARK_HASHES_START");
    for (tick, hash) in &run1.checkpoints {
        eprintln!("tick={:>5} hash={}", tick.as_u64(), hash.to_hex());
    }
    eprintln!("stats={:?}", run1.stats);
    eprintln!("CANONICAL_BENCHMARK_HASHES_END");
}
