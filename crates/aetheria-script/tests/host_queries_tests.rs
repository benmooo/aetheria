use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::{Tick, Vec2};
use aetheria_script::{
    OwnedScriptWorld, ScriptBusEvent, ScriptCapability, ScriptCastShape, ScriptError,
    ScriptHostApi, ScriptLimits, ScriptQueryBridge, StaticGuestPlugin, StaticPluginHost,
};

fn read_world_caps() -> BTreeSet<ScriptCapability> {
    [
        ScriptCapability::ReadWorld,
        ScriptCapability::EmitEvent,
        ScriptCapability::ApplyImpulse,
    ]
    .into_iter()
    .collect()
}

fn sample_owned_world() -> OwnedScriptWorld {
    let mut world = OwnedScriptWorld::default();
    let e_far = EntityId::new(10, 1);
    let e_near = EntityId::new(4, 2);
    let e_cuboid = EntityId::new(2, 1);
    let e_neutral = EntityId::new(8, 1);

    world.positions.insert(e_far, Vec2::new(60.0, 0.0));
    world.set_collider(e_far, ScriptCastShape::Circle { radius: 4.0 });
    world
        .tags
        .entry(e_far)
        .or_default()
        .insert("enemy".to_string());

    world.positions.insert(e_near, Vec2::new(20.0, 0.0));
    world.set_collider(e_near, ScriptCastShape::Circle { radius: 5.0 });
    world
        .tags
        .entry(e_near)
        .or_default()
        .insert("enemy".to_string());

    world.positions.insert(e_cuboid, Vec2::new(35.0, 8.0));
    world.set_collider(
        e_cuboid,
        ScriptCastShape::Cuboid {
            half_width: 3.0,
            half_height: 10.0,
        },
    );
    world
        .tags
        .entry(e_cuboid)
        .or_default()
        .insert("wall".to_string());

    world.positions.insert(e_neutral, Vec2::new(12.0, 0.0));
    world.set_collider(e_neutral, ScriptCastShape::Circle { radius: 2.0 });

    world.push_bus_event(ScriptBusEvent {
        tick: 5,
        seq: 12,
        kind: "damage_applied".to_string(),
        payload_json: r#"{"z":1,"a":-0}"#.to_string(),
    });
    world.push_bus_event(ScriptBusEvent {
        tick: 4,
        seq: 8,
        kind: "damage_applied".to_string(),
        payload_json: r#"{"hp_bp":9000}"#.to_string(),
    });
    world.push_bus_event(ScriptBusEvent {
        tick: 5,
        seq: 13,
        kind: "coin_picked".to_string(),
        payload_json: r#"{"gold_bp":1000}"#.to_string(),
    });
    world
}

struct QueryBridgePlugin {
    ray_hits: usize,
    shape_hits: usize,
    events_read: usize,
    first_payload: String,
}

impl QueryBridgePlugin {
    fn new() -> Self {
        Self {
            ray_hits: 0,
            shape_hits: 0,
            events_read: 0,
            first_payload: String::new(),
        }
    }
}

impl StaticGuestPlugin for QueryBridgePlugin {
    fn id(&self) -> &'static str {
        "query_bridge_plugin"
    }

    fn on_load(
        &mut self,
        _host: &mut dyn ScriptHostApi,
        _level_id: &str,
    ) -> Result<(), ScriptError> {
        Ok(())
    }

    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        _tick: u64,
        _dt_ticks: u32,
    ) -> Result<(), ScriptError> {
        let mut bridge = ScriptQueryBridge::new(host);
        let rays = bridge.query_raycast(
            Vec2::new(0.0, -0.0),
            Vec2::new(1.0, 0.0),
            100.0,
            "enemy",
            16,
        )?;
        self.ray_hits = rays.len();
        assert_eq!(rays[0].entity, EntityId::new(4, 2));
        assert!((rays[0].distance - 15.0).abs() < 1e-4);
        assert_eq!(rays[1].entity, EntityId::new(10, 1));
        assert!((rays[1].distance - 56.0).abs() < 1e-4);

        let swept = bridge.query_shapecast(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            ScriptCastShape::Circle { radius: 2.0 },
            100.0,
            "wall",
            8,
        )?;
        self.shape_hits = swept.len();
        assert_eq!(swept[0].entity, EntityId::new(2, 1));
        // Cuboid center x=35, half_width=3 -> expanded half_width=5 -> hits at x=30.
        assert!((swept[0].distance - 30.0).abs() < 1e-4);

        let events = bridge.read_bus_events("damage_applied", 8, 16)?;
        self.events_read = events.len();
        assert_eq!(events[0].seq, 8);
        assert_eq!(events[1].seq, 12);
        self.first_payload = events[1].payload_json.clone();
        assert_eq!(self.first_payload, r#"{"a":0.0,"z":1}"#);

        host.apply_impulse(rays[0].entity, 5.0, -0.0)?;
        Ok(())
    }
}

