//! Integration tests for all 7 `aetheria-gameplay` modules and `PlatformerHooks`.

use std::collections::BTreeMap;

use aetheria_ecs::{EntityId, World};
use aetheria_gameplay::{
    Aabb2D, AiFsmConfig, AiFsmState, AiFsmStateData, BoundedInventory, CheckpointState,
    DEFAULT_COYOTE_TICKS, DEFAULT_JUMP_BUFFER_TICKS, DamageSpec, DialogueFsmState, DialogueNode,
    DoorState, GameplayModuleConfig, GameplayRuntime, GateLogic, GateState, GridCoord, HazardZone,
    Hitbox, HitstopState, Hurtbox, InventoryEconomyConfig, KeyringMask, LootEntry, LootTable,
    MovingPlatform, NavGrid, OneWayLedge, PlatformWaypoint, PlatformerBodyState, PlatformerConfig,
    PlatformerContacts, PlatformerHooks, PlatformerInput, PlatformerState, ProjectileConfig,
    ProjectileState, ProjectileStepOutcome, ShardPickup, StackRule, StatModifierKind,
    StatusContainer, StatusEffectDef, StatusEffectsConfig, SwitchMode, SwitchState,
    TopDownBodyState, TopDownKinematicsConfig, WorldFlowConfig, WorldFlowState, apply_damage_bp,
    apply_status, astar_path, bfs_path, cleanse_status, compute_stat_modifiers, crate_name,
    has_line_of_sight, overlap_aabb_2d, projectile_on_entity_hit, projectile_on_wall_hit,
    resolve_hitbox_hurtbox_pairs, roll_loot, slide_velocity_against_walls, step_ai_fsm,
    step_moving_platform, step_platformer_body, step_projectile, step_topdown_body, sweep_aabb_2d,
    tick_statuses, validate_loot_table,
};
use aetheria_math::{DT_SECS, Tick, Vec2};
use aetheria_physics::{
    BodyDesc, ColliderDesc, CollisionFilter, EntityKey, PhysicsBackend, Rapier2dBackend,
};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{BUTTON_INTERACT, InputFrame, SimRunner, SimWorld};
use aetheria_spec::compile_project;

fn empty_project() -> aetheria_spec::CompiledProject {
    let manifest = r#"
[project]
id = "test_platformer"
name = "Test Platformer"
format_version = 1
blueprint = "skybound-platformer@0.1"

[simulation]
tick_hz = 60
entity_cap = 256
"#;
    let mut files = BTreeMap::new();
    files.insert("game.toml".to_string(), manifest.to_string());
    compile_project(&files, None).expect("minimal project compiles")
}

#[test]
fn crate_name_and_config_composer() {
    assert_eq!(crate_name(), "aetheria-gameplay");

    let td = GameplayModuleConfig::topdown_default();
    assert!(td.validate().is_ok());
    assert_eq!(
        td.enabled_modules(),
        vec![
            "kinematics_topdown",
            "combat_core",
            "status_effects",
            "inventory_economy",
            "spatial_ai",
            "world_flow",
        ]
    );

    let plat = GameplayModuleConfig::platformer_default();
    assert!(plat.validate().is_ok());
    assert_eq!(
        plat.enabled_modules(),
        vec![
            "kinematics_platformer",
            "combat_core",
            "status_effects",
            "inventory_economy",
            "world_flow",
        ]
    );

    let runtime = GameplayRuntime::from_config(plat).expect("runtime builds");
    let bytes = runtime.to_snapshot_bytes().expect("snapshot encodes");
    let restored = GameplayRuntime::from_snapshot_bytes(&bytes).expect("snapshot decodes");
    assert_eq!(runtime, restored);

    let schema = schemars::schema_for!(GameplayModuleConfig);
    let json = serde_json::to_string(&schema).expect("schema serializes");
    assert!(json.contains("kinematics_platformer"));
}

