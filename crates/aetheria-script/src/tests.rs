use super::*;
use aetheria_ecs::EntityId;
use aetheria_math::{StateHash, Tick, Vec2};
use std::collections::BTreeSet;

struct MockWorld {
    query_results: Vec<EntityId>,
    pos: Option<Vec2>,
    hp_bp: Option<i64>,
    rng_state: u32,
}

impl Default for MockWorld {
    fn default() -> Self {
        Self {
            query_results: Vec::new(),
            pos: Some(Vec2::new(10.0, -0.0)),
            hp_bp: Some(5_000),
            rng_state: 42,
        }
    }
}

impl ScriptWorldView for MockWorld {
    fn get_pos(&self, _id: EntityId) -> Option<Vec2> {
        self.pos
    }

    fn get_hp_bp(&self, _id: EntityId) -> Option<i64> {
        self.hp_bp
    }

    fn query_radius(
        &self,
        _center: Vec2,
        _radius: f32,
        _tag: &str,
        _max_results: u32,
    ) -> Vec<EntityId> {
        self.query_results.clone()
    }

    fn rng_next_u32(&mut self, stream: u32) -> u32 {
        self.rng_state = self
            .rng_state
            .wrapping_add(stream.wrapping_mul(31) ^ 0x9e37);
        self.rng_state
    }
}

struct ClosureHost<F> {
    meta: ScriptModuleMeta,
    f: F,
}

