//! Structural snapshot diffing (`Display` vs `Strict` modes with token-budget truncation).

use crate::entity::EntityId;
use crate::error::EcsError;
use crate::schema::{ComponentTypeId, FieldDiff, SchemaRegistry};
use crate::snapshot::WorldSnapshot;
use aetheria_math::{StateHash, canonicalize_f64};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Controls float presentation and strictness in [`WorldDiff`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DiffMode {
    /// Rounds floats to 3 decimal places for compact human/LLM readability.
    Display,
    /// Preserves exact decimal values and attaches IEEE-754 hex bit patterns when needed.
    Strict,
}

/// A single component field change recorded in [`WorldDiff`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModifiedEntry {
    /// Entity whose component changed.
    pub entity_id: EntityId,
    /// Canonical component name (e.g., `"combat.health"`).
    pub component: String,
    /// Field path inside the component (empty string `""` for whole-component add/remove).
    pub path: String,
    /// Previous value (`null` when component or field was absent).
    pub from: Value,
    /// New value (`null` when component or field was removed).
    pub to: Value,
}

/// Structural diff between two [`WorldSnapshot`] instances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldDiff {
    /// Entities present in `snap_b` but not `snap_a` (ascending [`EntityId`]).
    pub spawned: Vec<EntityId>,
    /// Entities present in `snap_a` but not `snap_b` (ascending [`EntityId`]).
    pub despawned: Vec<EntityId>,
    /// Field-level component modifications on entities alive in both snapshots.
    pub modified: Vec<ModifiedEntry>,
    /// Number of entries omitted due to token-budget truncation (`0` if untruncated).
    pub omitted_count: usize,
    /// Canonical `BLAKE3` state hash of `snap_a`.
    pub hash_a: StateHash,
    /// Canonical `BLAKE3` state hash of `snap_b`.
    pub hash_b: StateHash,
}