#[test]
fn topdown_accel_friction_dash_knockback_and_wall_slide() {
    let cfg = TopDownKinematicsConfig::default();
    let mut state = TopDownBodyState::default();

    // Accelerate right for 10 ticks.
    for _ in 0..10 {
        let out = step_topdown_body(&cfg, &mut state, Vec2::X, false, 10_000, DT_SECS);
        assert!(out.velocity.x > 0.0);
        assert!(!out.invulnerable);
    }
    let peak_vx = state.velocity.x;
    assert!(peak_vx > 100.0 && peak_vx <= cfg.max_speed + 0.001);

    // Trigger dash -> grants i-frames and dash speed.
    let dash = step_topdown_body(&cfg, &mut state, Vec2::new(0.0, 1.0), true, 10_000, DT_SECS);
    assert!(dash.dash_started);
    assert!(dash.invulnerable);
    assert!(dash.velocity.y > 250.0);

    // Cannot re-dash while on cooldown.
    let no_dash = step_topdown_body(&cfg, &mut state, Vec2::X, true, 10_000, DT_SECS);
    assert!(!no_dash.dash_started);

    // Knockback decays deterministically.
    state.dash_ticks = 0;
    state.apply_knockback(Vec2::new(-120.0, 0.0));
    assert_eq!(state.knockback.x, -120.0);
    for _ in 0..20 {
        let _ = step_topdown_body(&cfg, &mut state, Vec2::ZERO, false, 10_000, DT_SECS);
    }
    assert_eq!(state.knockback, Vec2::ZERO);

    // Wall slide prevents pushing straight through a fixed wall while keeping tangential Y velocity.
    let mut physics = Rapier2dBackend::new();
    let wall_key = EntityKey::from_parts(99, 0);
    physics
        .add_body(
            wall_key,
            BodyDesc::fixed().with_position(Vec2::new(20.0, 0.0)),
            ColliderDesc::cuboid(4.0, 40.0),
        )
        .expect("wall added");
    physics.step();
    let slid = slide_velocity_against_walls(
        &physics,
        Vec2::new(9.5, 0.0),
        Vec2::new(300.0, 120.0),
        6.0,
        CollisionFilter::ALL,
        DT_SECS,
    );
    assert!(
        slid.x < 50.0,
        "expected x clamped near wall, got {}",
        slid.x
    );
    assert!(slid.y > 100.0, "expected y slide preserved, got {}", slid.y);
}

