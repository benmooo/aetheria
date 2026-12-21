use super::*;
use aetheria_math::{TICK_HZ, Tick, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::any::TypeId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Transform2d {
    x: f32,
    y: f32,
}

impl Component for Transform2d {
    const NAME: &'static str = "core.transform2d";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp_bp: i64,
    max_hp_bp: i64,
}

impl Component for Health {
    const NAME: &'static str = "combat.health";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct HealthV2 {
    hp_bp: i64,
    max_hp_bp: i64,
    shield_bp: i64,
}

impl Component for HealthV2 {
    const NAME: &'static str = "combat.health";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct HealthTypeChanged {
    hp_bp: u32,
    max_hp_bp: i64,
}

impl Component for HealthTypeChanged {
    const NAME: &'static str = "combat.health";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Tag {
    label: String,
    priority: u32,
}

impl Component for Tag {
    const NAME: &'static str = "core.tag";
}

#[test]
fn wiring_smoke() {
    assert_eq!(crate_name(), "aetheria-ecs");
    assert_eq!(TICK_HZ, 60);
}

#[test]
fn entity_id_display_ordering_and_sentinel() {
    assert!(!EntityId::INVALID.is_valid());
    assert_eq!(EntityId::INVALID.r#gen, 0);

    let a = EntityId::new(1, 1);
    let b = EntityId::new(1, 2);
    let c = EntityId::new(2, 1);
    assert!(a.is_valid());
    assert!(a < b);
    assert!(b < c);
    assert_eq!(a.short_label(), "e1");
    assert_eq!(a.versioned_label(), "e1@1");
    assert_eq!(format!("{b}"), "e1@2");
}

#[test]
fn min_index_recycling_and_stale_handle_invalidation() {
    let mut world = World::new();
    world.register::<Health>();

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();
    let e3 = world.spawn().unwrap();
    let e4 = world.spawn().unwrap();
    assert_eq!(
        vec![e0, e1, e2, e3, e4],
        vec![
            EntityId::new(0, 1),
            EntityId::new(1, 1),
            EntityId::new(2, 1),
            EntityId::new(3, 1),
            EntityId::new(4, 1),
        ]
    );

    world
        .insert(
            e1,
            Health {
                hp_bp: 100,
                max_hp_bp: 100,
            },
        )
        .unwrap();

    world.despawn(e3).unwrap();
    world.despawn(e1).unwrap();
    world.despawn(e4).unwrap();

    // Stale handle e1@1 is completely invalidated.
    assert!(!world.is_alive(e1));
    assert!(world.get::<Health>(e1).is_none());
    assert!(world.get_mut::<Health>(e1).is_none());
    assert!(!world.has::<Health>(e1));
    assert_eq!(
        world.despawn(e1).unwrap_err().code(),
        "ERR_ENTITY_NOT_ALIVE"
    );
    assert_eq!(
        world
            .insert(
                e1,
                Health {
                    hp_bp: 1,
                    max_hp_bp: 1,
                },
            )
            .unwrap_err()
            .code(),
        "ERR_ENTITY_NOT_ALIVE"
    );
    assert_eq!(
        world.remove::<Health>(e1).unwrap_err().code(),
        "ERR_ENTITY_NOT_ALIVE"
    );

    // Min-index recycling returns 1, 3, 4 in ascending index order with gen == 2.
    let r1 = world.spawn().unwrap();
    let r2 = world.spawn().unwrap();
    let r3 = world.spawn().unwrap();
    let r4 = world.spawn().unwrap();
    assert_eq!(r1, EntityId::new(1, 2));
    assert_eq!(r2, EntityId::new(3, 2));
    assert_eq!(r3, EntityId::new(4, 2));
    assert_eq!(r4, EntityId::new(5, 1));
    // Recycled handle does not inherit old component.
    assert!(world.get::<Health>(r1).is_none());
}

#[test]
fn entity_cap_enforced() {
    let mut world = World::with_config(42, TICK_HZ, 2);
    let e0 = world.spawn().unwrap();
    let _e1 = world.spawn().unwrap();
    let err = world.spawn().unwrap_err();
    assert_eq!(err.code(), "ERR_ENTITY_CAP_REACHED");

    // Despawning frees a slot so recycling still succeeds at cap.
    world.despawn(e0).unwrap();
    let recycled = world.spawn().unwrap();
    assert_eq!(recycled, EntityId::new(0, 2));
}

#[test]
fn generation_overflow_retires_slot() {
    let mut world = World::new();
    let e0 = world.spawn().unwrap();
    world.set_entity_generation_for_test(e0.index, u32::MAX);
    let e0_max = EntityId::new(e0.index, u32::MAX);
    assert!(world.is_alive(e0_max));

    world.despawn(e0_max).unwrap();
    assert!(!world.is_alive(e0_max));
    assert_eq!(world.retired_entity_count(), 1);

    // Next spawn must skip retired slot 0 and allocate slot 1.
    let next = world.spawn().unwrap();
    assert_eq!(next, EntityId::new(1, 1));
}

#[test]
fn sparse_column_ascending_iteration_after_swap_remove() {
    let mut col = SparseColumn::<i32>::new();
    let ids: Vec<EntityId> = (0..10).map(|i| EntityId::new(i, 1)).collect();

    // Insert in scrambled order.
    for &i in &[7usize, 2, 9, 0, 5, 1, 8, 3, 6, 4] {
        col.insert(ids[i], i as i32);
    }
    // Trigger swap-removes from front/middle.
    assert_eq!(col.remove(ids[0]), Some(0));
    assert_eq!(col.remove(ids[3]), Some(3));
    assert_eq!(col.remove(ids[7]), Some(7));
    // Re-insert recycled higher-generation handle for index 3.
    let recycled_3 = EntityId::new(3, 2);
    col.insert(recycled_3, 30);

    let read_order: Vec<(EntityId, i32)> = col
        .iter_sorted()
        .into_iter()
        .map(|(e, &v)| (e, v))
        .collect();
    let expected = vec![
        (ids[1], 1),
        (ids[2], 2),
        (recycled_3, 30),
        (ids[4], 4),
        (ids[5], 5),
        (ids[6], 6),
        (ids[8], 8),
        (ids[9], 9),
    ];
    assert_eq!(read_order, expected);

    // Mut iteration must also preserve strictly ascending EntityId order.
    let mut mut_ids = Vec::new();
    for (id, val) in col.iter_sorted_mut() {
        mut_ids.push(id);
        *val *= 2;
    }
    assert_eq!(
        mut_ids,
        expected.iter().map(|(id, _)| *id).collect::<Vec<_>>()
    );
    assert_eq!(col.get(recycled_3), Some(&60));
    assert_eq!(col.get(ids[3]), None); // stale gen
}

#[test]
fn component_type_id_matches_blake3_formula() {
    let name = "core.transform2d";
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"aetheria:comp:v1:");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let b = digest.as_bytes();
    let expected = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    assert_eq!(Transform2d::type_id(), ComponentTypeId(expected));
    assert_eq!(ComponentTypeId::from_name(name).0, expected);
}

#[test]
#[should_panic(expected = "ComponentTypeId collision")]
fn component_type_id_collision_panics() {
    let mut registry = SchemaRegistry::new();
    let id = registry.register::<Health>();
    let colliding = ComponentMeta {
        type_id: id,
        canonical_name: "fake.colliding_component",
        json_schema: json!({}),
        canonical_schema_json: "{}".to_string(),
        make_column: || Box::new(SparseColumn::<Health>::new()),
        serialize_json_to_postcard: |_| Ok(Vec::new()),
        deserialize_postcard_to_json: |_| Ok(json!({})),
        diff_values: diff_json_values,
    };
    registry.insert_meta_checked(colliding, TypeId::of::<Tag>());
}

#[test]
fn schema_hash_sensitivity_and_order_independence() {
    let mut reg_ab = SchemaRegistry::new();
    reg_ab.register::<Transform2d>();
    reg_ab.register::<Health>();

    let mut reg_ba = SchemaRegistry::new();
    reg_ba.register::<Health>();
    reg_ba.register::<Transform2d>();

    // Independent of registration order.
    assert_eq!(reg_ab.schema_hash(), reg_ba.schema_hash());

    // Adding a component changes schema_hash.
    let mut reg_abc = reg_ab.clone();
    reg_abc.register::<Tag>();
    assert_ne!(reg_ab.schema_hash(), reg_abc.schema_hash());

    // Adding a field changes schema_hash.
    let mut reg_v2 = SchemaRegistry::new();
    reg_v2.register::<Transform2d>();
    reg_v2.register::<HealthV2>();
    assert_ne!(reg_ab.schema_hash(), reg_v2.schema_hash());

    // Changing a field type changes schema_hash.
    let mut reg_type = SchemaRegistry::new();
    reg_type.register::<Transform2d>();
    reg_type.register::<HealthTypeChanged>();
    assert_ne!(reg_ab.schema_hash(), reg_type.schema_hash());
}

#[test]
fn command_buffer_deferred_submission_order() {
    let mut world = World::new();
    world.register::<Health>();
    world.register::<Tag>();

    let existing = world.spawn().unwrap();
    world
        .insert(
            existing,
            Health {
                hp_bp: 500,
                max_hp_bp: 1000,
            },
        )
        .unwrap();

    let mut buf = CommandBuffer::new();
    let spawned = world.spawn_deferred(&mut buf).unwrap();
    // Reserved entity is not yet visible in queries before flush.
    assert!(!world.is_alive(spawned));
    assert_eq!(world.entity_count(), 1);

    buf.insert(
        spawned,
        Health {
            hp_bp: 100,
            max_hp_bp: 100,
        },
    )
    .unwrap();
    // Subsequent insert in same buffer overwrites earlier value deterministically.
    buf.insert(
        spawned,
        Health {
            hp_bp: 250,
            max_hp_bp: 300,
        },
    )
    .unwrap();
    buf.insert(
        spawned,
        Tag {
            label: "hero".to_string(),
            priority: 1,
        },
    )
    .unwrap();
    buf.remove::<Tag>(spawned);
    buf.despawn(existing);

    world.flush_commands(&mut buf).unwrap();
    assert!(buf.is_empty());
    assert!(world.is_alive(spawned));
    assert!(!world.is_alive(existing));
    assert_eq!(
        world.get::<Health>(spawned),
        Some(&Health {
            hp_bp: 250,
            max_hp_bp: 300
        })
    );
    assert!(!world.has::<Tag>(spawned));
    assert_eq!(world.entity_count(), 1);
}

#[test]
fn snapshot_round_trip_preserves_state_and_future_recycling() {
    let mut world = World::with_config(1337, TICK_HZ, 1024);
    world.register::<Transform2d>();
    world.register::<Health>();
    world.set_tick(Tick::new(120));
    world.set_event_cursor(7);

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();
    world.despawn(e1).unwrap();

    world.insert(e0, Transform2d { x: -0.0, y: 12.5 }).unwrap();
    world
        .insert(
            e2,
            Health {
                hp_bp: 900,
                max_hp_bp: 1000,
            },
        )
        .unwrap();

    let bytes = world.snapshot_bytes().unwrap();
    assert_eq!(&bytes[0..4], b"AETH");
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        SNAPSHOT_FORMAT_VERSION
    );
    assert_eq!(&bytes[6..38], &world.schema_hash());

    let expected_hash = world.state_hash().unwrap();

    let mut restored = World::with_config(0, TICK_HZ, 1024);
    restored.register::<Health>();
    restored.register::<Transform2d>(); // reverse registration order still matches
    restored.restore_bytes(&bytes).unwrap();

    assert_eq!(restored.state_hash().unwrap(), expected_hash);
    assert_eq!(restored.tick(), Tick::new(120));
    assert_eq!(restored.world_seed(), 1337);
    assert_eq!(restored.event_cursor(), 7);
    // `-0.0` was canonicalized to `+0.0`.
    let t = restored.get::<Transform2d>(e0).unwrap();
    assert_eq!(t.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(t.y, 12.5);

    // Future spawn recycling must match identically.
    assert_eq!(world.spawn().unwrap(), restored.spawn().unwrap());
    assert_eq!(world.spawn().unwrap(), restored.spawn().unwrap());
    assert_eq!(world.state_hash().unwrap(), restored.state_hash().unwrap());
}

#[test]
fn snapshot_corruption_and_schema_mismatch_detection() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Health>();
    let e0 = world.spawn().unwrap();
    world.insert(e0, Transform2d { x: 1.0, y: 2.0 }).unwrap();

    let bytes = world.snapshot_bytes().unwrap();

    // Truncated.
    assert_eq!(
        WorldSnapshot::decode(&bytes[..10]).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );

    // Corrupted magic.
    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    assert_eq!(
        WorldSnapshot::decode(&bad_magic).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );

    // Corrupted payload byte.
    let mut bad_payload = bytes.clone();
    bad_payload[40] ^= 0x01;
    assert_eq!(
        WorldSnapshot::decode(&bad_payload).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );

    // Corrupted MAC byte.
    let mut bad_mac = bytes.clone();
    let last = bad_mac.len() - 1;
    bad_mac[last] ^= 0x80;
    assert_eq!(
        WorldSnapshot::decode(&bad_mac).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );

    // Valid MAC with unsupported format version.
    let mut bad_ver = bytes.clone();
    bad_ver[4..6].copy_from_slice(&99_u16.to_le_bytes());
    let mac_off = bad_ver.len() - 32;
    let new_mac = blake3::hash(&bad_ver[..mac_off]);
    bad_ver[mac_off..].copy_from_slice(new_mac.as_bytes());
    assert_eq!(
        WorldSnapshot::decode(&bad_ver).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );

    // Valid envelope loaded against mismatched schema_hash -> ERR_SCHEMA_MISMATCH.
    let mut other_world = World::new();
    other_world.register::<Transform2d>();
    other_world.register::<HealthV2>();
    assert_eq!(
        other_world.restore_bytes(&bytes).unwrap_err().code(),
        "ERR_SCHEMA_MISMATCH"
    );
}

