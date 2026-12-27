use std::collections::BTreeSet;

use aetheria_guest_sdk::{
    EntityId, GuestHost, GuestPlugin, ScriptAabb, ScriptCastShape, ScriptError, ScriptHostApi,
    ScriptInputState, ScriptRaycastHit, ScriptShapeCastHit, Vec2, define_guest_plugin,
    export_guest_plugin,
};
use aetheria_math::Tick;
use aetheria_script::{
    MAX_KV_KEY_BYTES, MAX_KV_VALUE_BYTES, OwnedScriptWorld, ScriptBusEvent, ScriptCapability,
    ScriptComponentSchema, ScriptHostCore, ScriptIntent, ScriptLimits, ScriptModuleMeta,
    ScriptRegistry, StaticPluginHost,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CombatStats {
    hp_bp: i64,
    speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StatsPatch {
    hp_bp: i64,
    speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CheckpointProgress {
    wave: u32,
    boss_defeated: bool,
}

fn all_caps() -> BTreeSet<ScriptCapability> {
    [
        ScriptCapability::ReadWorld,
        ScriptCapability::MutateWorld,
        ScriptCapability::ApplyImpulse,
        ScriptCapability::SpawnPrefab,
        ScriptCapability::Despawn,
        ScriptCapability::LevelFlow,
        ScriptCapability::EmitEvent,
        ScriptCapability::EmitCue,
        ScriptCapability::EmitUiSignal,
        ScriptCapability::Rng,
    ]
    .into_iter()
    .collect()
}

fn sample_meta(id: &str, caps: BTreeSet<ScriptCapability>) -> ScriptModuleMeta {
    ScriptModuleMeta {
        module_id: id.to_string(),
        blake3_hash: Default::default(),
        fuel_per_tick: 10_000,
        script_priority: 0,
        capabilities: caps,
    }
}

fn sample_world() -> OwnedScriptWorld {
    let mut world = OwnedScriptWorld {
        rng_seed: 0xABCD_1234_5678_90EF,
        ..OwnedScriptWorld::default()
    };

    world.component_schemas.insert(
        "combat.stats".to_string(),
        ScriptComponentSchema {
            canonical_name: "combat.stats".to_string(),
            json_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["hp_bp", "speed"],
                "properties": {
                    "hp_bp": { "type": "integer" },
                    "speed": { "type": "number" }
                }
            }),
            read_only: false,
        },
    );

    let hero = EntityId::new(1, 1);
    let enemy_near = EntityId::new(2, 1);
    let enemy_far = EntityId::new(3, 1);

    world.positions.insert(hero, Vec2::new(0.0, 0.0));
    world.hp_bp.insert(hero, 10_000);
    world
        .tags
        .entry(hero)
        .or_default()
        .insert("hero".to_string());
    world.set_component_json(hero, "combat.stats", r#"{"hp_bp":8000,"speed":4.5}"#);

    world.positions.insert(enemy_near, Vec2::new(12.0, 0.0));
    world.hp_bp.insert(enemy_near, 3_500);
    world
        .tags
        .entry(enemy_near)
        .or_default()
        .insert("enemy".to_string());
    world.set_collider(enemy_near, ScriptCastShape::Circle { radius: 2.0 });

    world.positions.insert(enemy_far, Vec2::new(40.0, 40.0));
    world
        .tags
        .entry(enemy_far)
        .or_default()
        .insert("enemy".to_string());
    world.set_collider(
        enemy_far,
        ScriptCastShape::Cuboid {
            half_width: 3.0,
            half_height: 3.0,
        },
    );

    world.inputs.insert(
        0,
        ScriptInputState {
            player_id: 0,
            move_x: 1,
            move_y: 0,
            aim_x: 100,
            aim_y: -50,
            action_bits: 0b101,
        },
    );

    world.push_bus_event(ScriptBusEvent {
        tick: 4,
        seq: 7,
        kind: "wave_started".to_string(),
        payload_json: r#"{"wave":2}"#.to_string(),
    });

    world
}

#[test]
fn typed_component_get_patch_and_kv_roundtrip_over_script_host_core() {
    let mut world = sample_world();
    let mut core = ScriptHostCore::new(
        sample_meta("sdk_probe", all_caps()),
        ScriptLimits::default(),
        Tick::new(5),
    );
    let hero = EntityId::new(1, 1);

    {
        let mut session = core.session(&mut world);
        let mut host = GuestHost::new(&mut session);

        assert_eq!(host.get_pos(hero).unwrap(), Some(Vec2::new(0.0, 0.0)));
        assert_eq!(host.get_hp_bp(hero).unwrap(), Some(10_000));
        assert_eq!(host.get_input(0).unwrap().unwrap().action_bits, 0b101);

        let stats: CombatStats = host
            .get_component(hero, "combat.stats")
            .unwrap()
            .expect("combat.stats present");
        assert_eq!(
            stats,
            CombatStats {
                hp_bp: 8_000,
                speed: 4.5,
            }
        );
        assert_eq!(
            host.get_component::<CombatStats>(EntityId::new(99, 1), "combat.stats")
                .unwrap(),
            None
        );

        host.patch_component(
            hero,
            "combat.stats",
            &StatsPatch {
                hp_bp: 9_250,
                speed: 6.0,
            },
        )
        .unwrap();

        assert_eq!(
            host.kv_get_json::<CheckpointProgress>("checkpoint")
                .unwrap(),
            None
        );
        let progress = CheckpointProgress {
            wave: 3,
            boss_defeated: true,
        };
        host.kv_set_json("checkpoint", &progress).unwrap();
        assert_eq!(
            host.kv_get_json::<CheckpointProgress>("checkpoint")
                .unwrap(),
            Some(progress)
        );
    }

    assert!(core.kv_store().script_kv_get("checkpoint").is_some());
    // 1 (pos) + 1 (hp) + 1 (input) + 2 (get_comp) + 2 (missing) + 4 (patch)
    // + 2 (kv_get miss) + 4 (kv_set) + 2 (kv_get hit) = 19
    assert_eq!(core.fuel_consumed(), 19);

    let out = core.finish(Ok(()));
    assert!(out.violations.is_empty(), "{:?}", out.violations);
    assert_eq!(
        out.intents,
        vec![ScriptIntent::PatchComponentJson {
            entity: hero,
            component: "combat.stats".to_string(),
            patch_json: r#"{"hp_bp":9250,"speed":6.0}"#.to_string(),
        }]
    );
}

#[test]
fn kv_enforces_capabilities_and_bounds_and_default_trait_unsupported() {
    let mut world = sample_world();
    let no_caps = BTreeSet::new();
    let mut core_no_cap = ScriptHostCore::new(
        sample_meta("no_caps", no_caps),
        ScriptLimits::default(),
        Tick::new(1),
    );
    {
        let mut session = core_no_cap.session(&mut world);
        let mut host = GuestHost::new(&mut session);
        assert_eq!(
            host.kv_get("checkpoint").unwrap_err().code(),
            "ERR_CAPABILITY_DENIED"
        );
        assert_eq!(
            host.kv_set("checkpoint", b"{}").unwrap_err().code(),
            "ERR_CAPABILITY_DENIED"
        );
    }

    let mut core = ScriptHostCore::new(
        sample_meta("bounds", all_caps()),
        ScriptLimits::default(),
        Tick::new(1),
    );
    {
        let mut session = core.session(&mut world);
        let mut host = GuestHost::new(&mut session);

        let too_long_key = "k".repeat(MAX_KV_KEY_BYTES + 1);
        assert_eq!(
            host.kv_set(&too_long_key, b"1").unwrap_err().code(),
            "ERR_INVALID_SCRIPT"
        );
        let too_big_val = vec![b'x'; MAX_KV_VALUE_BYTES + 1];
        assert_eq!(
            host.kv_set("valid_key", &too_big_val).unwrap_err().code(),
            "ERR_INVALID_SCRIPT"
        );
    }

    struct BareMockHost;
    impl ScriptHostApi for BareMockHost {
        fn get_pos(&mut self, _id: EntityId) -> Result<Option<Vec2>, ScriptError> {
            Ok(None)
        }
        fn get_hp_bp(&mut self, _id: EntityId) -> Result<Option<i64>, ScriptError> {
            Ok(None)
        }
        fn get_input(&mut self, _player_id: u8) -> Result<Option<ScriptInputState>, ScriptError> {
            Ok(None)
        }
        fn get_component_json(
            &mut self,
            _id: EntityId,
            _component: &str,
        ) -> Result<Option<String>, ScriptError> {
            Ok(None)
        }
        fn query_radius(
            &mut self,
            _center: Vec2,
            _radius: f32,
            _tag: &str,
            _max_results: u32,
        ) -> Result<Vec<EntityId>, ScriptError> {
            Ok(Vec::new())
        }
        fn query_aabb(
            &mut self,
            _bounds: ScriptAabb,
            _tag: &str,
            _max_results: u32,
        ) -> Result<Vec<EntityId>, ScriptError> {
            Ok(Vec::new())
        }
        fn query_tag(
            &mut self,
            _tag: &str,
            _max_results: u32,
        ) -> Result<Vec<EntityId>, ScriptError> {
            Ok(Vec::new())
        }
        fn query_raycast(
            &mut self,
            _origin: Vec2,
            _dir: Vec2,
            _max_distance: f32,
            _tag: &str,
            _max_results: u32,
        ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
            Ok(Vec::new())
        }
        fn query_shapecast(
            &mut self,
            _origin: Vec2,
            _dir: Vec2,
            _shape: ScriptCastShape,
            _max_distance: f32,
            _tag: &str,
            _max_results: u32,
        ) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
            Ok(Vec::new())
        }
        fn read_bus_events(
            &mut self,
            _kind: &str,
            _since_seq: u64,
            _max_results: u32,
        ) -> Result<Vec<ScriptBusEvent>, ScriptError> {
            Ok(Vec::new())
        }
        fn spawn_prefab(
            &mut self,
            _prefab: &str,
            _pos: Vec2,
        ) -> Result<Option<EntityId>, ScriptError> {
            Ok(None)
        }
        fn despawn(&mut self, _id: EntityId) -> Result<(), ScriptError> {
            Ok(())
        }
        fn patch_component_json(
            &mut self,
            _id: EntityId,
            _component: &str,
            _patch_json: &str,
        ) -> Result<(), ScriptError> {
            Ok(())
        }
        fn apply_impulse(&mut self, _id: EntityId, _dx: f32, _dy: f32) -> Result<(), ScriptError> {
            Ok(())
        }
        fn request_level_transition(
            &mut self,
            _level_id: &str,
            _entry_spawn: &str,
        ) -> Result<(), ScriptError> {
            Ok(())
        }
        fn emit_event(&mut self, _kind: &str, _payload_json: &str) -> Result<(), ScriptError> {
            Ok(())
        }
        fn emit_cue(
            &mut self,
            _cue_id: &str,
            _pos: Vec2,
            _intensity: f32,
        ) -> Result<(), ScriptError> {
            Ok(())
        }
        fn emit_ui_signal(&mut self, _key: &str, _value_json: &str) -> Result<(), ScriptError> {
            Ok(())
        }
        fn rng_next_u32(&mut self, _stream: u32) -> Result<u32, ScriptError> {
            Ok(0)
        }
    }

    let mut bare = BareMockHost;
    assert!(bare.kv_get("k").is_err());
    assert!(bare.kv_set("k", b"v").is_err());
}

#[test]
fn spatial_queries_and_intents_work_through_guest_host() {
    let mut world = sample_world();
    let mut core = ScriptHostCore::new(
        sample_meta("spatial_probe", all_caps()),
        ScriptLimits::default(),
        Tick::new(9),
    );

    {
        let mut session = core.session(&mut world);
        let mut host = GuestHost::new(&mut session);

        let nearby = host
            .query_radius(Vec2::new(0.0, 0.0), 20.0, "enemy", 16)
            .unwrap();
        assert_eq!(nearby, vec![EntityId::new(2, 1)]);

        let boxed = host
            .query_aabb(ScriptAabb::new(-5.0, -5.0, 50.0, 50.0), "enemy", 16)
            .unwrap();
        assert_eq!(boxed, vec![EntityId::new(2, 1), EntityId::new(3, 1)]);

        let tagged = host.query_tag("enemy", 16).unwrap();
        assert_eq!(tagged, vec![EntityId::new(2, 1), EntityId::new(3, 1)]);

        let rays = host
            .query_raycast(Vec2::ZERO, Vec2::new(1.0, 0.0), 50.0, "enemy", 8)
            .unwrap();
        assert_eq!(rays.len(), 1);
        assert_eq!(rays[0].entity, EntityId::new(2, 1));
        assert!((rays[0].distance - 10.0).abs() < 1e-4);

        let swept = host
            .query_shapecast(
                Vec2::ZERO,
                Vec2::new(1.0, 0.0),
                ScriptCastShape::Circle { radius: 1.0 },
                50.0,
                "enemy",
                8,
            )
            .unwrap();
        assert_eq!(swept.len(), 1);
        assert!((swept[0].distance - 9.0).abs() < 1e-4);

        let events = host.read_bus_events("wave_started", 0, 8).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].seq, 7);

        let _ = host.rng_next_u32(1).unwrap();
        let _ = host.spawn_prefab("spark", Vec2::new(1.0, 2.0)).unwrap();
        host.apply_impulse(EntityId::new(2, 1), 3.0, 0.0).unwrap();
        host.emit_cue("sfx_hit", Vec2::new(12.0, 0.0), 0.75)
            .unwrap();
        host.emit_ui_signal_json("banner", &json!({"msg": "wave"}))
            .unwrap();
        host.emit_event_json("hit_logged", &json!({"target": 2}))
            .unwrap();
        host.despawn(EntityId::new(3, 1)).unwrap();
    }

    let out = core.finish(Ok(()));
    assert!(out.violations.is_empty(), "{:?}", out.violations);
    assert_eq!(out.intents.len(), 6);
}