impl<F> ScriptHost for ClosureHost<F>
where
    F: FnMut(Tick, u32, &mut HostGuard<'_>) -> Result<(), ScriptError> + Send,
{
    fn meta(&self) -> &ScriptModuleMeta {
        &self.meta
    }

    fn on_tick(
        &mut self,
        tick: Tick,
        dt_ticks: u32,
        guard: &mut HostGuard<'_>,
    ) -> Result<(), ScriptError> {
        (self.f)(tick, dt_ticks, guard)
    }
}

fn meta_with_caps(
    id: &str,
    hash_byte: u8,
    fuel: u64,
    caps: &[ScriptCapability],
) -> ScriptModuleMeta {
    ScriptModuleMeta {
        module_id: id.to_string(),
        blake3_hash: StateHash::from_bytes([hash_byte; 32]),
        fuel_per_tick: fuel,
        script_priority: 0,
        capabilities: caps.iter().copied().collect(),
    }
}

fn all_caps() -> Vec<ScriptCapability> {
    vec![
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
}

fn sample_entity(id: EntityId, hp_bp: i64, max_hp_bp: i64, dist: f32) -> BehaviorEntityContext {
    let mut tags = BTreeSet::new();
    tags.insert("enemy".to_string());
    let mut keys = BTreeSet::new();
    keys.insert("key_bronze".to_string());
    BehaviorEntityContext {
        entity_id: id,
        hp_bp,
        max_hp_bp,
        distance_to_target: dist,
        tags,
        keys,
        state: "chase".to_string(),
        fired_triggers: vec![
            Trigger::OnSpawn,
            Trigger::OnHit,
            Trigger::OnCooldownReady("primary".to_string()),
            Trigger::OnEnterRoom("room_2".to_string()),
            Trigger::OnStateEnter("chase".to_string()),
        ],
    }
}

#[test]
fn wiring_smoke() {
    assert_eq!(crate_name(), "aetheria-script");
    assert_eq!(aetheria_ecs::crate_name(), "aetheria-ecs");
    assert_eq!(
        ScriptCapability::parse("read_world"),
        Some(ScriptCapability::ReadWorld)
    );
    assert_eq!(
        ScriptCapability::parse("apply_impulse"),
        Some(ScriptCapability::ApplyImpulse)
    );
    assert_eq!(
        ScriptCapability::parse("spawn_prefab"),
        Some(ScriptCapability::SpawnPrefab)
    );
    assert_eq!(
        ScriptCapability::parse("emit_event"),
        Some(ScriptCapability::EmitEvent)
    );
    assert_eq!(ScriptCapability::parse("rng"), Some(ScriptCapability::Rng));
    assert_eq!(ScriptCapability::parse("fs_read"), None);
}

#[test]
fn behavior_ir_triggers_predicates_and_actions() {
    let program = BehaviorProgram {
        program_id: "boss_phase1".to_string(),
        rules: vec![BehaviorRule {
            id: "phase_burst".to_string(),
            priority: 1,
            trigger: Trigger::OnTickInterval {
                interval_ticks: 10,
                offset_ticks: 5,
            },
            predicate: Predicate::All(vec![
                Predicate::Always,
                Predicate::HpPctLt(60),
                Predicate::HpBpLe(5_500),
                Predicate::DistanceLe(64.0),
                Predicate::HasTag("enemy".to_string()),
                Predicate::HasKey("key_bronze".to_string()),
                Predicate::StateIs("chase".to_string()),
                Predicate::Any(vec![
                    Predicate::StateIs("dead".to_string()),
                    Predicate::Not(Box::new(Predicate::HasTag("invuln".to_string()))),
                ]),
            ]),
            actions: vec![
                Action::SpawnProjectile {
                    prefab: "bolt_energy".to_string(),
                    speed: -0.0,
                    damage_bp: 1200,
                },
                Action::ApplyStatus {
                    kind: "haste".to_string(),
                    duration_ticks: 30,
                    potency_bp: 200,
                },
                Action::ModifyStatBp {
                    stat: "hp_bp".to_string(),
                    delta_bp: -100,
                },
                Action::EmitCue {
                    cue_id: "sfx_pulse_fire".to_string(),
                },
                Action::EmitEvent {
                    kind: "boss_burst".to_string(),
                    payload_json: r#"{"count":3}"#.to_string(),
                },
                Action::TransitionState {
                    state: "recover".to_string(),
                },
                Action::SetCooldown {
                    slot: "primary".to_string(),
                    ticks: 45,
                },
                Action::ApplyImpulse { dx: 12.0, dy: -0.0 },
            ],
        }],
    };

    let compiled = program
        .compile_and_validate(&ScriptLimits::default())
        .unwrap();
    let entity = sample_entity(EntityId::new(2, 1), 5_000, 10_000, 40.0);

    // Tick 14 does not match offset=5, interval=10.
    let miss = BehaviorVm::evaluate(
        &compiled,
        &BehaviorContext {
            tick: Tick::new(14),
            entities: std::slice::from_ref(&entity),
        },
    );
    assert!(miss.is_empty());

    // Tick 15 matches.
    let intents = BehaviorVm::evaluate(
        &compiled,
        &BehaviorContext {
            tick: Tick::new(15),
            entities: std::slice::from_ref(&entity),
        },
    );
    assert_eq!(intents.len(), 8);

    // Verify `-0.0` was normalized to `+0.0`.
    match &intents[0] {
        ScriptIntent::SpawnProjectile { speed, .. } => {
            assert_eq!(speed.to_bits(), 0.0_f32.to_bits());
        }
        other => panic!("expected SpawnProjectile, got {other:?}"),
    }
    match &intents[7] {
        ScriptIntent::ApplyImpulse { dy, .. } => {
            assert_eq!(dy.to_bits(), 0.0_f32.to_bits());
        }
        other => panic!("expected ApplyImpulse, got {other:?}"),
    }
}

#[test]
fn behavior_ir_deterministic_order_priority_rule_entity() {
    let program = BehaviorProgram {
        program_id: "order_test".to_string(),
        rules: vec![
            BehaviorRule {
                id: "low_prio_first_declared".to_string(),
                priority: 10,
                trigger: Trigger::OnSpawn,
                predicate: Predicate::Always,
                actions: vec![Action::EmitCue {
                    cue_id: "p10_r0".to_string(),
                }],
            },
            BehaviorRule {
                id: "high_prio_a".to_string(),
                priority: 1,
                trigger: Trigger::OnSpawn,
                predicate: Predicate::Always,
                actions: vec![Action::EmitCue {
                    cue_id: "p1_r1".to_string(),
                }],
            },
            BehaviorRule {
                id: "high_prio_b".to_string(),
                priority: 1,
                trigger: Trigger::OnSpawn,
                predicate: Predicate::Always,
                actions: vec![Action::EmitCue {
                    cue_id: "p1_r2".to_string(),
                }],
            },
        ],
    };

    let compiled = program
        .compile_and_validate(&ScriptLimits::default())
        .unwrap();
    let e_high = sample_entity(EntityId::new(5, 1), 100, 100, 0.0);
    let e_low = sample_entity(EntityId::new(1, 2), 100, 100, 0.0);

    let intents = BehaviorVm::evaluate(
        &compiled,
        &BehaviorContext {
            tick: Tick::ZERO,
            entities: &[e_high, e_low],
        },
    );

    let summary: Vec<(EntityId, &str)> = intents
        .iter()
        .map(|i| match i {
            ScriptIntent::EmitCue { entity, cue_id } => (*entity, cue_id.as_str()),
            other => panic!("unexpected intent: {other:?}"),
        })
        .collect();

    assert_eq!(
        summary,
        vec![
            (EntityId::new(1, 2), "p1_r1"),
            (EntityId::new(5, 1), "p1_r1"),
            (EntityId::new(1, 2), "p1_r2"),
            (EntityId::new(5, 1), "p1_r2"),
            (EntityId::new(1, 2), "p10_r0"),
            (EntityId::new(5, 1), "p10_r0"),
        ]
    );
}

#[test]
fn behavior_ir_validation_rejects_bad_inputs() {
    let limits = ScriptLimits {
        max_predicate_depth: 2,
        max_rules_per_program: 2,
        max_actions_per_rule: 2,
        max_event_bytes: 8,
        ..ScriptLimits::default()
    };

    // Zero interval.
    let bad_interval = BehaviorProgram {
        program_id: "bad".to_string(),
        rules: vec![BehaviorRule {
            id: "r0".to_string(),
            priority: 0,
            trigger: Trigger::OnTickInterval {
                interval_ticks: 0,
                offset_ticks: 0,
            },
            predicate: Predicate::Always,
            actions: vec![],
        }],
    };
    assert_eq!(
        bad_interval
            .compile_and_validate(&limits)
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );

    // NaN distance.
    let bad_float = BehaviorProgram {
        program_id: "bad".to_string(),
        rules: vec![BehaviorRule {
            id: "r0".to_string(),
            priority: 0,
            trigger: Trigger::OnHit,
            predicate: Predicate::DistanceLe(f32::NAN),
            actions: vec![],
        }],
    };
    assert_eq!(
        bad_float.compile_and_validate(&limits).unwrap_err().code(),
        "script_invalid_float"
    );

    // Depth overflow.
    let bad_depth = BehaviorProgram {
        program_id: "bad".to_string(),
        rules: vec![BehaviorRule {
            id: "r0".to_string(),
            priority: 0,
            trigger: Trigger::OnHit,
            predicate: Predicate::Not(Box::new(Predicate::Not(Box::new(Predicate::Not(
                Box::new(Predicate::Always),
            ))))),
            actions: vec![],
        }],
    };
    assert_eq!(
        bad_depth.compile_and_validate(&limits).unwrap_err().code(),
        "ERR_INVALID_SCRIPT"
    );

    // Event payload byte limit.
    let bad_payload = BehaviorProgram {
        program_id: "bad".to_string(),
        rules: vec![BehaviorRule {
            id: "r0".to_string(),
            priority: 0,
            trigger: Trigger::OnHit,
            predicate: Predicate::Always,
            actions: vec![Action::EmitEvent {
                kind: "k".to_string(),
                payload_json: "0123456789".to_string(),
            }],
        }],
    };
    assert_eq!(
        bad_payload
            .compile_and_validate(&limits)
            .unwrap_err()
            .code(),
        "ERR_PAYLOAD_TOO_LARGE"
    );

    // HpPctLt > 100.
    let bad_pct = BehaviorProgram {
        program_id: "bad".to_string(),
        rules: vec![BehaviorRule {
            id: "r0".to_string(),
            priority: 0,
            trigger: Trigger::OnHit,
            predicate: Predicate::HpPctLt(150),
            actions: vec![],
        }],
    };
    assert_eq!(
        bad_pct.compile_and_validate(&limits).unwrap_err().code(),
        "ERR_INVALID_SCRIPT"
    );
}

#[test]
fn host_guard_capability_denials() {
    let meta = meta_with_caps("telemetry_only", 1, 100, &[ScriptCapability::ReadWorld]);
    let limits = ScriptLimits::default();
    let mut world = MockWorld::default();
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(3));

    assert!(guard.get_pos(EntityId::new(0, 1)).is_ok());
    assert_eq!(
        guard
            .apply_impulse(EntityId::new(0, 1), 1.0, 0.0)
            .unwrap_err()
            .code(),
        "ERR_CAPABILITY_DENIED"
    );
    assert_eq!(
        guard.spawn_prefab("slime", Vec2::ZERO).unwrap_err().code(),
        "ERR_CAPABILITY_DENIED"
    );
    assert_eq!(
        guard.emit_event("ev", "{}").unwrap_err().code(),
        "ERR_CAPABILITY_DENIED"
    );
    assert_eq!(
        guard.rng_next_u32(0).unwrap_err().code(),
        "ERR_CAPABILITY_DENIED"
    );
}

#[test]
fn host_guard_float_validation_and_signed_zero_normalization() {
    let meta = meta_with_caps("m", 2, 100, &all_caps());
    let limits = ScriptLimits::default();
    let mut world = MockWorld::default();
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(1));

    // Read normalizes `-0.0`.
    let pos = guard.get_pos(EntityId::new(0, 1)).unwrap().unwrap();
    assert_eq!(pos.y.to_bits(), 0.0_f32.to_bits());

    // Write normalizes `-0.0`.
    guard.apply_impulse(EntityId::new(0, 1), -0.0, 5.0).unwrap();
    guard.spawn_prefab("coin", Vec2::new(-0.0, -0.0)).unwrap();

    // Non-finite floats rejected with `script_invalid_float`.
    assert_eq!(
        guard
            .apply_impulse(EntityId::new(0, 1), f32::NAN, 0.0)
            .unwrap_err()
            .code(),
        "script_invalid_float"
    );
    assert_eq!(
        guard
            .spawn_prefab("coin", Vec2::new(f32::INFINITY, 0.0))
            .unwrap_err()
            .code(),
        "script_invalid_float"
    );
    assert_eq!(
        guard
            .query_radius(Vec2::ZERO, f32::NEG_INFINITY, "", 10)
            .unwrap_err()
            .code(),
        "script_invalid_float"
    );

    // Because errors occurred, finishing with Err discards pending intents and records violation.
    let out = guard.finish(Err(ScriptError::InvalidFloat {
        field: "test".to_string(),
        value_bits: f32::NAN.to_bits(),
    }));
    assert!(out.intents.is_empty());
    assert!(
        out.violations
            .iter()
            .any(|v| v.rule_id == "script_invalid_float")
    );
}

