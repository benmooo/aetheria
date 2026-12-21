//! Native-only `.wat` -> `.wasm` integration tests for [`WasmtimeScriptHost`].

#![cfg(feature = "wasmtime-host")]

use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::{Tick, Vec2};
use aetheria_script::{
    ScriptCapability, ScriptHost, ScriptIntent, ScriptLimits, ScriptRegistry, ScriptWorldView,
    WasmtimeHostConfig, WasmtimeScriptHost,
};

struct TestWorld {
    pos: Vec2,
    hp_bp: i64,
    radius_hits: Vec<EntityId>,
    rng_state: u32,
}

impl Default for TestWorld {
    fn default() -> Self {
        Self {
            pos: Vec2::new(24.0, -0.0),
            hp_bp: 4_200,
            radius_hits: vec![EntityId::new(7, 1), EntityId::new(2, 1)],
            rng_state: 0x1234_5678,
        }
    }
}

impl ScriptWorldView for TestWorld {
    fn get_pos(&self, _id: EntityId) -> Option<Vec2> {
        Some(self.pos)
    }

    fn get_hp_bp(&self, _id: EntityId) -> Option<i64> {
        Some(self.hp_bp)
    }

    fn query_radius(
        &self,
        _center: Vec2,
        _radius: f32,
        _tag: &str,
        _max_results: u32,
    ) -> Vec<EntityId> {
        self.radius_hits.clone()
    }

    fn rng_next_u32(&mut self, stream: u32) -> u32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1664525)
            .wrapping_add(1013904223 ^ stream);
        self.rng_state
    }

    fn to_owned_snapshot(&self) -> aetheria_script::OwnedScriptWorld {
        let mut owned = aetheria_script::OwnedScriptWorld {
            rng_seed: 0xAE74_E21A_0000_0001,
            ..Default::default()
        };
        owned.positions.insert(EntityId::new(1, 1), self.pos);
        owned.hp_bp.insert(EntityId::new(1, 1), self.hp_bp);
        for &id in &self.radius_hits {
            owned.positions.insert(id, Vec2::new(8.0, 8.0));
            owned
                .tags
                .entry(id)
                .or_default()
                .insert("enemy".to_string());
        }
        owned
    }
}

fn all_caps() -> BTreeSet<ScriptCapability> {
    [
        ScriptCapability::ReadWorld,
        ScriptCapability::ApplyImpulse,
        ScriptCapability::SpawnPrefab,
        ScriptCapability::EmitEvent,
        ScriptCapability::Rng,
    ]
    .into_iter()
    .collect()
}

fn build_host(
    id: &str,
    wat_src: &str,
    caps: BTreeSet<ScriptCapability>,
    fuel: u64,
) -> WasmtimeScriptHost {
    let wasm = wat::parse_str(wat_src).expect("valid WAT fixture");
    WasmtimeScriptHost::from_wasm_bytes(id, &wasm, caps, fuel, WasmtimeHostConfig::deterministic())
        .expect("compile wasm host")
}

