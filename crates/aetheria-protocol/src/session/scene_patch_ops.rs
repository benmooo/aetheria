//! Atomic `scene.patch` handler on [`SessionManager`].

use std::collections::{BTreeMap, BTreeSet};

use aetheria_blueprint::PrefabRef;
use aetheria_ecs::{Command, CommandBuffer, EntityId};
use aetheria_sim::{Severity, SimRunner};
use aetheria_verify::{InvariantCtx, InvariantMode, InvariantSuite};
use serde_json::{Map, Value};

use super::{SessionManager, WorldSession};
use crate::commands::{
    SceneEntityDiff, ScenePatchDiff, ScenePatchOp, ScenePatchParams, ScenePatchPreflight,
    ScenePatchResult, SceneReparentRecord,
};
use crate::error::{ErrorCode, ProtocolError};

#[derive(Default)]
struct ApplyState {
    spawned: Vec<EntityId>,
    reparented: Vec<SceneReparentRecord>,
    touched_before: BTreeMap<(EntityId, String), Option<Value>>,
    touched_entities: BTreeSet<EntityId>,
    operations_applied: usize,
}

struct ApplyOutcome {
    state: ApplyState,
    modified: Vec<SceneEntityDiff>,
    entity_count_after: u32,
    hash_candidate: String,
    preflight: ScenePatchPreflight,
}

impl SessionManager {
    pub(super) fn scene_patch(
        &mut self,
        p: ScenePatchParams,
    ) -> Result<ScenePatchResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let backup = s.sim.capture_backup()?;
        let hierarchy_before = s.scene_hierarchy.clone();
        let hash_before = s.sim.state_hash()?.to_hex();
        let entity_count_before = s.sim.world().entity_count();

        let outcome: Result<ApplyOutcome, ProtocolError> = (|| {
            let mut state = ApplyState::default();
            for op in &p.ops {
                apply_op(s, op, &mut state)?;
            }
            let hash_candidate = s.sim.state_hash()?.to_hex();
            let entity_count_after = s.sim.world().entity_count();
            let mut modified = Vec::new();
            for ((entity, component), before) in &state.touched_before {
                let after = s.sim.world().get_component_json(*entity, component)?;
                modified.push(SceneEntityDiff {
                    entity: *entity,
                    component: component.clone(),
                    before: before.clone(),
                    after,
                });
            }
            let preflight = evaluate_preflight(s, p.preflight_invariants)?;
            Ok(ApplyOutcome {
                state,
                modified,
                entity_count_after,
                hash_candidate,
                preflight,
            })
        })();

        let outcome = match outcome {
            Ok(value) => value,
            Err(err) => {
                let restored = s.sim.restore_backup(&backup).map_err(ProtocolError::from);
                s.scene_hierarchy = hierarchy_before;
                restored?;
                return Err(err);
            }
        };

        let commit = !p.dry_run && outcome.preflight.passed;
        let (applied, rolled_back, hash_after) = if commit {
            s.sim.refresh_initial_checkpoint();
            (true, false, outcome.hash_candidate.clone())
        } else {
            s.sim.restore_backup(&backup)?;
            s.scene_hierarchy = hierarchy_before;
            (false, true, hash_before.clone())
        };

        let spawned = outcome.state.spawned;
        let diff = ScenePatchDiff {
            spawned: spawned.clone(),
            modified: outcome.modified,
            entity_count_before,
            entity_count_after: outcome.entity_count_after,
            hash_before: hash_before.clone(),
            hash_after: outcome.hash_candidate,
        };
        Ok(ScenePatchResult {
            world_id: p.world_id,
            applied,
            dry_run: p.dry_run,
            rolled_back,
            operations_applied: outcome.state.operations_applied,
            spawned_entities: spawned,
            touched_entities: outcome.state.touched_entities.into_iter().collect(),
            reparented: outcome.state.reparented,
            diff,
            preflight: outcome.preflight,
            hash_before,
            hash_after,
        })
    }
}