#[test]
fn host_guard_query_clamping_and_sorting() {
    let meta = meta_with_caps("q", 3, 1_000, &[ScriptCapability::ReadWorld]);
    let limits = ScriptLimits::default();
    let mut world = MockWorld {
        query_results: (0..200_u32).rev().map(|i| EntityId::new(i, 1)).collect(),
        ..MockWorld::default()
    };
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(1));
    let ids = guard.query_radius(Vec2::ZERO, 100.0, "enemy", 999).unwrap();
    assert_eq!(ids.len(), limits.max_query_results as usize);
    assert_eq!(ids.first(), Some(&EntityId::new(0, 1)));
    assert_eq!(ids.last(), Some(&EntityId::new(127, 1)));
}

#[test]
fn host_guard_event_caps() {
    let meta = meta_with_caps("ev", 4, 1_000, &[ScriptCapability::EmitEvent]);
    let limits = ScriptLimits {
        max_event_bytes: 16,
        max_events_per_tick: 2,
        ..ScriptLimits::default()
    };
    let mut world = MockWorld::default();
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(1));

    assert_eq!(
        guard
            .emit_event("big", "0123456789abcdefX")
            .unwrap_err()
            .code(),
        "ERR_PAYLOAD_TOO_LARGE"
    );
    guard.emit_event("ok", "{}").unwrap();
    guard.emit_event("ok", "{}").unwrap();
    assert_eq!(
        guard.emit_event("too_many", "{}").unwrap_err().code(),
        "ERR_EVENT_CAP_EXCEEDED"
    );
}