#[test]
fn platformer_coyote_buffer_variable_jump_wall_jump_and_platforms() {
    let cfg = PlatformerConfig::default();
    assert_eq!(cfg.coyote_ticks, DEFAULT_COYOTE_TICKS);
    assert_eq!(cfg.jump_buffer_ticks, DEFAULT_JUMP_BUFFER_TICKS);
    assert!(cfg.max_jump_height() > 40.0);
    assert!(cfg.max_jump_distance() > 90.0);

    let mut st = PlatformerBodyState::default();
    let ground = PlatformerContacts {
        on_ground: true,
        ..Default::default()
    };
    let air = PlatformerContacts::default();

    // Stand on ground, then step off ledge -> coyote jump works within 6 ticks.
    let _ = step_platformer_body(&cfg, &mut st, PlatformerInput::default(), ground, DT_SECS);
    for _ in 0..4 {
        let _ = step_platformer_body(&cfg, &mut st, PlatformerInput::default(), air, DT_SECS);
    }
    let coyote_out = step_platformer_body(
        &cfg,
        &mut st,
        PlatformerInput {
            jump_held: true,
            jump_just_pressed: true,
            ..Default::default()
        },
        air,
        DT_SECS,
    );
    assert!(
        coyote_out.jumped,
        "coyote jump should trigger within 6 ticks"
    );
    assert_eq!(coyote_out.velocity.y, -cfg.jump_speed);

    // Variable jump height cut when releasing jump early while ascending.
    let cut_out = step_platformer_body(
        &cfg,
        &mut st,
        PlatformerInput {
            jump_held: false,
            ..Default::default()
        },
        air,
        DT_SECS,
    );
    assert!(cut_out.jump_cut);
    assert!(cut_out.velocity.y > -cfg.jump_speed * 0.7);

    // Jump buffering: press jump 3 ticks before landing -> executes on landing tick.
    let mut buf_st = PlatformerBodyState::default();
    let _ = step_platformer_body(
        &cfg,
        &mut buf_st,
        PlatformerInput {
            jump_held: true,
            jump_just_pressed: true,
            ..Default::default()
        },
        air,
        DT_SECS,
    );
    for _ in 0..2 {
        let _ = step_platformer_body(
            &cfg,
            &mut buf_st,
            PlatformerInput {
                jump_held: true,
                ..Default::default()
            },
            air,
            DT_SECS,
        );
    }
    let buffered_jump = step_platformer_body(
        &cfg,
        &mut buf_st,
        PlatformerInput {
            jump_held: true,
            ..Default::default()
        },
        ground,
        DT_SECS,
    );
    assert!(buffered_jump.jumped, "buffered jump should fire on landing");

    // Wall-slide & wall-jump.
    let mut w_st = PlatformerBodyState {
        velocity: Vec2::new(0.0, 200.0),
        ..Default::default()
    };
    let on_right_wall = PlatformerContacts {
        on_wall_right: true,
        ..Default::default()
    };
    let slide = step_platformer_body(
        &cfg,
        &mut w_st,
        PlatformerInput {
            move_x: 1,
            ..Default::default()
        },
        on_right_wall,
        DT_SECS,
    );
    assert!(w_st.wall_sliding);
    assert!(slide.velocity.y <= cfg.wall_slide_max_speed + 0.01);

    let wj = step_platformer_body(
        &cfg,
        &mut w_st,
        PlatformerInput {
            move_x: 1,
            jump_held: true,
            jump_just_pressed: true,
            ..Default::default()
        },
        on_right_wall,
        DT_SECS,
    );
    assert!(wj.wall_jumped);
    assert_eq!(wj.velocity.x, -cfg.wall_jump_vx);
    assert_eq!(wj.velocity.y, -cfg.wall_jump_vy);

    // One-way ledge landing & drop-through.
    let ledge = OneWayLedge {
        id: "l1".to_string(),
        x: 0.0,
        y: 100.0,
        width: 64.0,
    };
    assert_eq!(
        ledge.check_landing(10.0, 20.0, 98.0, 102.0, false, 1.0),
        Some(100.0)
    );
    assert_eq!(
        ledge.check_landing(10.0, 20.0, 98.0, 102.0, true, 1.0),
        None
    );
    assert_eq!(
        ledge.check_landing(10.0, 20.0, 104.0, 96.0, false, 1.0),
        None
    );

    // Moving platform ping-pong traversal.
    let mut plat = MovingPlatform::new(
        "lift",
        16.0,
        4.0,
        vec![
            PlatformWaypoint {
                x: 0.0,
                y: 0.0,
                wait_ticks: 0,
            },
            PlatformWaypoint {
                x: 10.0,
                y: 0.0,
                wait_ticks: 2,
            },
        ],
        60.0,
        true,
        true,
    );
    for _ in 0..10 {
        let _ = step_moving_platform(&mut plat, DT_SECS);
    }
    assert_eq!(plat.position.x, 10.0);
    // Waits 2 ticks, then reverses toward 0.0.
    for _ in 0..15 {
        let _ = step_moving_platform(&mut plat, DT_SECS);
    }
    assert!(plat.position.x < 10.0);
}