#[test]
fn boss_phase_guest_reads_world_draws_rng_and_emits_intents() {
    let wat = r#"
    (module
      (import "aetheria_host" "get_pos" (func $get_pos (param i32 i32 i32) (result i32)))
      (import "aetheria_host" "get_hp_bp" (func $get_hp_bp (param i32 i32) (result i64)))
      (import "aetheria_host" "query_radius" (func $query_radius (param f32 f32 f32 i32 i32 i32 i32) (result i32)))
      (import "aetheria_host" "apply_impulse" (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
      (import "aetheria_host" "spawn_prefab" (func $spawn_prefab (param i32 i32 f32 f32) (result i32)))
      (import "aetheria_host" "emit_event" (func $emit_event (param i32 i32 i32 i32) (result i32)))
      (import "aetheria_host" "rng_next_u32" (func $rng_next_u32 (param i32) (result i32)))
      (memory (export "memory") 1)
      ;; Strings in linear memory
      (data (i32.const 64) "enemy")          ;; len 5
      (data (i32.const 80) "bolt_energy")    ;; len 11
      (data (i32.const 96) "boss_phase2")    ;; len 11
      (data (i32.const 112) "{\"phase\":2}")  ;; len 11

      (func (export "on_tick") (param $tick i64) (param $dt i32) (result i32)
        (local $hp i64)
        (local $hits i32)
        (local $roll i32)
        ;; Read pos into ptr 0
        (drop (call $get_pos (i32.const 1) (i32.const 1) (i32.const 0)))
        ;; Read hp
        (local.set $hp (call $get_hp_bp (i32.const 1) (i32.const 1)))
        ;; Query radius into ptr 16
        (local.set $hits (call $query_radius (f32.const 0.0) (f32.const 0.0) (f32.const 128.0) (i32.const 64) (i32.const 5) (i32.const 16) (i32.const 16)))
        ;; Draw deterministic rng
        (local.set $roll (call $rng_next_u32 (i32.const 7)))
        ;; Only act if hp < 5000 and hits == 2
        (if (i32.and (i64.lt_s (local.get $hp) (i64.const 5000)) (i32.eq (local.get $hits) (i32.const 2)))
          (then
            ;; Apply impulse using sorted first entity from query_radius (index 2, gen 1) + -0.0 normalization check
            (drop (call $apply_impulse (i32.load (i32.const 16)) (i32.load (i32.const 20)) (f32.const -0.0) (f32.const 15.0)))
            (drop (call $spawn_prefab (i32.const 80) (i32.const 11) (f32.const 32.0) (f32.const -0.0)))
            (drop (call $emit_event (i32.const 96) (i32.const 11) (i32.const 112) (i32.const 11)))
          )
        )
        (i32.const 0)
      )
    )
    "#;

    let mut host = build_host("boss_phase2", wat, all_caps(), 100_000);
    let mut world = TestWorld::default();
    let out = host.execute_tick(Tick::new(10), 1, &mut world);

    assert!(
        out.violations.is_empty(),
        "violations: {:?}",
        out.violations
    );
    assert!(out.fuel_consumed > 0);
    assert_eq!(out.intents.len(), 3);

    match &out.intents[0] {
        ScriptIntent::ApplyImpulse { entity, dx, dy } => {
            // `query_radius` sorted [e7@1, e2@1] -> e2@1 first!
            assert_eq!(*entity, EntityId::new(2, 1));
            assert_eq!(
                dx.to_bits(),
                0.0_f32.to_bits(),
                "-0.0 must normalize to +0.0"
            );
            assert_eq!(*dy, 15.0);
        }
        other => panic!("expected ApplyImpulse, got {other:?}"),
    }
    match &out.intents[1] {
        ScriptIntent::SpawnPrefab { prefab, pos } => {
            assert_eq!(prefab, "bolt_energy");
            assert_eq!(pos.x, 32.0);
            assert_eq!(pos.y.to_bits(), 0.0_f32.to_bits());
        }
        other => panic!("expected SpawnPrefab, got {other:?}"),
    }
    assert_eq!(
        out.intents[2],
        ScriptIntent::EmitEvent {
            kind: "boss_phase2".to_string(),
            payload_json: r#"{"phase":2}"#.to_string(),
        }
    );
}

#[test]
fn infinite_loop_guest_traps_with_fuel_exhausted_and_zero_partial_mutations() {
    let wat = r#"
    (module
      (import "aetheria_host" "apply_impulse" (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
      (memory (export "memory") 1)
      (func (export "on_tick") (param i64 i32) (result i32)
        ;; Emit a valid intent BEFORE looping infinitely — must be rolled back!
        (drop (call $apply_impulse (i32.const 1) (i32.const 1) (f32.const 5.0) (f32.const 5.0)))
        (loop $forever
          (br $forever)
        )
        (i32.const 0)
      )
    )
    "#;

    let mut host = build_host("looper", wat, all_caps(), 500);
    let mut world = TestWorld::default();
    let out = host.execute_tick(Tick::new(42), 1, &mut world);

    assert!(
        out.intents.is_empty(),
        "partial intents must be discarded atomically"
    );
    assert_eq!(out.violations.len(), 1);
    assert_eq!(out.violations[0].rule_id, "script_fuel_exhausted");
    assert_eq!(out.violations[0].tick, Tick::new(42));
}

#[test]
fn nan_and_inf_impulse_guest_rejected_with_script_invalid_float() {
    for expr in ["f32.const nan", "f32.const inf", "f32.const -inf"] {
        let wat = format!(
            r#"
            (module
              (import "aetheria_host" "apply_impulse" (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
              (memory (export "memory") 1)
              (func (export "on_tick") (param i64 i32) (result i32)
                (drop (call $apply_impulse (i32.const 1) (i32.const 1) ({expr}) (f32.const 1.0)))
                (i32.const 0)
              )
            )
            "#
        );
        let mut host = build_host("nan_guest", &wat, all_caps(), 50_000);
        let mut world = TestWorld::default();
        let out = host.execute_tick(Tick::new(3), 1, &mut world);
        assert!(out.intents.is_empty());
        assert_eq!(out.violations.len(), 1);
        assert_eq!(out.violations[0].rule_id, "script_invalid_float");
    }
}

#[test]
fn unauthorized_spawn_prefab_rejected_with_capability_denied() {
    let wat = r#"
    (module
      (import "aetheria_host" "apply_impulse" (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
      (import "aetheria_host" "spawn_prefab" (func $spawn_prefab (param i32 i32 f32 f32) (result i32)))
      (memory (export "memory") 1)
      (data (i32.const 0) "slime")
      (func (export "on_tick") (param i64 i32) (result i32)
        ;; Valid authorized call before unauthorized call — must roll back!
        (drop (call $apply_impulse (i32.const 1) (i32.const 1) (f32.const 2.0) (f32.const 0.0)))
        (drop (call $spawn_prefab (i32.const 0) (i32.const 5) (f32.const 0.0) (f32.const 0.0)))
        (i32.const 0)
      )
    )
    "#;

    let caps: BTreeSet<ScriptCapability> = [ScriptCapability::ApplyImpulse].into_iter().collect();
    let mut host = build_host("limited_guest", wat, caps, 50_000);
    let mut world = TestWorld::default();
    let out = host.execute_tick(Tick::new(1), 1, &mut world);

    assert!(
        out.intents.is_empty(),
        "must discard prior intent on cap denial"
    );
    assert_eq!(out.violations.len(), 1);
    assert!(
        out.violations[0].detail.contains("ERR_CAPABILITY_DENIED"),
        "expected ERR_CAPABILITY_DENIED in detail: {}",
        out.violations[0].detail
    );
}

#[test]
fn memory_bomb_guest_contained_by_store_limits() {
    // Attempt to grow linear memory by 512 pages (32 MiB > 16 MiB cap).
    // With `trap_on_grow_failure(false)`, `memory.grow` returns -1 cleanly.
    let wat = r#"
    (module
      (memory (export "memory") 1)
      (func (export "on_tick") (param i64 i32) (result i32)
        (local $res i32)
        (local.set $res (memory.grow (i32.const 512)))
        ;; Return 0 iff memory.grow was denied (-1)
        (if (result i32) (i32.eq (local.get $res) (i32.const -1))
          (then (i32.const 0))
          (else (i32.const 99))
        )
      )
    )
    "#;

    let mut host = build_host("mem_bomb", wat, all_caps(), 50_000);
    let mut world = TestWorld::default();
    let out = host.execute_tick(Tick::new(1), 1, &mut world);
    assert!(
        out.violations.is_empty(),
        "memory cap should deny growth cleanly"
    );
}

#[test]
fn hot_reload_v1_to_v2_and_trapping_v3_retains_v2() {
    let make_event_wat = |kind: &str| {
        format!(
            r#"
            (module
              (import "aetheria_host" "emit_event" (func $emit_event (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "{kind}")
              (data (i32.const 16) "{{}}")
              (func (export "on_tick") (param i64 i32) (result i32)
                (drop (call $emit_event (i32.const 0) (i32.const {klen}) (i32.const 16) (i32.const 2)))
                (i32.const 0)
              )
            )
            "#,
            klen = kind.len()
        )
    };
    let trap_wat = r#"
    (module
      (memory (export "memory") 1)
      (func (export "on_tick") (param i64 i32) (result i32)
        (unreachable)
      )
    )
    "#;

    let limits = ScriptLimits::default();
    let mut world = TestWorld::default();
    let mut registry = ScriptRegistry::new();

    let v1 = build_host("boss", &make_event_wat("v1"), all_caps(), 50_000);
    let v2 = build_host("boss", &make_event_wat("v2"), all_caps(), 50_000);
    let v2_hash = v2.meta().blake3_hash;
    let v3_trap = build_host("boss", trap_wat, all_caps(), 50_000);

    registry.register(Box::new(v1));
    registry.stage_reload(Box::new(v2));
    registry
        .commit_reload("boss", Some((&mut world, Tick::new(2), 1)), &limits)
        .expect("v2 reload should succeed");
    assert_eq!(registry.script_hashes()["boss"], v2_hash);

    // Stage trapping v3 -> rejected on dry-run, v2 remains active.
    registry.stage_reload(Box::new(v3_trap));
    let err = registry
        .commit_reload("boss", Some((&mut world, Tick::new(3), 1)), &limits)
        .expect_err("v3 trap must fail dry-run");
    assert_eq!(err.code(), "script_trapped");
    assert_eq!(registry.script_hashes()["boss"], v2_hash);

    let out = registry.run_all_ticks(Tick::new(4), 1, &mut world, &limits);
    assert_eq!(out[0].intents.len(), 1);
    assert_eq!(
        out[0].intents[0],
        ScriptIntent::EmitEvent {
            kind: "v2".to_string(),
            payload_json: "{}".to_string(),
        }
    );
}

#[test]
fn two_fresh_runs_produce_identical_output_and_fuel_consumed() {
    let wat = r#"
    (module
      (import "aetheria_host" "rng_next_u32" (func $rng_next_u32 (param i32) (result i32)))
      (import "aetheria_host" "apply_impulse" (func $apply_impulse (param i32 i32 f32 f32) (result i32)))
      (memory (export "memory") 1)
      (func (export "on_tick") (param $tick i64) (param $dt i32) (result i32)
        (local $r i32)
        (local.set $r (call $rng_next_u32 (i32.const 3)))
        (drop (call $apply_impulse
          (i32.const 1)
          (i32.const 1)
          (f32.convert_i32_u (i32.and (local.get $r) (i32.const 255)))
          (f32.convert_i32_u (i32.and (i32.shr_u (local.get $r) (i32.const 8)) (i32.const 255)))
        ))
        (i32.const 0)
      )
    )
    "#;

    let mut host_a = build_host("det", wat, all_caps(), 100_000);
    let mut host_b = build_host("det", wat, all_caps(), 100_000);
    let mut world_a = TestWorld::default();
    let mut world_b = TestWorld::default();

    let out_a = host_a.execute_tick(Tick::new(55), 1, &mut world_a);
    let out_b = host_b.execute_tick(Tick::new(55), 1, &mut world_b);
    assert_eq!(out_a, out_b);
    assert_eq!(out_a.fuel_consumed, out_b.fuel_consumed);
}