#[derive(Default, Debug)]
struct PatrolPlugin {
    ticks_seen: u32,
}

impl GuestPlugin for PatrolPlugin {
    fn on_load(&mut self, host: &mut GuestHost<'_>, level_id: &str) -> Result<(), ScriptError> {
        host.emit_event_json("plugin_loaded", &json!({ "level": level_id }))
    }

    fn on_tick(
        &mut self,
        host: &mut GuestHost<'_>,
        tick: u64,
        _dt_ticks: u32,
    ) -> Result<(), ScriptError> {
        self.ticks_seen += 1;
        let enemies = host.query_radius(Vec2::ZERO, 20.0, "enemy", 8)?;
        if let Some(&target) = enemies.first() {
            host.apply_impulse(target, 2.5, 0.0)?;
        }
        if tick == 2 {
            host.emit_cue("patrol_ping", Vec2::ZERO, 1.0)?;
        }
        Ok(())
    }
}

define_guest_plugin!(pub PatrolPluginAdapter, PatrolPlugin, "patrol_ai");
export_guest_plugin!(PatrolPlugin, "patrol_ai");

#[test]
fn macros_bridge_guest_plugin_into_static_plugin_host_and_script_registry() {
    let mut world = sample_world();
    let limits = ScriptLimits::default();

    let mut registry = ScriptRegistry::new();
    registry.register(Box::new(StaticPluginHost::new(
        PatrolPluginAdapter::boxed(),
        all_caps(),
        10_000,
        limits.clone(),
    )));

    let load_outputs = registry.run_all_loads("floor_01", &mut world, &limits);
    assert_eq!(load_outputs.len(), 1);
    assert!(load_outputs[0].violations.is_empty());
    assert_eq!(
        load_outputs[0].intents,
        vec![ScriptIntent::EmitEvent {
            kind: "plugin_loaded".to_string(),
            payload_json: r#"{"level":"floor_01"}"#.to_string(),
        }]
    );

    let tick_outputs = registry.run_all_ticks(Tick::new(2), 1, &mut world, &limits);
    assert_eq!(tick_outputs.len(), 1);
    assert!(tick_outputs[0].violations.is_empty());
    let merged = ScriptRegistry::collect_sorted_intents(&tick_outputs);
    assert_eq!(merged.len(), 2);
    assert!(registry.script_hashes().contains_key("patrol_ai"));

    let exported = aetheria_guest_plugin();
    assert_eq!(exported.id(), "patrol_ai");

    let expr_adapter = define_guest_plugin!(PatrolPlugin, "patrol_expr");
    let mut expr_host = StaticPluginHost::new(Box::new(expr_adapter), all_caps(), 10_000, limits);
    let expr_out = expr_host.execute_tick(Tick::new(1), 1, &mut world);
    assert!(expr_out.violations.is_empty());
    assert_eq!(expr_out.intents.len(), 1);
}
