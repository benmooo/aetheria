use aetheria_ecs::EntityId;
use aetheria_math::Vec2;
use wasmtime::{Caller, Memory};

use crate::types::ScriptError;

use super::OwnedHostState;

pub(super) fn get_guest_memory(
    caller: &mut Caller<'_, OwnedHostState>,
) -> Result<Memory, wasmtime::Error> {
    match caller.get_export("memory") {
        Some(wasmtime::Extern::Memory(mem)) => Ok(mem),
        _ => {
            let module_id = caller.data().core.meta().module_id.clone();
            let tick = caller.data().core.tick();
            Err(caller.data_mut().fail(ScriptError::Trapped {
                module_id,
                tick,
                reason: "guest module does not export linear `memory`".to_string(),
            }))
        }
    }
}

pub(super) fn read_guest_str(
    caller: &mut Caller<'_, OwnedHostState>,
    ptr: u32,
    len: u32,
) -> Result<String, wasmtime::Error> {
    let mem = get_guest_memory(caller)?;
    let start = ptr as usize;
    let count = len as usize;
    let end = start.checked_add(count).ok_or_else(|| {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest string pointer overflow".to_string(),
        })
    })?;
    let data = mem.data(&*caller);
    let mem_len = data.len();
    let Some(slice) = data.get(start..end) else {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: format!("guest string read [{start}..{end}) out of bounds (len={mem_len})"),
        }));
    };
    let copied = slice.to_vec();
    String::from_utf8(copied).map_err(|_| {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest string is not valid UTF-8".to_string(),
        })
    })
}

pub(super) fn write_guest_bytes(
    caller: &mut Caller<'_, OwnedHostState>,
    ptr: u32,
    bytes: &[u8],
) -> Result<(), wasmtime::Error> {
    let mem = get_guest_memory(caller)?;
    let start = ptr as usize;
    let end = start.checked_add(bytes.len()).ok_or_else(|| {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest write pointer overflow".to_string(),
        })
    })?;
    let data = mem.data_mut(&mut *caller);
    let Some(dest) = data.get_mut(start..end) else {
        let module_id = caller.data().core.meta().module_id.clone();
        let tick = caller.data().core.tick();
        return Err(caller.data_mut().fail(ScriptError::Trapped {
            module_id,
            tick,
            reason: "guest memory write out of bounds".to_string(),
        }));
    };
    dest.copy_from_slice(bytes);
    Ok(())
}

pub(super) fn write_entity_ids(
    caller: &mut Caller<'_, OwnedHostState>,
    out_ptr: u32,
    ids: &[EntityId],
) -> Result<i32, wasmtime::Error> {
    if !ids.is_empty() {
        let mut buf = Vec::with_capacity(ids.len() * 8);
        for id in ids {
            buf.extend_from_slice(&id.index.to_le_bytes());
            buf.extend_from_slice(&id.r#gen.to_le_bytes());
        }
        write_guest_bytes(caller, out_ptr, &buf)?;
    }
    Ok(i32::try_from(ids.len()).unwrap_or(i32::MAX))
}

pub(super) fn write_cast_hits(
    caller: &mut Caller<'_, OwnedHostState>,
    out_ptr: u32,
    hits: &[(EntityId, f32, Vec2, Vec2, bool)],
) -> Result<i32, wasmtime::Error> {
    if !hits.is_empty() {
        let mut buf = Vec::with_capacity(hits.len() * 32);
        for &(entity, distance, point, normal, is_sensor) in hits {
            buf.extend_from_slice(&entity.index.to_le_bytes());
            buf.extend_from_slice(&entity.r#gen.to_le_bytes());
            buf.extend_from_slice(&distance.to_le_bytes());
            buf.extend_from_slice(&point.x.to_le_bytes());
            buf.extend_from_slice(&point.y.to_le_bytes());
            buf.extend_from_slice(&normal.x.to_le_bytes());
            buf.extend_from_slice(&normal.y.to_le_bytes());
            buf.push(u8::from(is_sensor));
            buf.extend_from_slice(&[0u8; 3]);
        }
        write_guest_bytes(caller, out_ptr, &buf)?;
    }
    Ok(i32::try_from(hits.len()).unwrap_or(i32::MAX))
}