#[test]
fn combat_sweep_overlap_damage_hitstop_and_projectiles() {
    let a = Aabb2D::from_center(Vec2::new(0.0, 0.0), 4.0, 4.0);
    let b = Aabb2D::from_center(Vec2::new(20.0, 0.0), 4.0, 4.0);
    assert!(!overlap_aabb_2d(&a, &b));

    let hit = sweep_aabb_2d(&a, Vec2::new(24.0, 0.0), &b).expect("sweep connects");
    assert!((hit.toi - 0.5).abs() < 0.01);
    assert_eq!(hit.normal, Vec2::new(-1.0, 0.0));

    let e1 = EntityId::new(1, 0);
    let e2 = EntityId::new(2, 0);
    let overlaps = resolve_hitbox_hurtbox_pairs(
        &[(
            Hitbox {
                owner: e1,
                team_mask: 0b10,
                bounds: a,
                damage_bp: 1_500,
                knockback: Vec2::new(40.0, 0.0),
                hitstop_ticks: 3,
            },
            Vec2::new(24.0, 0.0),
        )],
        &[Hurtbox {
            owner: e2,
            team_bit: 0b10,
            bounds: b,
            invuln_ticks: 0,
        }],
    );
    assert_eq!(overlaps.len(), 1);
    assert_eq!(overlaps[0].defender, e2);

    // Damage with armor & i-frames.
    let spec = DamageSpec {
        raw_damage_bp: 2_000,
        attacker_mult_bp: 12_000,
        defender_taken_mult_bp: 10_000,
        flat_armor_bp: 400,
        min_damage_bp: 100,
        grant_invuln_ticks: 15,
        hitstop_ticks: 2,
    };
    let res = apply_damage_bp(10_000, 10_000, 0, &spec);
    assert!(res.applied);
    assert_eq!(res.damage_dealt_bp, 2_000);
    assert_eq!(res.new_hp_bp, 8_000);

    let blocked = apply_damage_bp(res.new_hp_bp, 10_000, res.new_invuln_ticks, &spec);
    assert!(!blocked.applied);

    // Hitstop ticks.
    let mut hs = HitstopState::default();
    hs.trigger(2);
    assert!(hs.tick_down());
    assert!(hs.tick_down());
    assert!(!hs.tick_down());

    // Projectile TTL, bounce, pierce.
    let pcfg = ProjectileConfig {
        ttl_ticks: 3,
        max_bounces: 1,
        bounce_restitution: 1.0,
        max_pierce: 1,
        damage_bp: 500,
    };
    let mut proj = ProjectileState::new(e1, Vec2::ZERO, Vec2::new(100.0, 0.0), &pcfg);
    assert_eq!(
        projectile_on_wall_hit(&mut proj, Vec2::new(-1.0, 0.0), 1.0),
        ProjectileStepOutcome::Bounced
    );
    assert_eq!(proj.velocity.x, -100.0);
    assert_eq!(
        projectile_on_wall_hit(&mut proj, Vec2::new(1.0, 0.0), 1.0),
        ProjectileStepOutcome::Expired
    );
    let (p_out, dmg) = projectile_on_entity_hit(&mut proj, e2);
    assert_eq!(p_out, ProjectileStepOutcome::Pierced);
    assert!(dmg);
    let (_, double_hit) = projectile_on_entity_hit(&mut proj, e2);
    assert!(!double_hit);
    assert_eq!(
        step_projectile(&mut proj, DT_SECS),
        ProjectileStepOutcome::Alive
    );
    assert_eq!(
        step_projectile(&mut proj, DT_SECS),
        ProjectileStepOutcome::Alive
    );
    assert_eq!(
        step_projectile(&mut proj, DT_SECS),
        ProjectileStepOutcome::Expired
    );
}

#[test]
fn status_effects_stacking_dot_hot_and_modifiers() {
    let cfg = StatusEffectsConfig::default();
    let mut c = StatusContainer::default();
    let mut mods = BTreeMap::new();
    mods.insert(StatModifierKind::MoveSpeedMultBp, -1_500);
    let poison = StatusEffectDef {
        id: "poison".to_string(),
        duration_ticks: 6,
        interval_ticks: 2,
        hp_delta_per_tick_bp: -250,
        stack_rule: StackRule::Stack { max_stacks: 3 },
        modifiers: mods,
    };
    assert!(apply_status(&cfg, &mut c, &poison, None));
    assert!(apply_status(&cfg, &mut c, &poison, None));
    let eff = compute_stat_modifiers(&cfg, &c);
    assert_eq!(eff.move_speed_mult_bp, 7_000);

    let r1 = tick_statuses(&mut c);
    assert_eq!(r1.net_hp_delta_bp, 0);
    let r2 = tick_statuses(&mut c);
    assert_eq!(r2.net_hp_delta_bp, -500);
    assert!(r2.pulsed.contains(&"poison".to_string()));

    assert!(cleanse_status(&mut c, "poison"));
    assert!(c.active.is_empty());
}

