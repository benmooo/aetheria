//! Read-only raycast, shapecast, and event-bus query validation & canonicalization
//! helpers shared across [`crate::ScriptHostCore`], [`crate::ScriptApiSession`],
//! `WasmtimeScriptHost`, and [`crate::StaticGuestPlugin`] hosts.

use aetheria_ecs::schema::canonicalize_json;
use aetheria_math::{Vec2, canonicalize_f32};
use serde_json::Value;

use crate::host_api::ScriptHostCore;
use crate::types::{
    ScriptBusEvent, ScriptCapability, ScriptCastShape, ScriptError, ScriptHostApi,
    ScriptRaycastHit, ScriptShapeCastHit, ScriptWorldView,
};

pub(crate) fn validate_cast_shape(
    core: &mut ScriptHostCore,
    shape: ScriptCastShape,
) -> Result<ScriptCastShape, ScriptError> {
    match shape {
        ScriptCastShape::Circle { radius } => {
            let r = core.validate_f32(radius, "query_shapecast.shape.radius")?;
            if r <= 0.0 {
                return Err(ScriptError::ValidationFailed(
                    "query_shapecast circle radius must be > 0.0".to_string(),
                ));
            }
            Ok(ScriptCastShape::Circle { radius: r })
        }
        ScriptCastShape::Cuboid {
            half_width,
            half_height,
        } => {
            let hw = core.validate_f32(half_width, "query_shapecast.shape.half_width")?;
            let hh = core.validate_f32(half_height, "query_shapecast.shape.half_height")?;
            if hw <= 0.0 || hh <= 0.0 {
                return Err(ScriptError::ValidationFailed(
                    "query_shapecast cuboid half_extents must be > 0.0".to_string(),
                ));
            }
            Ok(ScriptCastShape::Cuboid {
                half_width: hw,
                half_height: hh,
            })
        }
    }
}

pub(crate) fn validate_ray_args(
    core: &mut ScriptHostCore,
    origin: Vec2,
    dir: Vec2,
    max_distance: f32,
    prefix: &str,
) -> Result<(Vec2, Vec2, f32), ScriptError> {
    let norm_origin = core.validate_vec2(origin, &format!("{prefix}.origin"))?;
    let norm_dir = core.validate_vec2(dir, &format!("{prefix}.dir"))?;
    if norm_dir.x == 0.0 && norm_dir.y == 0.0 {
        return Err(ScriptError::ValidationFailed(format!(
            "{prefix} dir must be non-zero"
        )));
    }
    let norm_dist = core.validate_f32(max_distance, &format!("{prefix}.max_distance"))?;
    if norm_dist < 0.0 {
        return Err(ScriptError::ValidationFailed(format!(
            "{prefix} max_distance must be non-negative"
        )));
    }
    Ok((norm_origin, norm_dir, norm_dist))
}