fn apply_op(
    s: &mut WorldSession,
    op: &ScenePatchOp,
    state: &mut ApplyState,
) -> Result<(), ProtocolError> {
    match op {
        ScenePatchOp::SpawnPrefab {
            prefab,
            position,
            rotation,
            parent,
            components,
        } => {
            let compiled = s
                .sim
                .project()
                .prefabs
                .get(prefab.as_str())
                .cloned()
                .ok_or_else(|| {
                    ProtocolError::invalid_params(format!("Unknown prefab `{prefab}`"))
                })?;
            if let Some(parent_id) = *parent
                && !s.sim.world().is_alive(parent_id)
            {
                return Err(ProtocolError::invalid_params(format!(
                    "Parent entity `{parent_id}` is not alive"
                )));
            }
            let mut base_components = Vec::with_capacity(compiled.components.len());
            for (name, raw) in &compiled.components {
                let value: Value = serde_json::from_str(raw).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInvalidPatch,
                        format!("Invalid compiled prefab component `{name}`: {err}"),
                    )
                })?;
                base_components.push((name.clone(), value));
            }

            let eid = s.sim.world_mut().spawn()?;
            {
                let world = s.sim.world_mut();
                let _ = world.insert(
                    eid,
                    PrefabRef {
                        prefab_id: prefab.clone(),
                    },
                );
                let mut buffer = CommandBuffer::new();
                for (name, value) in &base_components {
                    let meta = world.registry().get_by_name(name).ok_or_else(|| {
                        ProtocolError::new(
                            ErrorCode::ErrInvalidPatch,
                            format!("Unknown component `{name}`"),
                        )
                    })?;
                    let type_id = meta.type_id;
                    let bytes = (meta.serialize_json_to_postcard)(value).map_err(|err| {
                        ProtocolError::new(ErrorCode::ErrInvalidPatch, err.to_string())
                    })?;
                    buffer.push(Command::Insert {
                        entity: eid,
                        type_id,
                        bytes,
                    });
                }
                world.flush_commands(&mut buffer)?;
            }

            for (component, patch) in components {
                if s.sim.world().registry().get_by_name(component).is_none() {
                    return Err(ProtocolError::new(
                        ErrorCode::ErrInvalidPatch,
                        format!("Unknown component `{component}`"),
                    ));
                }
                let has_component = s.sim.world().get_component_json(eid, component)?.is_some();
                if has_component {
                    s.sim.world_mut().patch_component(eid, component, patch)?;
                } else {
                    insert_full_component(s, eid, component, patch)?;
                }
            }

            if position.is_some() || rotation.is_some() {
                apply_spawn_transform(s, eid, *position, *rotation)?;
            }
            if let Some(parent_id) = *parent {
                s.scene_hierarchy
                    .attach(eid, parent_id)
                    .map_err(|err| ProtocolError::invalid_params(err.to_string()))?;
            }
            state.spawned.push(eid);
            state.operations_applied += 1;
        }
        ScenePatchOp::Reparent { entity, parent } => {
            let entity = *entity;
            if !s.sim.world().is_alive(entity) {
                return Err(ProtocolError::invalid_params(format!(
                    "Entity `{entity}` is not alive"
                )));
            }
            if let Some(parent_id) = *parent
                && !s.sim.world().is_alive(parent_id)
            {
                return Err(ProtocolError::invalid_params(format!(
                    "Parent entity `{parent_id}` is not alive"
                )));
            }
            let previous_parent = s.scene_hierarchy.parent(entity);
            if let Some(parent_id) = *parent {
                s.scene_hierarchy
                    .attach(entity, parent_id)
                    .map_err(|err| ProtocolError::invalid_params(err.to_string()))?;
            } else {
                let _ = s.scene_hierarchy.detach(entity);
            }
            state.reparented.push(SceneReparentRecord {
                entity,
                previous_parent,
                new_parent: *parent,
            });
            state.operations_applied += 1;
        }
        ScenePatchOp::SetTransform { entity, x, y, rot } => {
            if x.is_none() && y.is_none() && rot.is_none() {
                return Err(ProtocolError::invalid_params(
                    "scene.patch set_transform requires at least one of `x`, `y`, or `rot`",
                ));
            }
            let entity = *entity;
            if !s.sim.world().is_alive(entity) {
                return Err(ProtocolError::invalid_params(format!(
                    "Entity `{entity}` is not alive"
                )));
            }
            record_before(s, state, entity, "core.transform2d")?;
            let mut patch = Map::new();
            if let Some(value) = *x {
                patch.insert("x".to_string(), finite_value(value, "set_transform.x")?);
            }
            if let Some(value) = *y {
                patch.insert("y".to_string(), finite_value(value, "set_transform.y")?);
            }
            if let Some(value) = *rot {
                patch.insert("rot".to_string(), finite_value(value, "set_transform.rot")?);
            }
            s.sim
                .world_mut()
                .patch_component(entity, "core.transform2d", &Value::Object(patch))?;
            state.operations_applied += 1;
        }
        ScenePatchOp::PatchComponent {
            entity,
            component,
            patch,
        } => {
            let entity = *entity;
            if !s.sim.world().is_alive(entity) {
                return Err(ProtocolError::invalid_params(format!(
                    "Entity `{entity}` is not alive"
                )));
            }
            if s.sim.world().registry().get_by_name(component).is_none() {
                return Err(ProtocolError::new(
                    ErrorCode::ErrInvalidPatch,
                    format!("Unknown component `{component}`"),
                ));
            }
            record_before(s, state, entity, component)?;
            s.sim
                .world_mut()
                .patch_component(entity, component, patch)?;
            state.operations_applied += 1;
        }
    }
    Ok(())
}