#[test]
fn inventory_keyring_currency_and_loot_rolls() {
    let mut inv = BoundedInventory::new(&InventoryEconomyConfig {
        max_slots: 2,
        max_stack_per_slot: 5,
    });
    assert_eq!(inv.add_item("potion", 3).expect("add"), 3);
    assert_eq!(inv.add_item("potion", 4).expect("capped"), 2);
    assert_eq!(inv.count("potion"), 5);
    assert_eq!(inv.add_item("bomb", 1).expect("add"), 1);
    assert!(inv.add_item("gem", 1).is_err());
    assert_eq!(inv.remove_item("potion", 5).expect("rem"), 0);
    assert_eq!(inv.used_slots(), 1);

    inv.currencies.credit("gold", 2_500).expect("credit");
    assert_eq!(inv.currencies.debit("gold", 1_000).expect("debit"), 1_500);
    assert!(inv.currencies.debit("gold", 5_000).is_err());

    let mut keys = KeyringMask::EMPTY;
    keys.grant(3);
    keys.grant(7);
    assert!(keys.has(3));
    assert_eq!(keys.count(), 2);
    let mut req = KeyringMask::EMPTY;
    req.grant(3);
    req.grant(7);
    assert!(keys.has_all(req));
    keys.revoke(3);
    assert!(!keys.has_all(req));

    let bad_table = LootTable {
        table_id: "bad".to_string(),
        entries: vec![LootEntry {
            item_id: "coin".to_string(),
            quantity: 1,
            weight_bp: 9_999,
        }],
    };
    assert!(validate_loot_table(&bad_table).is_err());

    let good_table = LootTable {
        table_id: "slime".to_string(),
        entries: vec![
            LootEntry {
                item_id: "coin".to_string(),
                quantity: 1,
                weight_bp: 6_000,
            },
            LootEntry {
                item_id: "none".to_string(),
                quantity: 0,
                weight_bp: 4_000,
            },
        ],
    };
    let a = roll_loot(&good_table, 12345, Tick::new(10), 0).expect("roll");
    let b = roll_loot(&good_table, 12345, Tick::new(10), 0).expect("roll");
    assert_eq!(a, b);
}

#[test]
fn spatial_ai_bfs_astar_los_and_fsm() {
    let mut grid = NavGrid::new(6, 5, 16.0);
    grid.set_blocked(GridCoord::new(2, 0), true);
    grid.set_blocked(GridCoord::new(2, 1), true);
    grid.set_blocked(GridCoord::new(2, 2), true);

    let start = GridCoord::new(0, 1);
    let goal = GridCoord::new(4, 1);
    assert!(!has_line_of_sight(&grid, start, goal));
    assert!(has_line_of_sight(
        &grid,
        GridCoord::new(0, 4),
        GridCoord::new(5, 4)
    ));

    let bfs = bfs_path(&grid, start, goal, 128).expect("bfs path");
    let astar = astar_path(&grid, start, goal, 128).expect("astar path");
    assert_eq!(bfs.first(), Some(&start));
    assert_eq!(bfs.last(), Some(&goal));
    assert_eq!(bfs.len(), astar.len());

    let cfg = AiFsmConfig {
        aggro_radius: 100.0,
        attack_range: 30.0,
        telegraph_ticks: 2,
        ..AiFsmConfig::default()
    };
    let mut fsm = AiFsmStateData::default();
    let out1 = step_ai_fsm(&cfg, &mut fsm, Vec2::ZERO, Some(Vec2::new(60.0, 0.0)), true);
    assert!(out1.state_changed);
    assert_eq!(fsm.state, AiFsmState::Chase);

    let _ = step_ai_fsm(&cfg, &mut fsm, Vec2::ZERO, Some(Vec2::new(20.0, 0.0)), true);
    assert_eq!(fsm.state, AiFsmState::Telegraph);
    let _ = step_ai_fsm(&cfg, &mut fsm, Vec2::ZERO, Some(Vec2::new(20.0, 0.0)), true);
    let _ = step_ai_fsm(&cfg, &mut fsm, Vec2::ZERO, Some(Vec2::new(20.0, 0.0)), true);
    assert_eq!(fsm.state, AiFsmState::Attack);
    let atk = step_ai_fsm(&cfg, &mut fsm, Vec2::ZERO, Some(Vec2::new(20.0, 0.0)), true);
    assert!(atk.trigger_attack);
    assert_eq!(fsm.state, AiFsmState::Recover);
}