#[test]
fn host_guard_atomic_trap_and_fuel_exhaustion_rollback() {
    // Trap discards all queued intents from the failing tick.
    let meta = meta_with_caps("trapper", 5, 100, &all_caps());
    let limits = ScriptLimits::default();
    let mut world = MockWorld::default();
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(9));
    guard.apply_impulse(EntityId::new(0, 1), 1.0, 2.0).unwrap();
    guard.spawn_prefab("spark", Vec2::ZERO).unwrap();
    let trap_out = guard.finish(Err(ScriptError::Trapped {
        module_id: "trapper".to_string(),
        tick: Tick::new(9),
        reason: "unreachable".to_string(),
    }));
    assert!(trap_out.intents.is_empty());
    assert_eq!(trap_out.violations.len(), 1);
    assert_eq!(trap_out.violations[0].rule_id, "script_trapped");

    // Fuel exhaustion discards all queued intents from the failing tick.
    let meta_fuel = meta_with_caps("looper", 6, 10, &all_caps());
    let mut guard2 = HostGuard::new(&meta_fuel, &limits, &mut world, Tick::new(10));
    guard2.apply_impulse(EntityId::new(0, 1), 1.0, 2.0).unwrap();
    let err = guard2.consume_fuel(100).unwrap_err();
    assert_eq!(err.code(), "script_fuel_exhausted");
    let fuel_out = guard2.finish(Err(err));
    assert!(fuel_out.intents.is_empty());
    assert_eq!(fuel_out.violations[0].rule_id, "script_fuel_exhausted");
}