/// Computes a structural diff between `snap_a` and `snap_b` using `registry`.
pub fn diff_snapshots(
    registry: &SchemaRegistry,
    snap_a: &WorldSnapshot,
    snap_b: &WorldSnapshot,
    mode: DiffMode,
    max_entries: Option<usize>,
) -> Result<WorldDiff, EcsError> {
    let hash_a = snap_a.state_hash()?;
    let hash_b = snap_b.state_hash()?;

    if snap_a.schema_hash != snap_b.schema_hash {
        return Err(EcsError::schema_mismatch(
            snap_a.schema_hash,
            snap_b.schema_hash,
        ));
    }

    let alive_a = alive_set_from_state(
        &snap_a.payload.allocator.generations,
        &snap_a.payload.allocator.alive,
    );
    let alive_b = alive_set_from_state(
        &snap_b.payload.allocator.generations,
        &snap_b.payload.allocator.alive,
    );

    let spawned: Vec<EntityId> = alive_b.difference(&alive_a).copied().collect();
    let despawned: Vec<EntityId> = alive_a.difference(&alive_b).copied().collect();
    let common: BTreeSet<EntityId> = alive_a.intersection(&alive_b).copied().collect();

    let cols_a: BTreeMap<ComponentTypeId, BTreeMap<EntityId, &[u8]>> = snap_a
        .payload
        .columns
        .iter()
        .map(|c| {
            let map = c.entries.iter().map(|(e, b)| (*e, b.as_slice())).collect();
            (c.type_id, map)
        })
        .collect();
    let cols_b: BTreeMap<ComponentTypeId, BTreeMap<EntityId, &[u8]>> = snap_b
        .payload
        .columns
        .iter()
        .map(|c| {
            let map = c.entries.iter().map(|(e, b)| (*e, b.as_slice())).collect();
            (c.type_id, map)
        })
        .collect();

    let mut all_type_ids: BTreeSet<ComponentTypeId> = BTreeSet::new();
    for k in cols_a.keys().chain(cols_b.keys()) {
        all_type_ids.insert(*k);
    }

    let mut modified: Vec<ModifiedEntry> = Vec::new();
    for entity in &common {
        for &type_id in &all_type_ids {
            let bytes_a = cols_a.get(&type_id).and_then(|m| m.get(entity)).copied();
            let bytes_b = cols_b.get(&type_id).and_then(|m| m.get(entity)).copied();

            if bytes_a == bytes_b {
                continue;
            }

            let meta = registry
                .get_by_id(type_id)
                .ok_or(EcsError::ComponentTypeIdNotRegistered(type_id))?;

            match (bytes_a, bytes_b) {
                (None, Some(bb)) => {
                    let val_b = (meta.deserialize_postcard_to_json)(bb)?;
                    modified.push(ModifiedEntry {
                        entity_id: *entity,
                        component: meta.canonical_name.to_string(),
                        path: String::new(),
                        from: Value::Null,
                        to: format_value_for_mode(&val_b, mode),
                    });
                }
                (Some(ba), None) => {
                    let val_a = (meta.deserialize_postcard_to_json)(ba)?;
                    modified.push(ModifiedEntry {
                        entity_id: *entity,
                        component: meta.canonical_name.to_string(),
                        path: String::new(),
                        from: format_value_for_mode(&val_a, mode),
                        to: Value::Null,
                    });
                }
                (Some(ba), Some(bb)) => {
                    let val_a = (meta.deserialize_postcard_to_json)(ba)?;
                    let val_b = (meta.deserialize_postcard_to_json)(bb)?;
                    let field_diffs = match mode {
                        DiffMode::Strict => diff_json_values_strict(&val_a, &val_b),
                        DiffMode::Display => (meta.diff_values)(&val_a, &val_b),
                    };
                    if field_diffs.is_empty() && mode == DiffMode::Strict {
                        // Raw postcard bytes differed despite identical JSON (e.g., non-canonical encoding).
                        modified.push(ModifiedEntry {
                            entity_id: *entity,
                            component: meta.canonical_name.to_string(),
                            path: String::new(),
                            from: format_strict_mismatch(&val_a, ba),
                            to: format_strict_mismatch(&val_b, bb),
                        });
                    } else {
                        for fd in field_diffs {
                            modified.push(format_field_diff(entity, meta.canonical_name, fd, mode));
                        }
                    }
                }
                (None, None) => {}
            }
        }
    }

    modified.sort_by(|a, b| {
        a.entity_id
            .cmp(&b.entity_id)
            .then_with(|| a.component.cmp(&b.component))
            .then_with(|| a.path.cmp(&b.path))
    });

    let mut omitted_count = 0usize;
    let mut final_spawned = spawned;
    let mut final_despawned = despawned;
    let mut final_modified = modified;

    if let Some(budget) = max_entries {
        let mut remaining = budget;

        if final_spawned.len() > remaining {
            omitted_count += final_spawned.len() - remaining;
            final_spawned.truncate(remaining);
            remaining = 0;
        } else {
            remaining -= final_spawned.len();
        }

        if final_despawned.len() > remaining {
            omitted_count += final_despawned.len() - remaining;
            final_despawned.truncate(remaining);
            remaining = 0;
        } else {
            remaining -= final_despawned.len();
        }

        if final_modified.len() > remaining {
            omitted_count += final_modified.len() - remaining;
            final_modified.truncate(remaining);
        }
    }

    Ok(WorldDiff {
        spawned: final_spawned,
        despawned: final_despawned,
        modified: final_modified,
        omitted_count,
        hash_a,
        hash_b,
    })
}

fn alive_set_from_state(generations: &[u32], alive: &[bool]) -> BTreeSet<EntityId> {
    let mut set = BTreeSet::new();
    for (idx, (&generation, &is_alive)) in generations.iter().zip(alive.iter()).enumerate() {
        if is_alive
            && generation != 0
            && let Ok(index) = u32::try_from(idx)
        {
            set.insert(EntityId::new(index, generation));
        }
    }
    set
}

fn diff_json_values_strict(a: &Value, b: &Value) -> Vec<FieldDiff> {
    let mut out = Vec::new();
    diff_json_strict_recursive(a, b, "", &mut out);
    out
}