#[test]
fn world_flow_switches_gates_doors_checkpoints_and_dialogue() {
    let mut wf = WorldFlowState::default();
    wf.switches.insert(
        "s1".to_string(),
        SwitchState {
            id: "s1".to_string(),
            mode: SwitchMode::OneShot,
            active: false,
        },
    );
    wf.switches.insert(
        "s2".to_string(),
        SwitchState {
            id: "s2".to_string(),
            mode: SwitchMode::Toggle,
            active: false,
        },
    );
    wf.gates.insert(
        "g1".to_string(),
        GateState {
            id: "g1".to_string(),
            required_switches: vec!["s1".to_string(), "s2".to_string()],
            logic: GateLogic::All,
            is_open: false,
        },
    );
    wf.trigger_switch("s1", true).expect("s1");
    assert!(!wf.gates["g1"].is_open);
    let changed = wf.trigger_switch("s2", true).expect("s2");
    assert_eq!(changed, vec!["g1".to_string()]);
    assert!(wf.gates["g1"].is_open);

    wf.doors.insert(
        "exit".to_string(),
        DoorState {
            id: "exit".to_string(),
            required_key_bit: Some(2),
            is_open: false,
            target_level: Some("stage_02".to_string()),
            entry_spawn: Some("spawn_a".to_string()),
        },
    );
    assert!(
        !wf.try_open_door("exit", KeyringMask::EMPTY)
            .expect("locked")
    );
    let mut keys = KeyringMask::EMPTY;
    keys.grant(2);
    assert!(wf.try_open_door("exit", keys).expect("unlocked"));
    let req = wf.take_transition().expect("transition queued");
    assert_eq!(req.target_level, "stage_02");

    wf.checkpoints.insert(
        "cp1".to_string(),
        CheckpointState {
            id: "cp1".to_string(),
            spawn_pos: Vec2::new(120.0, 80.0),
            activated: false,
        },
    );
    let pos = wf.activate_checkpoint("cp1").expect("cp1");
    assert_eq!(pos, Vec2::new(120.0, 80.0));
    assert_eq!(wf.active_spawn_pos(), Some(pos));

    let dcfg = WorldFlowConfig {
        dialogue_chars_per_tick_interval: 1,
        dialogue_retrigger_cooldown_ticks: 2,
    };
    let node = DialogueNode {
        id: "n0".to_string(),
        speaker: "guide".to_string(),
        text: "Hi!".to_string(),
        choices: Vec::new(),
    };
    assert!(wf.start_dialogue("intro", &node, &dcfg));
    wf.tick_dialogue(&dcfg);
    wf.advance_dialogue(None, &dcfg); // reveal full text
    wf.advance_dialogue(None, &dcfg); // close -> cooldown
    assert!(matches!(wf.dialogue, DialogueFsmState::Cooldown { .. }));
    wf.tick_dialogue(&dcfg);
    wf.tick_dialogue(&dcfg);
    assert_eq!(wf.dialogue, DialogueFsmState::Inactive);
}