#[test]
fn script_registry_hot_reload_swap_and_rollback_on_failure() {
    let mut registry = ScriptRegistry::new();
    let limits = ScriptLimits::default();
    let mut world = MockWorld::default();

    registry.register(Box::new(ClosureHost {
        meta: meta_with_caps("boss", 1, 500, &all_caps()),
        f: |_tick, _dt, guard: &mut HostGuard<'_>| guard.emit_event("v1", "{}"),
    }));
    assert_eq!(
        registry.script_hashes()["boss"],
        StateHash::from_bytes([1; 32])
    );

    // Stage broken v2 -> dry-run fails, active v1 retained untouched.
    registry.stage_reload(Box::new(ClosureHost {
        meta: meta_with_caps("boss", 2, 500, &all_caps()),
        f: |tick, _dt, _guard: &mut HostGuard<'_>| {
            Err(ScriptError::Trapped {
                module_id: "boss".to_string(),
                tick,
                reason: "bad reload".to_string(),
            })
        },
    }));
    let err = registry
        .commit_reload("boss", Some((&mut world, Tick::new(5), 1)), &limits)
        .unwrap_err();
    assert_eq!(err.code(), "script_trapped");
    assert_eq!(
        registry.script_hashes()["boss"],
        StateHash::from_bytes([1; 32])
    );

    // Stage working v3 -> dry-run succeeds, swaps atomically.
    registry.stage_reload(Box::new(ClosureHost {
        meta: meta_with_caps("boss", 3, 500, &all_caps()),
        f: |_tick, _dt, guard: &mut HostGuard<'_>| guard.emit_event("v3", "{}"),
    }));
    registry
        .commit_reload("boss", Some((&mut world, Tick::new(6), 1)), &limits)
        .unwrap();
    assert_eq!(
        registry.script_hashes()["boss"],
        StateHash::from_bytes([3; 32])
    );

    let outputs = registry.run_all_ticks(Tick::new(7), 1, &mut world, &limits);
    assert_eq!(outputs.len(), 1);
    assert_eq!(
        outputs[0].intents,
        vec![ScriptIntent::EmitEvent {
            kind: "v3".to_string(),
            payload_json: "{}".to_string(),
        }]
    );
}

#[test]
fn script_registry_executes_sorted_and_isolates_failures() {
    let mut registry = ScriptRegistry::new();
    let limits = ScriptLimits::default();
    let mut world = MockWorld::default();

    registry.register(Box::new(ClosureHost {
        meta: meta_with_caps("zeta", 1, 500, &all_caps()),
        f: |_t, _dt, g: &mut HostGuard<'_>| g.emit_event("zeta_ok", "{}"),
    }));
    registry.register(Box::new(ClosureHost {
        meta: meta_with_caps("alpha", 2, 500, &all_caps()),
        f: |t, _dt, g: &mut HostGuard<'_>| {
            g.emit_event("should_discard", "{}")?;
            Err(ScriptError::Trapped {
                module_id: "alpha".to_string(),
                tick: t,
                reason: "boom".to_string(),
            })
        },
    }));

    let outputs = registry.run_all_ticks(Tick::new(1), 1, &mut world, &limits);
    assert_eq!(outputs.len(), 2);
    assert_eq!(outputs[0].module_id, "alpha");
    assert!(outputs[0].intents.is_empty());
    assert_eq!(outputs[0].violations[0].rule_id, "script_trapped");
    assert_eq!(outputs[1].module_id, "zeta");
    assert_eq!(outputs[1].intents.len(), 1);
    assert!(outputs[1].violations.is_empty());
}

#[test]
fn wasmtime_host_config_matches_adr0003() {
    let cfg = WasmtimeHostConfig::deterministic();
    assert!(cfg.wasm_component_model);
    assert!(cfg.cranelift_nan_canonicalization);
    assert!(cfg.relaxed_simd_deterministic);
    assert!(!cfg.wasm_threads);
    assert!(cfg.consume_fuel);
    assert!(!cfg.epoch_interruption);
    assert!(!cfg.memory_init_cow);
    assert!(cfg.is_deterministic());
    assert_eq!(cfg.limits.max_linear_memory_bytes, 16 * 1024 * 1024);
    assert_eq!(cfg.limits.default_fuel_per_tick, 500_000);
    assert_eq!(cfg.limits.max_query_results, 128);
    assert_eq!(cfg.limits.max_event_bytes, 4_096);
}