#[test]
fn static_plugin_executes_raycast_shapecast_and_read_bus_events_with_fuel() {
    let mut world = sample_owned_world();
    let mut host = StaticPluginHost::new(
        Box::new(QueryBridgePlugin::new()),
        read_world_caps(),
        1_000,
        ScriptLimits::default(),
    );
    let out = host.execute_tick(Tick::new(5), 1, &mut world);
    assert!(out.violations.is_empty(), "{:?}", out.violations);
    // 6 (raycast) + 6 (shapecast) + 4 (read_bus_events) + 2 (apply_impulse) = 18
    assert_eq!(out.fuel_consumed, 18);
    assert_eq!(out.intents.len(), 1);
}

struct ValidationProbePlugin {
    mode: &'static str,
}

impl StaticGuestPlugin for ValidationProbePlugin {
    fn id(&self) -> &'static str {
        "validation_probe"
    }

    fn on_load(
        &mut self,
        _host: &mut dyn ScriptHostApi,
        _level_id: &str,
    ) -> Result<(), ScriptError> {
        Ok(())
    }

    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        _tick: u64,
        _dt_ticks: u32,
    ) -> Result<(), ScriptError> {
        match self.mode {
            "nan_ray" => {
                let _ = host.query_raycast(Vec2::new(f32::NAN, 0.0), Vec2::X, 10.0, "", 4)?;
            }
            "zero_dir" => {
                let _ = host.query_raycast(Vec2::ZERO, Vec2::ZERO, 10.0, "", 4)?;
            }
            "bad_shape" => {
                let _ = host.query_shapecast(
                    Vec2::ZERO,
                    Vec2::X,
                    ScriptCastShape::Cuboid {
                        half_width: 0.0,
                        half_height: 2.0,
                    },
                    10.0,
                    "",
                    4,
                )?;
            }
            "cap_denied" => {
                let _ = host.read_bus_events("", 0, 4)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[test]
fn static_plugin_rejects_invalid_floats_bad_shapes_and_missing_read_world_cap() {
    let mut world = sample_owned_world();
    for (mode, expected_rule) in [
        ("nan_ray", "script_invalid_float"),
        ("zero_dir", "script_trapped"),
        ("bad_shape", "script_trapped"),
    ] {
        let mut host = StaticPluginHost::new(
            Box::new(ValidationProbePlugin { mode }),
            read_world_caps(),
            1_000,
            ScriptLimits::default(),
        );
        let out = host.execute_tick(Tick::new(1), 1, &mut world);
        assert_eq!(out.violations.len(), 1, "mode={mode}");
        assert_eq!(out.violations[0].rule_id, expected_rule, "mode={mode}");
    }

    let mut host_no_cap = StaticPluginHost::new(
        Box::new(ValidationProbePlugin { mode: "cap_denied" }),
        BTreeSet::new(),
        1_000,
        ScriptLimits::default(),
    );
    let out = host_no_cap.execute_tick(Tick::new(1), 1, &mut world);
    assert_eq!(out.violations.len(), 1);
    assert!(out.violations[0].detail.contains("ERR_CAPABILITY_DENIED"));
}

#[cfg(feature = "wasmtime-host")]
mod wasmtime_queries {
    use super::*;
    use aetheria_script::{ScriptIntent, WasmtimeHostConfig, WasmtimeScriptHost};

    #[test]
    fn wasmtime_guest_calls_query_raycast_query_shapecast_and_read_bus_events() {
        let wat = r#"
        (module
          (import "aetheria_host" "query_raycast"
            (func $query_raycast (param f32 f32 f32 f32 f32 i32 i32 i32 i32) (result i32)))
          (import "aetheria_host" "query_shapecast"
            (func $query_shapecast (param f32 f32 f32 f32 i32 f32 f32 f32 i32 i32 i32 i32) (result i32)))
          (import "aetheria_host" "read_bus_events"
            (func $read_bus_events (param i32 i32 i64 i32 i32 i32) (result i32)))
          (import "aetheria_host" "apply_impulse"
            (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
          (import "aetheria_host" "emit_event"
            (func $emit_event (param i32 i32 i32 i32) (result i32)))
          (memory (export "memory") 1)
          (data (i32.const 0) "enemy")
          (data (i32.const 16) "wall")
          (data (i32.const 32) "damage_applied")
          (data (i32.const 64) "bus_copy")
          ;; out_raycast at 256, out_shapecast at 512, out_events at 1024

          (func (export "on_tick") (param $tick i64) (param $dt i32) (result i32)
            (local $ray_n i32)
            (local $shape_n i32)
            (local $ev_len i32)
            (local $too_small i32)

            (local.set $ray_n
              (call $query_raycast
                (f32.const 0.0) (f32.const -0.0)
                (f32.const 1.0) (f32.const 0.0)
                (f32.const 100.0)
                (i32.const 0) (i32.const 5)
                (i32.const 8) (i32.const 256)))

            (local.set $shape_n
              (call $query_shapecast
                (f32.const 0.0) (f32.const 0.0)
                (f32.const 1.0) (f32.const 0.0)
                (i32.const 0) (f32.const 2.0) (f32.const 0.0)
                (f32.const 100.0)
                (i32.const 16) (i32.const 4)
                (i32.const 8) (i32.const 512)))

            ;; Buffer too small probe -> must return -2
            (local.set $too_small
              (call $read_bus_events
                (i32.const 32) (i32.const 14)
                (i64.const 8) (i32.const 8)
                (i32.const 1024) (i32.const 4)))

            ;; Full read into out_cap=1024
            (local.set $ev_len
              (call $read_bus_events
                (i32.const 32) (i32.const 14)
                (i64.const 8) (i32.const 8)
                (i32.const 1024) (i32.const 1024)))

            (if (i32.and
                  (i32.and (i32.eq (local.get $ray_n) (i32.const 2))
                           (i32.eq (local.get $shape_n) (i32.const 1)))
                  (i32.and (i32.eq (local.get $too_small) (i32.const -2))
                           (i32.gt_s (local.get $ev_len) (i32.const 0))))
              (then
                ;; Impulse entity 0 from raycast (index at 256, gen at 260) using distance at 264
                (drop (call $apply_impulse
                  (i32.load (i32.const 256))
                  (i32.load (i32.const 260))
                  (f32.load (i32.const 264))
                  (f32.load (i32.const 520)))) ;; shapecast distance at 512+8
                (drop (call $emit_event
                  (i32.const 64) (i32.const 8)
                  (i32.const 1024) (local.get $ev_len)))
              )
            )
            (i32.const 0)
          )
        )
        "#;

        let wasm = wat::parse_str(wat).expect("valid WAT");
        let mut host = WasmtimeScriptHost::from_wasm_bytes(
            "wasmtime_queries",
            &wasm,
            read_world_caps(),
            100_000,
            WasmtimeHostConfig::deterministic(),
        )
        .expect("compile host");

        let mut world = sample_owned_world();
        let out = host.execute_tick(Tick::new(5), 1, &mut world);
        assert!(
            out.violations.is_empty(),
            "violations: {:?}",
            out.violations
        );
        assert_eq!(out.intents.len(), 2);

        match &out.intents[0] {
            ScriptIntent::ApplyImpulse { entity, dx, dy } => {
                assert_eq!(*entity, EntityId::new(4, 2));
                assert!((dx - 15.0).abs() < 1e-4);
                assert!((dy - 30.0).abs() < 1e-4);
            }
            other => panic!("expected ApplyImpulse, got {other:?}"),
        }
        match &out.intents[1] {
            ScriptIntent::EmitEvent { kind, payload_json } => {
                assert_eq!(kind, "bus_copy");
                assert!(payload_json.contains(r#""seq":8"#));
                assert!(payload_json.contains(r#""seq":12"#));
                assert!(!payload_json.contains("coin_picked"));
            }
            other => panic!("expected EmitEvent, got {other:?}"),
        }
    }
}
