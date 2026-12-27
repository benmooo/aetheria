//! Deterministic candidate repair generation helpers for invariant violations.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{EntityId, World};
use aetheria_sim::InvariantViolation;
use aetheria_spec::InvariantDef;
use serde_json::{Map, Value, json};

use super::types::{RepairAction, RepairProposal};

#[derive(Copy, Clone, Debug)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn from_json(value: &Value) -> Option<Self> {
        if let Some(i) = value.as_i64() {
            return Some(Self::Int(i));
        }
        let f = value.as_f64()?;
        f.is_finite().then_some(Self::Float(f))
    }

    fn as_f64(self) -> f64 {
        match self {
            Self::Int(i) => i as f64,
            Self::Float(f) => f,
        }
    }

    fn for_value(self, template: Self) -> Self {
        match template {
            Self::Float(_) => Self::Float(self.as_f64()),
            Self::Int(_) => match self {
                Self::Int(i) => Self::Int(i),
                Self::Float(f)
                    if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 =>
                {
                    Self::Int(f as i64)
                }
                Self::Float(f) => Self::Float(f),
            },
        }
    }

    fn to_json(self) -> Value {
        match self {
            Self::Int(i) => json!(i),
            Self::Float(f) => json!(f),
        }
    }
}

pub(super) fn propose_field_range(
    world: &World,
    def: &InvariantDef,
    violation: &InvariantViolation,
    per_issue_limit: usize,
    total_limit: usize,
    map: &mut BTreeMap<String, RepairProposal>,
) -> usize {
    let (Some(component), Some(field)) = (def.component.as_deref(), def.field.as_deref()) else {
        return 0;
    };
    let entities: Vec<EntityId> = if violation.entities.is_empty() {
        world.alive_entities()
    } else {
        violation
            .entities
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let mut generated = 0usize;
    for (inspected, entity) in entities.into_iter().enumerate() {
        if generated >= per_issue_limit
            || (inspected >= per_issue_limit && !violation.entities.is_empty())
            || map.len() >= total_limit
        {
            break;
        }
        let Ok(Some(value)) = world.get_component_json(entity, component) else {
            continue;
        };
        let Some(obj) = value.as_object() else {
            continue;
        };
        let Some(raw_value) = obj.get(field) else {
            continue;
        };
        let Some(current) = Num::from_json(raw_value) else {
            continue;
        };
        let target = clamp_target(def, obj, field, current);
        let Some((target_num, reason)) = target else {
            continue;
        };
        let target_value = target_num.to_json();
        let mut patch = Map::new();
        patch.insert(field.to_string(), target_value.clone());
        let patch_value = Value::Object(patch);
        let id = format!(
            "{}:patch:{}:{component}.{field}:{}",
            violation.rule_id,
            entity.versioned_label(),
            canonical_json(&target_value)
        );
        let proposal = RepairProposal {
            id,
            rule_id: violation.rule_id.clone(),
            action: RepairAction::PatchComponent {
                entity,
                component: component.to_string(),
                patch: patch_value,
            },
            description: format!(
                "clamp {component}.{field} on {} from {} to {} ({reason})",
                entity.versioned_label(),
                canonical_json(raw_value),
                canonical_json(&target_value)
            ),
            estimated_cost: 1,
        };
        insert_proposal(map, proposal);
        generated += 1;
    }
    generated
}

fn clamp_target(
    def: &InvariantDef,
    obj: &Map<String, Value>,
    field: &str,
    current: Num,
) -> Option<(Num, String)> {
    if let Some(min) = def.min
        && current.as_f64() < min as f64
    {
        let target = Num::Int(min).for_value(current);
        return Some((target, format!("min {min}")));
    }
    let mut upper: Option<(Num, String)> = None;
    if let Some(max) = def.max
        && current.as_f64() > max as f64
    {
        upper = Some((Num::Int(max).for_value(current), format!("max {max}")));
    }
    if let Some(max_field) = def.max_field.as_deref()
        && let Some(max_val) = obj.get(max_field).and_then(Num::from_json)
        && current.as_f64() > max_val.as_f64()
    {
        let candidate = max_val.for_value(current);
        let replace = match &upper {
            None => true,
            Some((existing, _)) => candidate.as_f64() < existing.as_f64(),
        };
        if replace {
            upper = Some((
                candidate,
                format!(
                    "{field} > {max_field} ({})",
                    canonical_json(&max_val.to_json())
                ),
            ));
        }
    }
    upper
}

pub(super) fn propose_entity_cap(
    world: &World,
    violation: &InvariantViolation,
    per_issue_limit: usize,
    total_limit: usize,
    map: &mut BTreeMap<String, RepairProposal>,
) -> usize {
    let candidates: Vec<EntityId> = if violation.entities.is_empty() {
        let mut alive = world.alive_entities();
        alive.reverse();
        alive
    } else {
        let mut mentioned: Vec<EntityId> = violation
            .entities
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        mentioned.sort_unstable();
        mentioned
    };
    let mut generated = 0usize;
    for entity in candidates {
        if generated >= per_issue_limit || map.len() >= total_limit {
            break;
        }
        if !world.is_alive(entity) || entity_has_tag(world, entity, "player") {
            continue;
        }
        let proposal = RepairProposal {
            id: format!("{}:despawn:{}", violation.rule_id, entity.versioned_label()),
            rule_id: violation.rule_id.clone(),
            action: RepairAction::DespawnEntity { entity },
            description: format!(
                "despawn non-player entity {} to relieve entity_cap",
                entity.versioned_label()
            ),
            estimated_cost: 2,
        };
        insert_proposal(map, proposal);
        generated += 1;
    }
    generated
}

fn entity_has_tag(world: &World, entity: EntityId, tag: &str) -> bool {
    match world.get_component_json(entity, "core.tags") {
        Ok(Some(Value::Array(items))) => items.iter().any(|v| v.as_str() == Some(tag)),
        _ => false,
    }
}

pub(super) fn custom_mitigation(
    rule_id: &str,
    kind: &str,
    entities: &[EntityId],
    detail: &str,
) -> RepairProposal {
    let mut sorted_entities = entities.to_vec();
    sorted_entities.sort_unstable();
    sorted_entities.dedup();
    let payload = json!({
        "rule_id": rule_id,
        "entities": sorted_entities,
    });
    let id = format!("{rule_id}:custom:{kind}:{}", canonical_json(&payload));
    RepairProposal {
        id,
        rule_id: rule_id.to_string(),
        action: RepairAction::Custom {
            kind: kind.to_string(),
            payload,
        },
        description: format!("apply custom `{kind}` repair for `{rule_id}`: {detail}"),
        estimated_cost: 2,
    }
}

pub(super) fn insert_proposal(
    map: &mut BTreeMap<String, RepairProposal>,
    proposal: RepairProposal,
) {
    let key = format!("{}\u{0}{}", proposal.rule_id, action_key(&proposal.action));
    let replace = match map.get(&key) {
        None => true,
        Some(existing) => {
            (
                proposal.id.as_str(),
                proposal.estimated_cost,
                proposal.description.as_str(),
            ) < (
                existing.id.as_str(),
                existing.estimated_cost,
                existing.description.as_str(),
            )
        }
    };
    if replace {
        map.insert(key, proposal);
    }
}

pub(super) fn dedup_proposals(proposals: Vec<RepairProposal>) -> Vec<RepairProposal> {
    let mut map = BTreeMap::new();
    for proposal in proposals {
        insert_proposal(&mut map, proposal);
    }
    map.into_values().collect()
}

pub(super) fn sort_proposals(mut proposals: Vec<RepairProposal>) -> Vec<RepairProposal> {
    proposals.sort_by(|a, b| {
        (a.estimated_cost, a.rule_id.as_str(), a.id.as_str()).cmp(&(
            b.estimated_cost,
            b.rule_id.as_str(),
            b.id.as_str(),
        ))
    });
    proposals
}

fn action_key(action: &RepairAction) -> String {
    match action {
        RepairAction::PatchComponent {
            entity,
            component,
            patch,
        } => format!(
            "patch:{}:{component}:{}",
            entity.versioned_label(),
            canonical_json(patch)
        ),
        RepairAction::DespawnEntity { entity } => {
            format!("despawn:{}", entity.versioned_label())
        }
        RepairAction::Custom { kind, payload } => {
            format!("custom:{kind}:{}", canonical_json(payload))
        }
    }
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => Value::String(s.clone()).to_string(),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .filter_map(|k| {
                    map.get(k)
                        .map(|v| format!("{}:{}", Value::String(k.clone()), canonical_json(v)))
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}
