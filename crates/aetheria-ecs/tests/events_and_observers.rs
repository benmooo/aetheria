//! Integration tests for deterministic `EventBus`, `ObserverRegistry`,
//! cascading `World::flush_observers`, rewind isolation, and v1 snapshot invariance.

use aetheria_ecs::{
    COMPONENT_TYPE_ID_DOMAIN, CommandBuffer, Component, ComponentObserver, ComponentTypeId,
    DEFAULT_MAX_EVENTS_PER_CHANNEL, DEFAULT_MAX_OBSERVER_DEPTH, EcsError, EventBus, EventRecord,
    ObserverEvent, ObserverKind, ObserverRegistry, World,
};
use aetheria_math::Tick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp: i64,
    max_hp: i64,
}

impl Component for Health {
    const NAME: &'static str = "test.events.health";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Shield {
    amount: u32,
}

impl Component for Shield {
    const NAME: &'static str = "test.events.shield";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Buff {
    stacks: u32,
}

impl Component for Buff {
    const NAME: &'static str = "test.events.buff";
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DamageEvent {
    amount: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HealEvent {
    amount: i64,
}

#[test]
fn event_bus_bounded_ring_eviction_read_since_drain_and_clear_reset() {
    assert_eq!(DEFAULT_MAX_EVENTS_PER_CHANNEL, 4_096);

    // Capacity 0 clamps to 1.
    let mut min_bus = EventBus::with_max_per_channel(0);
    assert_eq!(min_bus.max_per_channel(), 1);
    assert_eq!(min_bus.publish(Tick::new(1), DamageEvent { amount: 10 }), 0);
    assert_eq!(min_bus.publish(Tick::new(2), DamageEvent { amount: 20 }), 1);
    assert_eq!(min_bus.len::<DamageEvent>(), 1);
    assert_eq!(
        min_bus.read::<DamageEvent>(),
        &[EventRecord {
            tick: Tick::new(2),
            seq: 1,
            event: DamageEvent { amount: 20 },
        }]
    );

    // Capacity 3 ring eviction across interleaved channels.
    let mut bus = EventBus::with_max_per_channel(3);
    let s0 = bus.publish(Tick::new(1), DamageEvent { amount: 1 });
    let s1 = bus.publish(Tick::new(1), HealEvent { amount: 5 });
    let s2 = bus.publish(Tick::new(2), DamageEvent { amount: 2 });
    let s3 = bus.publish(Tick::new(3), DamageEvent { amount: 3 });
    let s4 = bus.publish(Tick::new(4), DamageEvent { amount: 4 });
    assert_eq!((s0, s1, s2, s3, s4), (0, 1, 2, 3, 4));
    assert_eq!(bus.total_published(), 5);

    // DamageEvent evicted seq=0, retaining seq 2, 3, 4.
    assert_eq!(bus.len::<DamageEvent>(), 3);
    assert_eq!(bus.len::<HealEvent>(), 1);
    assert_eq!(
        bus.read::<DamageEvent>(),
        &[
            EventRecord {
                tick: Tick::new(2),
                seq: 2,
                event: DamageEvent { amount: 2 },
            },
            EventRecord {
                tick: Tick::new(3),
                seq: 3,
                event: DamageEvent { amount: 3 },
            },
            EventRecord {
                tick: Tick::new(4),
                seq: 4,
                event: DamageEvent { amount: 4 },
            },
        ]
    );

    // read_since queries inclusive seq >= since_seq.
    assert_eq!(bus.read_since::<DamageEvent>(0).len(), 3);
    assert_eq!(
        bus.read_since::<DamageEvent>(3),
        vec![
            EventRecord {
                tick: Tick::new(3),
                seq: 3,
                event: DamageEvent { amount: 3 },
            },
            EventRecord {
                tick: Tick::new(4),
                seq: 4,
                event: DamageEvent { amount: 4 },
            },
        ]
    );
    assert!(bus.read_since::<DamageEvent>(5).is_empty());

    // drain empties DamageEvent without resetting sequence or touching HealEvent.
    let drained = bus.drain::<DamageEvent>();
    assert_eq!(drained.len(), 3);
    assert_eq!(bus.len::<DamageEvent>(), 0);
    assert!(bus.read::<DamageEvent>().is_empty());
    assert_eq!(bus.len::<HealEvent>(), 1);
    assert_eq!(bus.total_published(), 5);

    let s5 = bus.publish(Tick::new(5), DamageEvent { amount: 50 });
    assert_eq!(s5, 5);

    // clear_channel drops HealEvent without resetting next_seq.
    bus.clear_channel::<HealEvent>();
    assert_eq!(bus.len::<HealEvent>(), 0);
    assert_eq!(bus.total_published(), 6);

    // clear() resets sequence counter back to 0.
    bus.clear();
    assert_eq!(bus.len::<DamageEvent>(), 0);
    assert_eq!(bus.total_published(), 0);
    assert_eq!(bus.publish(Tick::new(0), DamageEvent { amount: 99 }), 0);
}

#[test]
fn observers_fire_for_direct_ops_despawn_and_flush_commands() {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Shield>();

    let log: Arc<Mutex<Vec<ObserverEvent>>> = Arc::new(Mutex::new(Vec::new()));
    for kind in [
        ObserverKind::OnInsert,
        ObserverKind::OnReplace,
        ObserverKind::OnRemove,
    ] {
        let log_h = Arc::clone(&log);
        world.observe::<Health>(
            kind,
            0,
            move |ev: &ObserverEvent, _: &mut CommandBuffer, _: &mut EventBus| {
                log_h.lock().unwrap().push(*ev);
            },
        );
        let log_s = Arc::clone(&log);
        world.observe::<Shield>(
            kind,
            0,
            move |ev: &ObserverEvent, _: &mut CommandBuffer, _: &mut EventBus| {
                log_s.lock().unwrap().push(*ev);
            },
        );
    }

    let e0 = world.spawn().unwrap();
    world.set_tick(Tick::new(1));
    world.insert(e0, Health { hp: 50, max_hp: 50 }).unwrap(); // OnInsert
    world.insert(e0, Health { hp: 40, max_hp: 50 }).unwrap(); // OnReplace

    world.set_tick(Tick::new(2));
    world
        .patch_component(e0, Health::NAME, &json!({ "hp": 30 }))
        .unwrap(); // OnReplace
    assert!(
        world
            .patch_component(e0, Health::NAME, &json!({ "bad": 1 }))
            .is_err()
    ); // Must NOT emit

    world.set_tick(Tick::new(3));
    assert!(world.remove::<Shield>(e0).unwrap().is_none()); // Absent -> NO emit
    assert!(world.remove::<Health>(e0).unwrap().is_some()); // OnRemove

    // Despawn emits OnRemove per attached component in deterministic ComponentTypeId order.
    world.insert(e0, Health { hp: 10, max_hp: 50 }).unwrap(); // OnInsert
    world.insert(e0, Shield { amount: 25 }).unwrap(); // OnInsert
    world.set_tick(Tick::new(4));
    world.despawn(e0).unwrap();

    // Deferred command buffer: Insert(new) -> OnInsert, Insert(existing) -> OnReplace, Remove -> OnRemove, Despawn -> OnRemove.
    world.set_tick(Tick::new(5));
    let mut cmd = CommandBuffer::new();
    let e1 = world.spawn_deferred(&mut cmd).unwrap();
    cmd.insert(e1, Health { hp: 80, max_hp: 80 }).unwrap(); // OnInsert
    cmd.insert(e1, Health { hp: 60, max_hp: 80 }).unwrap(); // OnReplace
    cmd.insert(e1, Shield { amount: 15 }).unwrap(); // OnInsert
    cmd.remove::<Shield>(e1); // OnRemove
    cmd.remove::<Buff>(e1); // Absent -> no observer
    cmd.despawn(e1); // OnRemove Health
    world.flush_commands(&mut cmd).unwrap();

    let events = log.lock().unwrap().clone();
    let h_id = Health::type_id();
    let s_id = Shield::type_id();

    let mut expected_despawn_types = [h_id, s_id];
    expected_despawn_types.sort();

    assert_eq!(
        events
            .iter()
            .map(|e| (e.tick.as_u64(), e.kind, e.type_id, e.seq))
            .collect::<Vec<_>>(),
        vec![
            (1, ObserverKind::OnInsert, h_id, 0),
            (1, ObserverKind::OnReplace, h_id, 1),
            (2, ObserverKind::OnReplace, h_id, 2),
            (3, ObserverKind::OnRemove, h_id, 3),
            (3, ObserverKind::OnInsert, h_id, 4),
            (3, ObserverKind::OnInsert, s_id, 5),
            (4, ObserverKind::OnRemove, expected_despawn_types[0], 6),
            (4, ObserverKind::OnRemove, expected_despawn_types[1], 7),
            (5, ObserverKind::OnInsert, h_id, 8),
            (5, ObserverKind::OnReplace, h_id, 9),
            (5, ObserverKind::OnInsert, s_id, 10),
            (5, ObserverKind::OnRemove, s_id, 11),
            (5, ObserverKind::OnRemove, h_id, 12),
        ]
    );
}

#[test]
fn observer_registry_orders_by_priority_then_registration_id_and_supports_custom_impl() {
    struct CustomObserver {
        label: &'static str,
        order: Arc<Mutex<Vec<(&'static str, u64)>>>,
    }

    impl ComponentObserver for CustomObserver {
        fn on_event(
            &mut self,
            event: &ObserverEvent,
            _commands: &mut CommandBuffer,
            bus: &mut EventBus,
        ) {
            self.order.lock().unwrap().push((self.label, event.seq));
            bus.publish(event.tick, DamageEvent { amount: 7 });
        }
    }

    // Verify deterministic ComponentTypeId derivation matches DOMAIN.
    let mut hasher = blake3::Hasher::new();
    hasher.update(COMPONENT_TYPE_ID_DOMAIN);
    hasher.update(Health::NAME.as_bytes());
    let digest = hasher.finalize();
    let expected_id = ComponentTypeId(u32::from_le_bytes([
        digest.as_bytes()[0],
        digest.as_bytes()[1],
        digest.as_bytes()[2],
        digest.as_bytes()[3],
    ]));
    assert_eq!(Health::type_id(), expected_id);

    let mut registry = ObserverRegistry::new();
    assert_eq!(registry.observer_count(), 0);
    assert!(!registry.has_observers(Health::type_id(), ObserverKind::OnInsert));

    let order: Arc<Mutex<Vec<(&'static str, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let id_a = {
        let o = Arc::clone(&order);
        registry.register::<Health>(
            ObserverKind::OnInsert,
            10,
            move |ev: &ObserverEvent, _: &mut CommandBuffer, _: &mut EventBus| {
                o.lock().unwrap().push(("p10_first", ev.seq));
            },
        )
    };
    let id_b = {
        let o = Arc::clone(&order);
        registry.register_by_type_id(
            Health::type_id(),
            ObserverKind::OnInsert,
            -5,
            move |ev: &ObserverEvent, _: &mut CommandBuffer, _: &mut EventBus| {
                o.lock().unwrap().push(("p-5", ev.seq));
            },
        )
    };
    let id_c = registry.register::<Health>(
        ObserverKind::OnInsert,
        0,
        CustomObserver {
            label: "p0_custom",
            order: Arc::clone(&order),
        },
    );
    let id_d = {
        let o = Arc::clone(&order);
        registry.register::<Health>(
            ObserverKind::OnInsert,
            10,
            move |ev: &ObserverEvent, _: &mut CommandBuffer, _: &mut EventBus| {
                o.lock().unwrap().push(("p10_second", ev.seq));
            },
        )
    };
    assert_eq!(registry.observer_count(), 4);
    assert!(registry.has_observers(Health::type_id(), ObserverKind::OnInsert));
    assert!(!registry.has_observers(Health::type_id(), ObserverKind::OnRemove));

    let mut cmd = CommandBuffer::new();
    let mut bus = EventBus::new();
    let mut dummy_world = World::new();
    let e = dummy_world.spawn().unwrap();

    registry.emit(
        ObserverEvent {
            kind: ObserverKind::OnInsert,
            entity: e,
            type_id: Health::type_id(),
            tick: Tick::new(9),
            seq: 42,
        },
        &mut cmd,
        &mut bus,
    );

    assert_eq!(
        *order.lock().unwrap(),
        vec![
            ("p-5", 42),
            ("p0_custom", 42),
            ("p10_first", 42),
            ("p10_second", 42),
        ]
    );
    assert_eq!(bus.len::<DamageEvent>(), 1);

    assert!(registry.unregister(id_c));
    assert!(!registry.unregister(id_c));
    assert_eq!(registry.observer_count(), 3);
    assert!(registry.unregister(id_a));
    assert!(registry.unregister(id_b));
    assert!(registry.unregister(id_d));
    assert_eq!(registry.observer_count(), 0);
    assert!(!registry.has_observers(Health::type_id(), ObserverKind::OnInsert));
}

#[test]
fn cascading_flush_observers_and_depth_exceeded_guard() {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Shield>();
    world.register::<Buff>();

    world.observe::<Health>(
        ObserverKind::OnInsert,
        0,
        |ev: &ObserverEvent, cmd: &mut CommandBuffer, bus: &mut EventBus| {
            cmd.insert(ev.entity, Shield { amount: 50 }).unwrap();
            bus.publish(ev.tick, DamageEvent { amount: 1 });
        },
    );
    world.observe::<Shield>(
        ObserverKind::OnInsert,
        0,
        |ev: &ObserverEvent, cmd: &mut CommandBuffer, _: &mut EventBus| {
            cmd.insert(ev.entity, Buff { stacks: 2 }).unwrap();
        },
    );

    let e0 = world.spawn().unwrap();
    world.set_tick(Tick::new(3));
    world
        .insert(
            e0,
            Health {
                hp: 100,
                max_hp: 100,
            },
        )
        .unwrap();

    // Deferred observer commands have not applied until flush_observers().
    assert!(!world.has::<Shield>(e0));
    assert!(!world.has::<Buff>(e0));

    let flushed = world.flush_observers().unwrap();
    assert_eq!(flushed, 2);
    assert_eq!(world.get::<Shield>(e0), Some(&Shield { amount: 50 }));
    assert_eq!(world.get::<Buff>(e0), Some(&Buff { stacks: 2 }));
    assert_eq!(world.read_events::<DamageEvent>().len(), 1);
    assert_eq!(world.flush_observers().unwrap(), 0);

    // Test bounded cascade depth: exactly DEFAULT_MAX_OBSERVER_DEPTH rounds succeed,
    // and exceeding it returns ObserverDepthExceeded with ERR_OBSERVER_DEPTH_EXCEEDED.
    let mut exact_depth_world = World::new();
    exact_depth_world.register::<Buff>();
    let rounds = Arc::new(Mutex::new(0usize));
    let rounds_ref = Arc::clone(&rounds);
    exact_depth_world.observe::<Buff>(
        ObserverKind::OnReplace,
        0,
        move |ev: &ObserverEvent, cmd: &mut CommandBuffer, _: &mut EventBus| {
            let mut count = rounds_ref.lock().unwrap();
            *count += 1;
            if *count <= DEFAULT_MAX_OBSERVER_DEPTH {
                cmd.insert(
                    ev.entity,
                    Buff {
                        stacks: *count as u32,
                    },
                )
                .unwrap();
            }
        },
    );
    let ed0 = exact_depth_world.spawn().unwrap();
    exact_depth_world.insert(ed0, Buff { stacks: 0 }).unwrap();
    // Round 0 (direct insert -> OnReplace): *count becomes 1 <= 16, queues 1st flushed command.
    // 16th flushed command sets *count = 17 > 16 and stops.
    exact_depth_world.insert(ed0, Buff { stacks: 1 }).unwrap();
    assert_eq!(
        exact_depth_world.flush_observers().unwrap(),
        DEFAULT_MAX_OBSERVER_DEPTH
    );
    assert_eq!(
        exact_depth_world.get::<Buff>(ed0),
        Some(&Buff {
            stacks: DEFAULT_MAX_OBSERVER_DEPTH as u32
        })
    );

    let mut loop_world = World::new();
    loop_world.register::<Buff>();
    loop_world.observe::<Buff>(
        ObserverKind::OnReplace,
        0,
        |ev: &ObserverEvent, cmd: &mut CommandBuffer, _: &mut EventBus| {
            cmd.insert(ev.entity, Buff { stacks: 99 }).unwrap();
        },
    );

    let b0 = loop_world.spawn().unwrap();
    loop_world.insert(b0, Buff { stacks: 1 }).unwrap();
    // Trigger initial OnReplace.
    loop_world.insert(b0, Buff { stacks: 2 }).unwrap();
    let err = loop_world.flush_observers().unwrap_err();
    assert_eq!(
        err,
        EcsError::ObserverDepthExceeded {
            max_depth: DEFAULT_MAX_OBSERVER_DEPTH
        }
    );
    assert_eq!(err.code(), "ERR_OBSERVER_DEPTH_EXCEEDED");
    // Subsequent flush is clean after depth failure.
    assert_eq!(loop_world.flush_observers().unwrap(), 0);
}

#[test]
fn restore_isolates_event_bus_and_observer_seq_preserving_hooks_for_replay() {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Shield>();

    let observed: Arc<Mutex<Vec<ObserverEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let observed_ref = Arc::clone(&observed);
    world.observe::<Health>(
        ObserverKind::OnInsert,
        0,
        move |ev: &ObserverEvent, cmd: &mut CommandBuffer, bus: &mut EventBus| {
            observed_ref.lock().unwrap().push(*ev);
            bus.publish(ev.tick, HealEvent { amount: 42 });
            cmd.insert(ev.entity, Shield { amount: 10 }).unwrap();
        },
    );

    let checkpoint_bytes = world.snapshot_bytes().unwrap();

    // Timeline 1: advance ticks, mutate, publish events, leave unflushed observer commands.
    let e0 = world.spawn().unwrap();
    world.set_tick(Tick::new(10));
    world.publish_event(DamageEvent { amount: 5 });
    world
        .insert(
            e0,
            Health {
                hp: 70,
                max_hp: 100,
            },
        )
        .unwrap();
    assert_eq!(world.event_bus().total_published(), 2);
    assert_eq!(world.read_events::<HealEvent>().len(), 1);

    // Rewind via restore_bytes: clears event bus, resets seqs to 0, clears observer commands,
    // while keeping registered observer hooks intact.
    world.restore_bytes(&checkpoint_bytes).unwrap();
    assert_eq!(world.event_bus().total_published(), 0);
    assert!(world.read_events::<DamageEvent>().is_empty());
    assert!(world.read_events::<HealEvent>().is_empty());
    assert_eq!(world.observers().observer_count(), 1);
    assert_eq!(world.flush_observers().unwrap(), 0);

    let timeline1_observed = observed.lock().unwrap().clone();
    observed.lock().unwrap().clear();

    // Replay exact sequence after restore: seqs must be bit-for-bit identical!
    let r0 = world.spawn().unwrap();
    assert_eq!(r0, e0);
    world.set_tick(Tick::new(10));
    let dmg_seq = world.publish_event(DamageEvent { amount: 5 });
    world
        .insert(
            r0,
            Health {
                hp: 70,
                max_hp: 100,
            },
        )
        .unwrap();
    assert_eq!(dmg_seq, 0);
    assert_eq!(world.event_bus().total_published(), 2);
    assert_eq!(
        world.read_events::<HealEvent>(),
        &[EventRecord {
            tick: Tick::new(10),
            seq: 1,
            event: HealEvent { amount: 42 },
        }]
    );
    assert_eq!(*observed.lock().unwrap(), timeline1_observed);
    assert_eq!(world.flush_observers().unwrap(), 1);
    assert_eq!(world.get::<Shield>(r0), Some(&Shield { amount: 10 }));
}

#[test]
fn events_and_observers_do_not_alter_v1_snapshot_or_hashes() {
    let mut bare = World::new();
    bare.register::<Health>();
    bare.register::<Shield>();
    let b0 = bare.spawn().unwrap();
    bare.set_tick(Tick::new(7));
    bare.insert(
        b0,
        Health {
            hp: 90,
            max_hp: 100,
        },
    )
    .unwrap();
    bare.insert(b0, Shield { amount: 30 }).unwrap();

    let mut observed_world = World::new();
    observed_world.register::<Health>();
    observed_world.register::<Shield>();
    observed_world.observe::<Health>(
        ObserverKind::OnInsert,
        0,
        |ev: &ObserverEvent, cmd: &mut CommandBuffer, bus: &mut EventBus| {
            bus.publish(ev.tick, HealEvent { amount: 10 });
            cmd.insert(ev.entity, Shield { amount: 30 }).unwrap();
        },
    );
    observed_world.observe::<Shield>(
        ObserverKind::OnInsert,
        5,
        |ev: &ObserverEvent, _: &mut CommandBuffer, bus: &mut EventBus| {
            bus.publish(ev.tick, DamageEvent { amount: 3 });
        },
    );

    let o0 = observed_world.spawn().unwrap();
    observed_world.set_tick(Tick::new(7));
    observed_world.publish_event(DamageEvent { amount: 999 });
    observed_world
        .insert(
            o0,
            Health {
                hp: 90,
                max_hp: 100,
            },
        )
        .unwrap();
    assert_eq!(observed_world.flush_observers().unwrap(), 1);

    assert_eq!(bare.schema_hash(), observed_world.schema_hash());
    assert_eq!(
        bare.state_hash().unwrap(),
        observed_world.state_hash().unwrap()
    );
    assert_eq!(
        bare.snapshot_bytes().unwrap(),
        observed_world.snapshot_bytes().unwrap()
    );
}