#[test]
fn snapshot_rejects_unsorted_columns() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Health>();
    let mut snap = world.snapshot().unwrap();
    snap.payload.columns.reverse();
    let encoded = snap.encode().unwrap();
    assert_eq!(
        WorldSnapshot::decode(&encoded).unwrap_err().code(),
        "ERR_SNAPSHOT_CORRUPT"
    );
}

#[test]
fn patch_component_validates_and_normalizes() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Health>();
    world.register::<Tag>();

    let e0 = world.spawn().unwrap();
    world.insert(e0, Transform2d { x: 1.0, y: 2.0 }).unwrap();
    world
        .insert(
            e0,
            Health {
                hp_bp: 100,
                max_hp_bp: 200,
            },
        )
        .unwrap();
    world
        .insert(
            e0,
            Tag {
                label: "init".to_string(),
                priority: 1,
            },
        )
        .unwrap();

    // Valid partial patch + signed-zero normalization.
    world
        .patch_component(e0, "core.transform2d", &json!({ "x": -0.0 }))
        .unwrap();
    let t = world.get::<Transform2d>(e0).unwrap();
    assert_eq!(t.x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(t.y, 2.0);

    // Reject unknown field.
    assert_eq!(
        world
            .patch_component(e0, "combat.health", &json!({ "unknown": 1 }))
            .unwrap_err()
            .code(),
        "ERR_INVALID_PATCH"
    );

    // Reject wrong type.
    assert_eq!(
        world
            .patch_component(e0, "combat.health", &json!({ "hp_bp": "lots" }))
            .unwrap_err()
            .code(),
        "ERR_INVALID_PATCH"
    );

    // Reject negative value for uint32 format.
    assert_eq!(
        world
            .patch_component(e0, "core.tag", &json!({ "priority": -5 }))
            .unwrap_err()
            .code(),
        "ERR_INVALID_PATCH"
    );

    // Reject out-of-range f32 (becomes non-finite).
    assert_eq!(
        world
            .patch_component(e0, "core.transform2d", &json!({ "x": 1e300 }))
            .unwrap_err()
            .code(),
        "ERR_INVALID_PATCH"
    );

    // Reject null for non-nullable field.
    assert_eq!(
        world
            .patch_component(e0, "combat.health", &json!({ "hp_bp": null }))
            .unwrap_err()
            .code(),
        "ERR_INVALID_PATCH"
    );

    // Valid canonical JSON export has sorted keys.
    let json_val = world
        .get_component_json(e0, "combat.health")
        .unwrap()
        .unwrap();
    let serialized = serde_json::to_string(&json_val).unwrap();
    assert_eq!(serialized, r#"{"hp_bp":100,"max_hp_bp":200}"#);
}

#[test]
fn structural_diff_spawn_despawn_modify_and_truncation() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Health>();

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    world.insert(e0, Transform2d { x: 1.0, y: 2.0 }).unwrap();
    world
        .insert(
            e0,
            Health {
                hp_bp: 1000,
                max_hp_bp: 1000,
            },
        )
        .unwrap();
    world.insert(e1, Transform2d { x: 5.0, y: 5.0 }).unwrap();

    let snap_a = world.snapshot().unwrap();

    // Mutate world: despawn e1, spawn e2, modify e0.
    world.despawn(e1).unwrap();
    let e2 = world.spawn().unwrap(); // recycles index 1 with gen 2
    world
        .insert(
            e0,
            Transform2d {
                x: 3.123456,
                y: 2.0,
            },
        )
        .unwrap();
    world
        .insert(
            e0,
            Health {
                hp_bp: 750,
                max_hp_bp: 1000,
            },
        )
        .unwrap();
    let snap_b = world.snapshot().unwrap();

    let diff = world.diff(&snap_a, &snap_b, DiffMode::Display).unwrap();
    assert_eq!(diff.spawned, vec![e2]);
    assert_eq!(diff.despawned, vec![e1]);
    assert_eq!(diff.omitted_count, 0);
    assert_eq!(diff.hash_a, snap_a.state_hash().unwrap());
    assert_eq!(diff.hash_b, snap_b.state_hash().unwrap());
    assert_ne!(diff.hash_a, diff.hash_b);
    assert_eq!(diff.modified.len(), 2);

    assert_eq!(diff.modified[0].entity_id, e0);
    assert_eq!(diff.modified[0].component, "combat.health");
    assert_eq!(diff.modified[0].path, "hp_bp");
    assert_eq!(diff.modified[0].from, json!(1000));
    assert_eq!(diff.modified[0].to, json!(750));

    assert_eq!(diff.modified[1].entity_id, e0);
    assert_eq!(diff.modified[1].component, "core.transform2d");
    assert_eq!(diff.modified[1].path, "x");
    assert_eq!(diff.modified[1].from, json!(1.0));
    assert_eq!(diff.modified[1].to, json!(3.123)); // rounded to 3 decimals

    // Truncated diff caps total entries and sets omitted_count.
    let truncated = world
        .diff_truncated(&snap_a, &snap_b, DiffMode::Display, Some(2))
        .unwrap();
    assert_eq!(
        truncated.spawned.len() + truncated.despawned.len() + truncated.modified.len(),
        2
    );
    assert_eq!(truncated.omitted_count, 2);
}