#[test]
fn platformer_hooks_runs_in_simworld_with_rewind_determinism() {
    let project = empty_project();
    let mut world = World::new();
    let player_id = world.spawn().expect("spawn player");
    let mut physics = Rapier2dBackend::new();
    physics
        .add_body(
            EntityKey::from_parts(player_id.index, player_id.r#gen),
            BodyDesc::kinematic().with_position(Vec2::new(24.0, 100.0)),
            ColliderDesc::cuboid(5.0, 7.0),
        )
        .expect("player body");

    let mut st = PlatformerState::new("sky_01", 320.0, 180.0, Vec2::new(24.0, 100.0));
    st.player_entity = Some(player_id);
    // Floor slab.
    st.solid_aabbs.push(Aabb2D {
        min_x: 0.0,
        min_y: 120.0,
        max_x: 320.0,
        max_y: 140.0,
    });
    // One-way ledge above floor.
    st.one_way_ledges.push(OneWayLedge {
        id: "ledge_1".to_string(),
        x: 60.0,
        y: 96.0,
        width: 48.0,
    });
    // Shard pickup ahead on floor.
    st.shards.insert(
        "shard_1".to_string(),
        ShardPickup {
            position: Vec2::new(60.0, 112.0),
            radius: 8.0,
            value_bp: 1_000,
            collected: false,
        },
    );
    // Hazard well to the right.
    st.hazards.insert(
        "spikes_1".to_string(),
        HazardZone {
            bounds: Aabb2D {
                min_x: 200.0,
                min_y: 112.0,
                max_x: 216.0,
                max_y: 120.0,
            },
            damage_bp: 2_500,
            respawn_on_hit: true,
        },
    );
    // Checkpoint and goal gate.
    st.world_flow.checkpoints.insert(
        "cp_mid".to_string(),
        CheckpointState {
            id: "cp_mid".to_string(),
            spawn_pos: Vec2::new(90.0, 112.0),
            activated: false,
        },
    );
    st.goal_gate = Some((
        Aabb2D {
            min_x: 130.0,
            min_y: 100.0,
            max_x: 150.0,
            max_y: 120.0,
        },
        "sky_02".to_string(),
    ));

    let mut sim = SimWorld::new(project, world, physics, ScriptRegistry::new(), 10, 32)
        .with_hooks(Box::new(PlatformerHooks::new(st)));

    let mut hash_at_30 = None;
    for t in 0..90 {
        let buttons = if t == 18 { BUTTON_INTERACT } else { 0 };
        let frame = InputFrame::new(0, 1, 0, 0, 0, buttons);
        let report = sim.step(&[frame]);
        assert!(
            report.violations.is_empty(),
            "unexpected violations at tick {}: {:?}",
            report.tick.0,
            report.violations
        );
        if report.tick.0 == 30 {
            hash_at_30 = Some(report.hash);
        }
    }

    let final_hash = sim.last_hash();
    let rew = sim.rewind(Tick::new(30)).expect("rewind succeeds");
    assert_eq!(Some(rew.hash), hash_at_30);

    // Replay forward with identical inputs -> byte-identical hash!
    for t in 30..90 {
        let frame = InputFrame::new(0, 1, 0, 0, 0, 0);
        let _ = sim.step(&[frame]);
        let _ = t;
    }
    assert_eq!(sim.last_hash(), final_hash);

    // Verify player collected shard, activated checkpoint, and reached goal gate.
    let bytes = sim.hooks().snapshot_hooks().expect("hook snapshot");
    let decoded: PlatformerState = postcard::from_bytes(&bytes).expect("decode state");
    assert!(decoded.shards_collected >= 1);
    assert_eq!(
        decoded.world_flow.active_checkpoint.as_deref(),
        Some("cp_mid")
    );
    assert!(decoded.goal_reached);
    assert_eq!(
        decoded
            .world_flow
            .pending_transition
            .as_ref()
            .map(|r| r.target_level.as_str()),
        Some("sky_02")
    );
}