pub(crate) fn exec_query_raycast(
    core: &mut ScriptHostCore,
    world: &dyn ScriptWorldView,
    origin: Vec2,
    dir: Vec2,
    max_distance: f32,
    tag: &str,
    max_results: u32,
) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
    core.require_capability(ScriptCapability::ReadWorld)?;
    core.consume_fuel(6)?;
    let (o, d, dist) = validate_ray_args(core, origin, dir, max_distance, "query_raycast")?;
    let clamped_max = max_results.min(core.limits().max_query_results);
    let mut hits: Vec<ScriptRaycastHit> = world
        .query_raycast(o, d, dist, tag, clamped_max)
        .into_iter()
        .filter(|h| {
            h.distance.is_finite()
                && h.distance >= 0.0
                && h.point.is_finite()
                && h.normal.is_finite()
        })
        .map(|mut h| {
            h.distance = canonicalize_f32(h.distance);
            h.point = h.point.canonicalized();
            h.normal = h.normal.canonicalized();
            h
        })
        .collect();
    hits.sort_by_key(|h| (h.distance.to_bits(), h.entity));
    hits.truncate(clamped_max as usize);
    Ok(hits)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn exec_query_shapecast(
    core: &mut ScriptHostCore,
    world: &dyn ScriptWorldView,
    origin: Vec2,
    dir: Vec2,
    shape: ScriptCastShape,
    max_distance: f32,
    tag: &str,
    max_results: u32,
) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
    core.require_capability(ScriptCapability::ReadWorld)?;
    core.consume_fuel(6)?;
    let (o, d, dist) = validate_ray_args(core, origin, dir, max_distance, "query_shapecast")?;
    let norm_shape = validate_cast_shape(core, shape)?;
    let clamped_max = max_results.min(core.limits().max_query_results);
    let mut hits: Vec<ScriptShapeCastHit> = world
        .query_shapecast(o, d, norm_shape, dist, tag, clamped_max)
        .into_iter()
        .filter(|h| {
            h.distance.is_finite()
                && h.distance >= 0.0
                && h.point.is_finite()
                && h.normal.is_finite()
        })
        .map(|mut h| {
            h.distance = canonicalize_f32(h.distance);
            h.point = h.point.canonicalized();
            h.normal = h.normal.canonicalized();
            h
        })
        .collect();
    hits.sort_by_key(|h| (h.distance.to_bits(), h.entity));
    hits.truncate(clamped_max as usize);
    Ok(hits)
}

pub(crate) fn exec_read_bus_events(
    core: &mut ScriptHostCore,
    world: &dyn ScriptWorldView,
    kind: &str,
    since_seq: u64,
    max_results: u32,
) -> Result<Vec<ScriptBusEvent>, ScriptError> {
    core.require_capability(ScriptCapability::ReadWorld)?;
    core.consume_fuel(4)?;
    let clamped_max = max_results.min(core.limits().max_query_results);
    let mut events: Vec<ScriptBusEvent> = world
        .read_bus_events(kind, since_seq, clamped_max)
        .into_iter()
        .filter(|ev| ev.seq >= since_seq && (kind.is_empty() || ev.kind == kind))
        .map(|mut ev| {
            if let Ok(parsed) = serde_json::from_str::<Value>(&ev.payload_json)
                && let Ok(encoded) = serde_json::to_string(&canonicalize_json(&parsed))
            {
                ev.payload_json = encoded;
            }
            ev
        })
        .collect();
    events.sort_by(|a, b| (a.tick, a.seq, &a.kind).cmp(&(b.tick, b.seq, &b.kind)));
    events.truncate(clamped_max as usize);
    Ok(events)
}

/// Read-only query & event bridge helper wrapping [`ScriptHostApi`] for
/// `query_raycast`, `query_shapecast`, and `read_bus_events`.
pub struct ScriptQueryBridge<'a> {
    api: &'a mut dyn ScriptHostApi,
}

impl<'a> ScriptQueryBridge<'a> {
    /// Wraps an active [`ScriptHostApi`] boundary.
    pub fn new(api: &'a mut dyn ScriptHostApi) -> Self {
        Self { api }
    }

    /// Executes a bounded read-only raycast query (`ReadWorld`).
    pub fn query_raycast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptRaycastHit>, ScriptError> {
        self.api
            .query_raycast(origin, dir, max_distance, tag, max_results)
    }

    /// Executes a bounded read-only swept shape-cast query (`ReadWorld`).
    pub fn query_shapecast(
        &mut self,
        origin: Vec2,
        dir: Vec2,
        shape: ScriptCastShape,
        max_distance: f32,
        tag: &str,
        max_results: u32,
    ) -> Result<Vec<ScriptShapeCastHit>, ScriptError> {
        self.api
            .query_shapecast(origin, dir, shape, max_distance, tag, max_results)
    }

    /// Reads bounded event bus records matching `kind` with `seq >= since_seq` (`ReadWorld`).
    pub fn read_bus_events(
        &mut self,
        kind: &str,
        since_seq: u64,
        max_results: u32,
    ) -> Result<Vec<ScriptBusEvent>, ScriptError> {
        self.api.read_bus_events(kind, since_seq, max_results)
    }
}