fn record_before(
    s: &WorldSession,
    state: &mut ApplyState,
    entity: EntityId,
    component: &str,
) -> Result<(), ProtocolError> {
    let key = (entity, component.to_string());
    if let std::collections::btree_map::Entry::Vacant(entry) = state.touched_before.entry(key) {
        let before = s.sim.world().get_component_json(entity, component)?;
        entry.insert(before);
    }
    state.touched_entities.insert(entity);
    Ok(())
}

fn apply_spawn_transform(
    s: &mut WorldSession,
    entity: EntityId,
    position: Option<[f32; 2]>,
    rotation: Option<f32>,
) -> Result<(), ProtocolError> {
    let has_transform = s
        .sim
        .world()
        .get_component_json(entity, "core.transform2d")?
        .is_some();
    if has_transform {
        let mut patch = Map::new();
        if let Some([x, y]) = position {
            patch.insert("x".to_string(), finite_value(x, "position[0]")?);
            patch.insert("y".to_string(), finite_value(y, "position[1]")?);
        }
        if let Some(rot) = rotation {
            patch.insert("rot".to_string(), finite_value(rot, "rotation")?);
        }
        s.sim
            .world_mut()
            .patch_component(entity, "core.transform2d", &Value::Object(patch))?;
    } else {
        let [x, y] = position.unwrap_or([0.0, 0.0]);
        let rot = rotation.unwrap_or(0.0);
        let mut payload = Map::new();
        payload.insert("x".to_string(), finite_value(x, "position[0]")?);
        payload.insert("y".to_string(), finite_value(y, "position[1]")?);
        payload.insert("rot".to_string(), finite_value(rot, "rotation")?);
        insert_full_component(s, entity, "core.transform2d", &Value::Object(payload))?;
    }
    Ok(())
}

fn insert_full_component(
    s: &mut WorldSession,
    entity: EntityId,
    component: &str,
    payload: &Value,
) -> Result<(), ProtocolError> {
    let world = s.sim.world();
    let meta = world.registry().get_by_name(component).ok_or_else(|| {
        ProtocolError::new(
            ErrorCode::ErrInvalidPatch,
            format!("Unknown component `{component}`"),
        )
    })?;
    let validated = aetheria_ecs::schema::merge_and_validate_patch(
        &Value::Null,
        payload,
        &meta.json_schema,
        meta.canonical_name,
    )
    .map_err(ProtocolError::from)?;
    let bytes = (meta.serialize_json_to_postcard)(&validated)
        .map_err(|err| ProtocolError::new(ErrorCode::ErrInvalidPatch, err.to_string()))?;
    let type_id = meta.type_id;
    let mut buffer = CommandBuffer::new();
    buffer.push(Command::Insert {
        entity,
        type_id,
        bytes,
    });
    s.sim.world_mut().flush_commands(&mut buffer)?;
    Ok(())
}

fn finite_value(value: f32, field: &str) -> Result<Value, ProtocolError> {
    if !value.is_finite() {
        return Err(ProtocolError::new(
            ErrorCode::ErrInvalidPatch,
            format!("non-finite float in `{field}`"),
        ));
    }
    let number = serde_json::Number::from_f64(f64::from(value)).ok_or_else(|| {
        ProtocolError::new(
            ErrorCode::ErrInvalidPatch,
            format!("non-finite float in `{field}`"),
        )
    })?;
    Ok(Value::Number(number))
}

fn evaluate_preflight(
    s: &WorldSession,
    enabled: bool,
) -> Result<ScenePatchPreflight, ProtocolError> {
    if !enabled {
        return Ok(ScenePatchPreflight {
            checked: false,
            passed: true,
            rules_checked: 0,
            violations: Vec::new(),
        });
    }
    let suite = InvariantSuite::from_defs(&s.sim.project().invariants)
        .map_err(|err| ProtocolError::new(ErrorCode::ErrSpecValidation, err.to_string()))?;
    let ctx = InvariantCtx {
        tick: s.sim.tick(),
        world: s.sim.world(),
        max_penetration_depth: 0.0,
        tick_duration_us: 0,
        entity_cap: s.sim.project().manifest.simulation.entity_cap,
    };
    let violations = suite.evaluate(&ctx, InvariantMode::CollectAll);
    let passed = violations
        .iter()
        .all(|violation| !matches!(violation.severity, Severity::Error | Severity::Fatal));
    Ok(ScenePatchPreflight {
        checked: true,
        passed,
        rules_checked: suite.len(),
        violations,
    })
}