#[test]
fn structural_diff_strict_preserves_hex_bits_and_detects_signed_zero() {
    let mut world = World::new();
    world.register::<Transform2d>();
    let e0 = world.spawn().unwrap();
    world.insert(e0, Transform2d { x: 0.0, y: 0.0 }).unwrap();
    let snap_pos = world.snapshot().unwrap();

    // Craft a snapshot whose raw Transform2d bytes carry `-0.0` instead of `+0.0`.
    let mut snap_neg = snap_pos.clone();
    let neg_bytes = postcard::to_allocvec(&Transform2d { x: -0.0, y: 0.0 }).unwrap();
    snap_neg.payload.columns[0].entries[0].1 = neg_bytes;

    let strict_diff = world.diff(&snap_pos, &snap_neg, DiffMode::Strict).unwrap();
    assert_eq!(strict_diff.modified.len(), 1);
    assert_eq!(strict_diff.modified[0].component, "core.transform2d");
    assert_eq!(strict_diff.modified[0].path, "x");
    let from_str = strict_diff.modified[0].from.as_str().unwrap();
    let to_str = strict_diff.modified[0].to.as_str().unwrap();
    assert!(from_str.contains("0x0000000000000000"), "got {from_str}");
    assert!(to_str.contains("0x8000000000000000"), "got {to_str}");
}

#[test]
fn postcard_compatibility_round_trips() {
    let entity = EntityId::new(7, 3);
    let encoded_entity = postcard::to_allocvec(&entity).unwrap();
    assert_eq!(
        postcard::from_bytes::<EntityId>(&encoded_entity).unwrap(),
        entity
    );

    let type_id = ComponentTypeId::from_name("combat.health");
    let encoded_tid = postcard::to_allocvec(&type_id).unwrap();
    assert_eq!(
        postcard::from_bytes::<ComponentTypeId>(&encoded_tid).unwrap(),
        type_id
    );

    let mut buf = CommandBuffer::new();
    buf.record_spawn(entity);
    buf.insert(
        entity,
        Health {
            hp_bp: 100,
            max_hp_bp: 200,
        },
    )
    .unwrap();
    buf.remove::<Health>(entity);
    buf.despawn(entity);
    let encoded_buf = postcard::to_allocvec(&buf).unwrap();
    assert_eq!(
        postcard::from_bytes::<CommandBuffer>(&encoded_buf).unwrap(),
        buf
    );
}
