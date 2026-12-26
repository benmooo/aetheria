use aetheria_ecs::EntityId;
use aetheria_ecs::schema::canonicalize_json;
use aetheria_math::Vec2;
use wasmtime::{Caller, Linker};

use crate::types::{ScriptAabb, ScriptCastShape, ScriptError, ScriptHostApi};

use super::guest_mem::{read_guest_str, write_cast_hits, write_entity_ids, write_guest_bytes};
use super::{HOST_MODULE_NAME, OwnedHostState};

pub(super) fn register_host_imports(
    linker: &mut Linker<OwnedHostState>,
) -> Result<(), ScriptError> {
    let map_err = |e: wasmtime::Error| ScriptError::ValidationFailed(format!("linker error: {e}"));

    // =========================================================================
    // aetheria:sim@0.1.0 imports (preserved for full backward compatibility)
    // =========================================================================

    // get_pos(index: u32, gen: u32, out_ptr: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_pos",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .get_pos(EntityId::new(index, generation));
                if let Some(pos) = s.map_script_err(res)? {
                    let mut buf = [0u8; 8];
                    buf[0..4].copy_from_slice(&pos.x.to_le_bytes());
                    buf[4..8].copy_from_slice(&pos.y.to_le_bytes());
                    write_guest_bytes(&mut caller, out_ptr, &buf)?;
                    Ok(1)
                } else {
                    Ok(0)
                }
            },
        )
        .map_err(map_err)?;

    // get_hp_bp(index: u32, gen: u32) -> i64
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_hp_bp",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32|
             -> Result<i64, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .get_hp_bp(EntityId::new(index, generation));
                Ok(s.map_script_err(res)?.unwrap_or(i64::MIN))
            },
        )
        .map_err(map_err)?;

    // query_radius(cx, cy, radius, tag_ptr, tag_len, max_results, out_ptr) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_radius",
            |mut caller: Caller<'_, OwnedHostState>,
             cx: f32,
             cy: f32,
             radius: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_radius(
                        Vec2::new(cx, cy),
                        radius,
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
            },
        )
        .map_err(map_err)?;

    // apply_impulse(index: u32, gen: u32, dx: f32, dy: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "apply_impulse",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             dx: f32,
             dy: f32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).apply_impulse(
                    EntityId::new(index, generation),
                    dx,
                    dy,
                );
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // spawn_prefab(prefab_ptr: u32, prefab_len: u32, x: f32, y: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "spawn_prefab",
            |mut caller: Caller<'_, OwnedHostState>,
             prefab_ptr: u32,
             prefab_len: u32,
             x: f32,
             y: f32|
             -> Result<i32, wasmtime::Error> {
                let prefab = read_guest_str(&mut caller, prefab_ptr, prefab_len)?;
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .spawn_prefab(&prefab, Vec2::new(x, y));
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_event(kind_ptr, kind_len, payload_ptr, payload_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_event",
            |mut caller: Caller<'_, OwnedHostState>,
             kind_ptr: u32,
             kind_len: u32,
             payload_ptr: u32,
             payload_len: u32|
             -> Result<i32, wasmtime::Error> {
                let kind = read_guest_str(&mut caller, kind_ptr, kind_len)?;
                let payload = read_guest_str(&mut caller, payload_ptr, payload_len)?;
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).emit_event(&kind, &payload);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // rng_next_u32(stream: u32) -> u32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "rng_next_u32",
            |mut caller: Caller<'_, OwnedHostState>, stream: u32| -> Result<u32, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).rng_next_u32(stream);
                s.map_script_err(res)
            },
        )
        .map_err(map_err)?;

    // =========================================================================
    // aetheria:sim@0.2.0 imports (ADR-0010 §3)
    // =========================================================================

    // get_input(player_id: u32, out_ptr: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_input",
            |mut caller: Caller<'_, OwnedHostState>,
             player_id: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let pid = u8::try_from(player_id).map_err(|_| {
                    caller
                        .data_mut()
                        .fail(ScriptError::ValidationFailed(format!(
                            "get_input player_id {player_id} exceeds u8::MAX"
                        )))
                })?;
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).get_input(pid);
                if let Some(input) = s.map_script_err(res)? {
                    let mut buf = [0u8; 12];
                    buf[0] = input.player_id;
                    buf[1] = input.move_x as u8;
                    buf[2] = input.move_y as u8;
                    buf[3] = 0;
                    buf[4..6].copy_from_slice(&input.aim_x.to_le_bytes());
                    buf[6..8].copy_from_slice(&input.aim_y.to_le_bytes());
                    buf[8..12].copy_from_slice(&input.action_bits.to_le_bytes());
                    write_guest_bytes(&mut caller, out_ptr, &buf)?;
                    Ok(1)
                } else {
                    Ok(0)
                }
            },
        )
        .map_err(map_err)?;

    // get_component_json(index, gen, comp_ptr, comp_len, out_ptr, out_cap) -> i32
    // Returns `-1` when absent, `-2` when `out_cap` is too small, or bytes written.
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "get_component_json",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             comp_ptr: u32,
             comp_len: u32,
             out_ptr: u32,
             out_cap: u32|
             -> Result<i32, wasmtime::Error> {
                let component = read_guest_str(&mut caller, comp_ptr, comp_len)?;
                let maybe_json = {
                    let s = caller.data_mut();
                    let res = s
                        .core
                        .session(&mut s.world)
                        .get_component_json(EntityId::new(index, generation), &component);
                    s.map_script_err(res)?
                };
                let Some(json) = maybe_json else {
                    return Ok(-1);
                };
                let bytes = json.as_bytes();
                if bytes.len() > out_cap as usize {
                    return Ok(-2);
                }
                write_guest_bytes(&mut caller, out_ptr, bytes)?;
                Ok(i32::try_from(bytes.len()).unwrap_or(i32::MAX))
            },
        )
        .map_err(map_err)?;

    // query_aabb(min_x, min_y, max_x, max_y, tag_ptr, tag_len, max_results, out_ptr) -> i32
    #[allow(clippy::too_many_arguments)]
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_aabb",
            |mut caller: Caller<'_, OwnedHostState>,
             min_x: f32,
             min_y: f32,
             max_x: f32,
             max_y: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_aabb(
                        ScriptAabb::new(min_x, min_y, max_x, max_y),
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
            },
        )
        .map_err(map_err)?;

    // query_tag(tag_ptr, tag_len, max_results, out_ptr) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_tag",
            |mut caller: Caller<'_, OwnedHostState>,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let ids = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_tag(&tag, max_results);
                    s.map_script_err(res)?
                };
                write_entity_ids(&mut caller, out_ptr, &ids)
            },
        )
        .map_err(map_err)?;

    // query_raycast(ox, oy, dx, dy, max_dist, tag_ptr, tag_len, max_results, out_ptr) -> i32
    #[allow(clippy::too_many_arguments)]
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_raycast",
            |mut caller: Caller<'_, OwnedHostState>,
             ox: f32,
             oy: f32,
             dx: f32,
             dy: f32,
             max_dist: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let hits = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_raycast(
                        Vec2::new(ox, oy),
                        Vec2::new(dx, dy),
                        max_dist,
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                let packed: Vec<_> = hits
                    .into_iter()
                    .map(|h| (h.entity, h.distance, h.point, h.normal, h.is_sensor))
                    .collect();
                write_cast_hits(&mut caller, out_ptr, &packed)
            },
        )
        .map_err(map_err)?;

    // query_shapecast(ox, oy, dx, dy, shape_kind, param_a, param_b, max_dist, tag_ptr, tag_len, max_results, out_ptr) -> i32
    #[allow(clippy::too_many_arguments)]
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "query_shapecast",
            |mut caller: Caller<'_, OwnedHostState>,
             ox: f32,
             oy: f32,
             dx: f32,
             dy: f32,
             shape_kind: u32,
             param_a: f32,
             param_b: f32,
             max_dist: f32,
             tag_ptr: u32,
             tag_len: u32,
             max_results: u32,
             out_ptr: u32|
             -> Result<i32, wasmtime::Error> {
                let shape = match shape_kind {
                    0 => ScriptCastShape::Circle { radius: param_a },
                    1 => ScriptCastShape::Cuboid {
                        half_width: param_a,
                        half_height: param_b,
                    },
                    other => {
                        return Err(caller.data_mut().fail(ScriptError::ValidationFailed(
                            format!("query_shapecast unknown shape_kind {other}"),
                        )));
                    }
                };
                let tag = read_guest_str(&mut caller, tag_ptr, tag_len)?;
                let hits = {
                    let s = caller.data_mut();
                    let res = s.core.session(&mut s.world).query_shapecast(
                        Vec2::new(ox, oy),
                        Vec2::new(dx, dy),
                        shape,
                        max_dist,
                        &tag,
                        max_results,
                    );
                    s.map_script_err(res)?
                };
                let packed: Vec<_> = hits
                    .into_iter()
                    .map(|h| (h.entity, h.distance, h.point, h.normal, h.is_sensor))
                    .collect();
                write_cast_hits(&mut caller, out_ptr, &packed)
            },
        )
        .map_err(map_err)?;

    // read_bus_events(kind_ptr, kind_len, since_seq, max_results, out_ptr, out_cap) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "read_bus_events",
            |mut caller: Caller<'_, OwnedHostState>,
             kind_ptr: u32,
             kind_len: u32,
             since_seq: u64,
             max_results: u32,
             out_ptr: u32,
             out_cap: u32|
             -> Result<i32, wasmtime::Error> {
                let kind = read_guest_str(&mut caller, kind_ptr, kind_len)?;
                let events = {
                    let s = caller.data_mut();
                    let res =
                        s.core
                            .session(&mut s.world)
                            .read_bus_events(&kind, since_seq, max_results);
                    s.map_script_err(res)?
                };
                let raw_val = serde_json::to_value(&events).map_err(|e| {
                    caller
                        .data_mut()
                        .fail(ScriptError::ValidationFailed(format!(
                            "bus events encode: {e}"
                        )))
                })?;
                let json = serde_json::to_string(&canonicalize_json(&raw_val)).map_err(|e| {
                    caller
                        .data_mut()
                        .fail(ScriptError::ValidationFailed(format!(
                            "bus events canonical encode: {e}"
                        )))
                })?;
                let bytes = json.as_bytes();
                if bytes.len() > out_cap as usize {
                    return Ok(-2);
                }
                write_guest_bytes(&mut caller, out_ptr, bytes)?;
                Ok(i32::try_from(bytes.len()).unwrap_or(i32::MAX))
            },
        )
        .map_err(map_err)?;

    // despawn(index: u32, gen: u32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "despawn",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32|
             -> Result<i32, wasmtime::Error> {
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .despawn(EntityId::new(index, generation));
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // patch_component_json(index, gen, comp_ptr, comp_len, patch_ptr, patch_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "patch_component_json",
            |mut caller: Caller<'_, OwnedHostState>,
             index: u32,
             generation: u32,
             comp_ptr: u32,
             comp_len: u32,
             patch_ptr: u32,
             patch_len: u32|
             -> Result<i32, wasmtime::Error> {
                let component = read_guest_str(&mut caller, comp_ptr, comp_len)?;
                let patch_json = read_guest_str(&mut caller, patch_ptr, patch_len)?;
                let s = caller.data_mut();
                let res = s.core.session(&mut s.world).patch_component_json(
                    EntityId::new(index, generation),
                    &component,
                    &patch_json,
                );
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // request_level_transition(level_ptr, level_len, spawn_ptr, spawn_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "request_level_transition",
            |mut caller: Caller<'_, OwnedHostState>,
             level_ptr: u32,
             level_len: u32,
             spawn_ptr: u32,
             spawn_len: u32|
             -> Result<i32, wasmtime::Error> {
                let level_id = read_guest_str(&mut caller, level_ptr, level_len)?;
                let entry_spawn = read_guest_str(&mut caller, spawn_ptr, spawn_len)?;
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .request_level_transition(&level_id, &entry_spawn);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_cue(cue_ptr, cue_len, x: f32, y: f32, intensity: f32) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_cue",
            |mut caller: Caller<'_, OwnedHostState>,
             cue_ptr: u32,
             cue_len: u32,
             x: f32,
             y: f32,
             intensity: f32|
             -> Result<i32, wasmtime::Error> {
                let cue_id = read_guest_str(&mut caller, cue_ptr, cue_len)?;
                let s = caller.data_mut();
                let res =
                    s.core
                        .session(&mut s.world)
                        .emit_cue(&cue_id, Vec2::new(x, y), intensity);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    // emit_ui_signal(key_ptr, key_len, val_ptr, val_len) -> i32
    linker
        .func_wrap(
            HOST_MODULE_NAME,
            "emit_ui_signal",
            |mut caller: Caller<'_, OwnedHostState>,
             key_ptr: u32,
             key_len: u32,
             val_ptr: u32,
             val_len: u32|
             -> Result<i32, wasmtime::Error> {
                let key = read_guest_str(&mut caller, key_ptr, key_len)?;
                let value_json = read_guest_str(&mut caller, val_ptr, val_len)?;
                let s = caller.data_mut();
                let res = s
                    .core
                    .session(&mut s.world)
                    .emit_ui_signal(&key, &value_json);
                s.map_script_err(res)?;
                Ok(0)
            },
        )
        .map_err(map_err)?;

    Ok(())
}