fn json_values_bitwise_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => match (na.as_f64(), nb.as_f64()) {
            (Some(fa), Some(fb)) if !(na.is_i64() || na.is_u64() || nb.is_i64() || nb.is_u64()) => {
                fa.to_bits() == fb.to_bits()
            }
            _ => na == nb,
        },
        _ => a == b,
    }
}

fn diff_json_strict_recursive(a: &Value, b: &Value, path: &str, out: &mut Vec<FieldDiff>) {
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            let mut keys: BTreeMap<&str, ()> = BTreeMap::new();
            for k in ma.keys() {
                keys.insert(k.as_str(), ());
            }
            for k in mb.keys() {
                keys.insert(k.as_str(), ());
            }
            for key in keys.into_keys() {
                let child_path = if path.is_empty() {
                    key.to_string()
                } else {
                    format!("{path}.{key}")
                };
                match (ma.get(key), mb.get(key)) {
                    (Some(va), Some(vb)) => diff_json_strict_recursive(va, vb, &child_path, out),
                    (Some(va), None) => out.push(FieldDiff {
                        path: child_path,
                        from: va.clone(),
                        to: Value::Null,
                    }),
                    (None, Some(vb)) => out.push(FieldDiff {
                        path: child_path,
                        from: Value::Null,
                        to: vb.clone(),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(aa), Value::Array(ab)) if aa.len() == ab.len() => {
            for (i, (va, vb)) in aa.iter().zip(ab.iter()).enumerate() {
                let child_path = if path.is_empty() {
                    format!("[{i}]")
                } else {
                    format!("{path}[{i}]")
                };
                diff_json_strict_recursive(va, vb, &child_path, out);
            }
        }
        _ if !json_values_bitwise_eq(a, b) => out.push(FieldDiff {
            path: path.to_string(),
            from: a.clone(),
            to: b.clone(),
        }),
        _ => {}
    }
}

fn format_field_diff(
    entity: &EntityId,
    component: &str,
    fd: FieldDiff,
    mode: DiffMode,
) -> ModifiedEntry {
    let (from, to) = match mode {
        DiffMode::Display => (
            format_value_for_mode(&fd.from, DiffMode::Display),
            format_value_for_mode(&fd.to, DiffMode::Display),
        ),
        DiffMode::Strict => format_strict_pair(&fd.from, &fd.to),
    };
    ModifiedEntry {
        entity_id: *entity,
        component: component.to_string(),
        path: fd.path,
        from,
        to,
    }
}

fn format_strict_pair(from: &Value, to: &Value) -> (Value, Value) {
    if let (Value::Number(na), Value::Number(nb)) = (from, to)
        && let (Some(fa), Some(fb)) = (na.as_f64(), nb.as_f64())
    {
        let is_int_pair = na.as_i64().is_some()
            || na.as_u64().is_some()
            || nb.as_i64().is_some()
            || nb.as_u64().is_some();
        if !is_int_pair && fa.to_bits() != fb.to_bits() {
            return (
                Value::String(format!("{fa} (0x{:016x})", fa.to_bits())),
                Value::String(format!("{fb} (0x{:016x})", fb.to_bits())),
            );
        }
    }
    (from.clone(), to.clone())
}

fn format_strict_mismatch(value: &Value, raw_bytes: &[u8]) -> Value {
    let hex: String = raw_bytes.iter().map(|b| format!("{b:02x}")).collect();
    serde_json::json!({
        "value": value,
        "bytes_hex": format!("0x{hex}"),
    })
}

fn format_value_for_mode(value: &Value, mode: DiffMode) -> Value {
    if mode == DiffMode::Strict {
        return value.clone();
    }
    match value {
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                return value.clone();
            }
            if let Some(f) = n.as_f64() {
                let rounded = canonicalize_f64((f * 1000.0).round() / 1000.0);
                if let Some(num) = Number::from_f64(rounded) {
                    return Value::Number(num);
                }
            }
            value.clone()
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|i| format_value_for_mode(i, mode))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), format_value_for_mode(v, mode));
            }
            Value::Object(out)
        }
        Value::Null | Value::Bool(_) | Value::String(_) => value.clone(),
    }
}