#[test]
fn postcard_round_trips_all_ir_and_intent_types() {
    let program = BehaviorProgram {
        program_id: "rt".to_string(),
        rules: vec![BehaviorRule {
            id: "r".to_string(),
            priority: -2,
            trigger: Trigger::OnCooldownReady("dash".to_string()),
            predicate: Predicate::All(vec![
                Predicate::HpPctLt(50),
                Predicate::Not(Box::new(Predicate::HasKey("gold".to_string()))),
            ]),
            actions: vec![
                Action::SpawnProjectile {
                    prefab: "arrow".to_string(),
                    speed: 120.0,
                    damage_bp: 500,
                },
                Action::ApplyImpulse { dx: 1.5, dy: -2.5 },
            ],
        }],
    };
    let compiled = program
        .compile_and_validate(&ScriptLimits::default())
        .unwrap();
    let encoded = postcard::to_allocvec(&compiled).unwrap();
    let decoded: CompiledBehaviorProgram = postcard::from_bytes(&encoded).unwrap();
    assert_eq!(decoded, compiled);

    let intent = ScriptIntent::SpawnPrefab {
        prefab: "slime".to_string(),
        pos: Vec2::new(3.0, 4.0),
    };
    let enc_intent = postcard::to_allocvec(&intent).unwrap();
    assert_eq!(
        postcard::from_bytes::<ScriptIntent>(&enc_intent).unwrap(),
        intent
    );
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestStatsComponent {
    hp_bp: i64,
    speed: f32,
}

impl aetheria_ecs::Component for TestStatsComponent {
    const NAME: &'static str = "combat.stats";
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadOnlyTagComponent {
    kind: String,
}

impl aetheria_ecs::Component for ReadOnlyTagComponent {
    const NAME: &'static str = "core.readonly_tag";
}

fn sample_v02_world() -> OwnedScriptWorld {
    let mut schemas = aetheria_ecs::SchemaRegistry::new();
    schemas.register::<TestStatsComponent>();
    schemas.register::<ReadOnlyTagComponent>();

    let mut world = OwnedScriptWorld {
        rng_seed: 0x1234_ABCD_EF01_2345,
        ..OwnedScriptWorld::default()
    };
    world.register_component_meta(schemas.get_by_name("combat.stats").unwrap(), false);
    world.register_component_meta(schemas.get_by_name("core.readonly_tag").unwrap(), true);

    world
        .positions
        .insert(EntityId::new(1, 1), Vec2::new(10.0, 20.0));
    world
        .positions
        .insert(EntityId::new(5, 1), Vec2::new(15.0, 25.0));
    world
        .positions
        .insert(EntityId::new(9, 1), Vec2::new(100.0, 100.0));
    world.hp_bp.insert(EntityId::new(1, 1), 8_000);
    world
        .tags
        .entry(EntityId::new(1, 1))
        .or_default()
        .insert("enemy".to_string());
    world
        .tags
        .entry(EntityId::new(5, 1))
        .or_default()
        .insert("enemy".to_string());
    world
        .tags
        .entry(EntityId::new(9, 1))
        .or_default()
        .insert("boss".to_string());
    world.inputs.insert(
        0,
        ScriptInputState {
            player_id: 0,
            move_x: 1,
            move_y: -1,
            aim_x: 120,
            aim_y: -45,
            action_bits: 0b101,
        },
    );
    world.set_component_json(
        EntityId::new(1, 1),
        "combat.stats",
        r#"{"hp_bp":8000,"speed":4.0}"#,
    );
    world.set_component_json(
        EntityId::new(1, 1),
        "core.readonly_tag",
        r#"{"kind":"elite"}"#,
    );
    world
}

#[test]
fn wit_v02_capability_parse_and_aliases() {
    let expected = [
        ("read_world", ScriptCapability::ReadWorld),
        ("mutate_world", ScriptCapability::MutateWorld),
        ("apply_impulse", ScriptCapability::ApplyImpulse),
        ("spawn_prefab", ScriptCapability::SpawnPrefab),
        ("spawn", ScriptCapability::SpawnPrefab),
        ("despawn", ScriptCapability::Despawn),
        ("level_flow", ScriptCapability::LevelFlow),
        ("emit_event", ScriptCapability::EmitEvent),
        ("emit_cue", ScriptCapability::EmitCue),
        ("cues", ScriptCapability::EmitCue),
        ("emit_ui_signal", ScriptCapability::EmitUiSignal),
        ("ui_signals", ScriptCapability::EmitUiSignal),
        ("rng", ScriptCapability::Rng),
    ];
    for (name, cap) in expected {
        assert_eq!(ScriptCapability::parse(name), Some(cap), "name={name}");
    }
    assert_eq!(ScriptCapability::SpawnPrefab.as_str(), "spawn_prefab");
    assert_eq!(ScriptCapability::EmitCue.as_str(), "emit_cue");
    assert_eq!(ScriptCapability::EmitUiSignal.as_str(), "emit_ui_signal");
    assert_eq!(ScriptCapability::MutateWorld.as_str(), "mutate_world");
    assert_eq!(ScriptCapability::Despawn.as_str(), "despawn");
    assert_eq!(ScriptCapability::LevelFlow.as_str(), "level_flow");
}

#[test]
fn wit_v02_contract_file_declares_required_symbols() {
    let wit = include_str!("../wit/aetheria-sim-v02.wit");
    for required in [
        "package aetheria:sim@0.2.0;",
        "get-input",
        "get-component-json",
        "query-radius",
        "query-aabb",
        "query-tag",
        "spawn-prefab",
        "despawn",
        "patch-component-json",
        "apply-impulse",
        "request-level-transition",
        "emit-event",
        "emit-cue",
        "emit-ui-signal",
        "rng-next-u32",
        "on-load",
        "on-tick",
    ] {
        assert!(
            wit.contains(required),
            "missing `{required}` in aetheria-sim-v02.wit"
        );
    }
    let wit_v01 = include_str!("../wit/aetheria-sim.wit");
    assert!(wit_v01.contains("package aetheria:sim@0.1.0;"));
}

#[test]
fn host_api_v02_queries_and_guardrails() {
    let meta = meta_with_caps("v02_guard", 9, 10_000, &all_caps());
    let limits = ScriptLimits::default();
    let mut world = sample_v02_world();
    let mut guard = HostGuard::new(&meta, &limits, &mut world, Tick::new(2));

    let inp = guard.get_input(0).unwrap().unwrap();
    assert_eq!(inp.move_x, 1);
    assert_eq!(inp.action_bits, 0b101);
    assert!(guard.get_input(7).unwrap().is_none());

    assert_eq!(
        guard
            .get_component_json(EntityId::new(1, 1), "combat.stats")
            .unwrap()
            .as_deref(),
        Some(r#"{"hp_bp":8000,"speed":4.0}"#)
    );

    let aabb_hits = guard
        .query_aabb(ScriptAabb::new(0.0, 0.0, 20.0, 30.0), "enemy", 999)
        .unwrap();
    assert_eq!(aabb_hits, vec![EntityId::new(1, 1), EntityId::new(5, 1)]);

    let tag_hits = guard.query_tag("enemy", 1).unwrap();
    assert_eq!(tag_hits, vec![EntityId::new(1, 1)]);

    // Inverted AABB rejected.
    assert_eq!(
        guard
            .query_aabb(ScriptAabb::new(10.0, 0.0, 5.0, 10.0), "", 10)
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );

    // Non-finite AABB rejected with `script_invalid_float`.
    assert_eq!(
        guard
            .query_aabb(ScriptAabb::new(f32::NAN, 0.0, 5.0, 10.0), "", 10)
            .unwrap_err()
            .code(),
        "script_invalid_float"
    );

    // Valid schema-checked patch with unsorted keys and `-0.0`.
    guard
        .patch_component_json(
            EntityId::new(1, 1),
            "combat.stats",
            r#"{"speed":-0.0,"hp_bp":7500}"#,
        )
        .unwrap();
    // Unknown field rejected.
    assert_eq!(
        guard
            .patch_component_json(EntityId::new(1, 1), "combat.stats", r#"{"bogus":1}"#)
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );
    // Unregistered component rejected.
    assert_eq!(
        guard
            .patch_component_json(EntityId::new(1, 1), "unknown.comp", r#"{}"#)
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );
    // Read-only component rejected.
    assert_eq!(
        guard
            .patch_component_json(
                EntityId::new(1, 1),
                "core.readonly_tag",
                r#"{"kind":"boss"}"#
            )
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );
    // Oversized JSON payload (> 4 KiB) rejected.
    let big = format!(r#"{{"kind":"{}"}}"#, "x".repeat(4_200));
    assert_eq!(
        guard
            .patch_component_json(EntityId::new(1, 1), "combat.stats", &big)
            .unwrap_err()
            .code(),
        "ERR_PAYLOAD_TOO_LARGE"
    );
    assert_eq!(
        guard.emit_ui_signal("hud", &big).unwrap_err().code(),
        "ERR_PAYLOAD_TOO_LARGE"
    );

    // Cue float check & canonicalization.
    guard
        .emit_cue("sfx_hit", Vec2::new(-0.0, 4.0), -0.0)
        .unwrap();
    assert_eq!(
        guard
            .emit_cue("sfx_bad", Vec2::ZERO, f32::INFINITY)
            .unwrap_err()
            .code(),
        "script_invalid_float"
    );

    // UI signal key sorting and `-0.0` normalization.
    guard
        .emit_ui_signal("banner", r#"{"z":1,"a":-0.0}"#)
        .unwrap();
    guard.despawn(EntityId::new(5, 1)).unwrap();
    guard
        .request_level_transition("stage_02", "spawn_a")
        .unwrap();
    assert_eq!(
        guard
            .request_level_transition("", "spawn_a")
            .unwrap_err()
            .code(),
        "ERR_INVALID_SCRIPT"
    );

    let out = guard.finish(Ok(()));
    assert_eq!(out.intents.len(), 5);
    assert_eq!(
        out.intents[0],
        ScriptIntent::PatchComponentJson {
            entity: EntityId::new(1, 1),
            component: "combat.stats".to_string(),
            patch_json: r#"{"hp_bp":7500,"speed":0.0}"#.to_string(),
        }
    );
    assert_eq!(
        out.intents[1],
        ScriptIntent::EmitCueAt {
            cue_id: "sfx_hit".to_string(),
            pos: Vec2::new(0.0, 4.0),
            intensity: 0.0,
        }
    );
    assert_eq!(
        out.intents[2],
        ScriptIntent::EmitUiSignal {
            key: "banner".to_string(),
            value_json: r#"{"a":0.0,"z":1}"#.to_string(),
        }
    );
    assert_eq!(
        out.intents[3],
        ScriptIntent::Despawn {
            entity: EntityId::new(5, 1),
        }
    );
    assert_eq!(
        out.intents[4],
        ScriptIntent::RequestLevelTransition {
            level_id: "stage_02".to_string(),
            entry_spawn: "spawn_a".to_string(),
        }
    );
}

#[test]
fn canonical_intent_ordering_priority_invocation_entity() {
    let mut intents = vec![
        QueuedScriptIntent {
            script_priority: 10,
            invocation_order: 0,
            entity_id: EntityId::new(1, 1),
            intent: ScriptIntent::Despawn {
                entity: EntityId::new(1, 1),
            },
        },
        QueuedScriptIntent {
            script_priority: 0,
            invocation_order: 1,
            entity_id: EntityId::new(2, 1),
            intent: ScriptIntent::Despawn {
                entity: EntityId::new(2, 1),
            },
        },
        QueuedScriptIntent {
            script_priority: 0,
            invocation_order: 0,
            entity_id: EntityId::new(9, 1),
            intent: ScriptIntent::Despawn {
                entity: EntityId::new(9, 1),
            },
        },
        QueuedScriptIntent {
            script_priority: 0,
            invocation_order: 0,
            entity_id: EntityId::new(3, 1),
            intent: ScriptIntent::Despawn {
                entity: EntityId::new(3, 1),
            },
        },
    ];
    sort_canonical_intents(&mut intents);
    let keys: Vec<(i32, u32, EntityId)> =
        intents.iter().map(QueuedScriptIntent::sort_key).collect();
    assert_eq!(
        keys,
        vec![
            (0, 0, EntityId::new(3, 1)),
            (0, 0, EntityId::new(9, 1)),
            (0, 1, EntityId::new(2, 1)),
            (10, 0, EntityId::new(1, 1)),
        ]
    );
}

struct DemoStaticPlugin;

impl StaticGuestPlugin for DemoStaticPlugin {
    fn id(&self) -> &'static str {
        "demo_static"
    }

    fn on_load(&mut self, host: &mut dyn ScriptHostApi, level_id: &str) -> Result<(), ScriptError> {
        host.emit_event("loaded", &format!(r#"{{"level":"{level_id}"}}"#))
    }

    fn on_tick(
        &mut self,
        host: &mut dyn ScriptHostApi,
        tick: u64,
        _dt_ticks: u32,
    ) -> Result<(), ScriptError> {
        let roll = host.rng_next_u32(1)?;
        host.apply_impulse(EntityId::new(1, 1), -0.0, (roll % 10) as f32)?;
        if tick == 5 {
            host.despawn(EntityId::new(5, 1))?;
        }
        Ok(())
    }
}

#[test]
fn static_plugin_host_runs_on_load_on_tick_and_registry_priority() {
    let caps: BTreeSet<ScriptCapability> = all_caps().into_iter().collect();
    let limits = ScriptLimits::default();
    let mut world = sample_v02_world();

    let mut host = StaticPluginHost::new(
        Box::new(DemoStaticPlugin),
        caps.clone(),
        50_000,
        limits.clone(),
    );
    let load_out = host.execute_load("stage_01", &mut world);
    assert!(load_out.violations.is_empty());
    assert_eq!(
        load_out.intents,
        vec![ScriptIntent::EmitEvent {
            kind: "loaded".to_string(),
            payload_json: r#"{"level":"stage_01"}"#.to_string(),
        }]
    );

    let tick_out = host.execute_tick(Tick::new(5), 1, &mut world);
    assert!(tick_out.violations.is_empty());
    assert_eq!(tick_out.intents.len(), 2);

    // Registry orders by (script_priority, module_id) and collects sorted intents.
    let mut registry = ScriptRegistry::new();
    let low_prio_meta = ScriptModuleMeta {
        module_id: "alpha_low".to_string(),
        blake3_hash: StateHash::from_bytes([1; 32]),
        fuel_per_tick: 500,
        script_priority: 5,
        capabilities: caps.clone(),
    };
    let high_prio_meta = ScriptModuleMeta {
        module_id: "zeta_high".to_string(),
        blake3_hash: StateHash::from_bytes([2; 32]),
        fuel_per_tick: 500,
        script_priority: -1,
        capabilities: caps,
    };
    registry.register(Box::new(ClosureHost {
        meta: low_prio_meta,
        f: |_t, _dt, g: &mut HostGuard<'_>| g.emit_event("low", "{}"),
    }));
    registry.register(Box::new(ClosureHost {
        meta: high_prio_meta,
        f: |_t, _dt, g: &mut HostGuard<'_>| g.emit_event("high", "{}"),
    }));
    let outputs = registry.run_all_ticks(Tick::new(1), 1, &mut world, &limits);
    assert_eq!(outputs[0].module_id, "zeta_high");
    assert_eq!(outputs[1].module_id, "alpha_low");
    let merged = ScriptRegistry::collect_sorted_intents(&outputs);
    assert_eq!(merged[0].script_priority, -1);
    assert_eq!(merged[1].script_priority, 5);
}
