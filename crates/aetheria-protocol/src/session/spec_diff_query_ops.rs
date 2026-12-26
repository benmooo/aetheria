//! `spec.diff` and `world.query_filtered` command handlers on [`SessionManager`].

use std::collections::BTreeMap;
use std::path::Component;
use std::path::Path;

use aetheria_blueprint::{Health, PrefabRef, Tags, Transform2D};
use aetheria_sim::SimRunner;
use aetheria_spec::{SpecDiffReport, SpecHotReloader};

use super::SessionManager;
use super::helpers::entity_component_names;
use crate::commands::{
    DEFAULT_WORLD_QUERY_LIMIT, FilteredEntityView, MAX_WORLD_QUERY_LIMIT, SpecDiffParams,
    WorldQueryFilteredParams, WorldQueryFilteredResult,
};
use crate::error::{ErrorCode, ProtocolError};

impl SessionManager {
    pub(super) fn spec_diff(&self, p: SpecDiffParams) -> Result<SpecDiffReport, ProtocolError> {
        let before = resolve_spec_map(p.before, p.before_dir.as_deref(), "before")?;
        let after = resolve_spec_map(p.after, p.after_dir.as_deref(), "after")?;
        Ok(SpecHotReloader::new(before).diff_candidate(&after))
    }

    pub(super) fn world_query_filtered(
        &self,
        p: WorldQueryFilteredParams,
    ) -> Result<WorldQueryFilteredResult, ProtocolError> {
        let f = &p.filter;
        validate_filter(f)?;

        let s = self.session(&p.world_id)?;
        let world = s.sim.world();
        let tick = s.sim.tick().as_u64();

        let spatial = match (f.center, f.radius) {
            (Some([cx, cy]), Some(r)) => Some((f64::from(cx), f64::from(cy), f64::from(r))),
            _ => None,
        };
        let has_hp_filter = f.min_hp.is_some() || f.max_hp.is_some();
        let limit = f
            .limit
            .unwrap_or(DEFAULT_WORLD_QUERY_LIMIT)
            .min(MAX_WORLD_QUERY_LIMIT);

        let mut all_ids = world.alive_entities();
        all_ids.sort();

        let mut total_matched = 0usize;
        let mut entities = Vec::new();

        for eid in all_ids {
            let components = entity_component_names(world, eid);
            if !f.required_components.iter().all(|c| components.contains(c)) {
                continue;
            }
            if f.excluded_components.iter().any(|c| components.contains(c)) {
                continue;
            }

            let tags: Vec<String> = world
                .get::<Tags>(eid)
                .map(|t| t.0.iter().cloned().collect())
                .unwrap_or_default();
            if let Some(ref req_tag) = f.tag
                && !tags.iter().any(|t| t == req_tag)
            {
                continue;
            }

            let position = world.get::<Transform2D>(eid).map(|t| [t.x, t.y]);
            if let Some((cx, cy, r)) = spatial {
                let Some([px, py]) = position else {
                    continue;
                };
                let dx = f64::from(px) - cx;
                let dy = f64::from(py) - cy;
                if dx * dx + dy * dy > r * r {
                    continue;
                }
            }

            let (hp_bp, max_hp_bp) = world
                .get::<Health>(eid)
                .map_or((None, None), |h| (Some(h.hp_bp), Some(h.max_hp_bp)));
            if has_hp_filter {
                let Some(hp) = hp_bp else {
                    continue;
                };
                if f.min_hp.is_some_and(|min| hp < min) || f.max_hp.is_some_and(|max| hp > max) {
                    continue;
                }
            }

            total_matched += 1;
            if entities.len() < limit {
                let prefab = world.get::<PrefabRef>(eid).map(|pr| pr.prefab_id.clone());
                entities.push(FilteredEntityView {
                    entity_id: eid,
                    prefab,
                    position,
                    hp_bp,
                    max_hp_bp,
                    tags,
                    components,
                });
            }
        }

        let truncated = total_matched > entities.len();
        Ok(WorldQueryFilteredResult {
            tick,
            total_matched,
            truncated,
            entities,
        })
    }
}

fn resolve_spec_map(
    inline: BTreeMap<String, String>,
    dir: Option<&str>,
    label: &str,
) -> Result<BTreeMap<String, String>, ProtocolError> {
    let Some(raw_dir) = dir else {
        return Ok(inline);
    };
    if !inline.is_empty() {
        return Err(ProtocolError::invalid_params(format!(
            "Specify either `{label}` or `{label}_dir`, not both"
        )));
    }
    let path = Path::new(raw_dir);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ProtocolError::path_escape(format!(
            "Path traversal (`..`) rejected in `{label}_dir`: `{raw_dir}`"
        )));
    }
    let canon = std::fs::canonicalize(path).map_err(|err| {
        ProtocolError::path_escape(format!("Invalid `{label}_dir` `{raw_dir}`: {err}"))
    })?;
    if !canon.is_dir() {
        return Err(ProtocolError::invalid_params(format!(
            "`{label}_dir` `{raw_dir}` is not a directory"
        )));
    }
    aetheria_verify::feel::load_project_toml_files(&canon).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInvalidParams,
            format!(
                "Failed loading TOML files from `{}`: {err}",
                canon.display()
            ),
        )
    })
}

fn validate_filter(f: &crate::commands::WorldQueryFilter) -> Result<(), ProtocolError> {
    match (f.center, f.radius) {
        (Some(_), None) | (None, Some(_)) => {
            return Err(ProtocolError::invalid_params(
                "filter.center and filter.radius must both be specified together",
            ));
        }
        (Some([cx, cy]), Some(r)) => {
            if !cx.is_finite() || !cy.is_finite() {
                return Err(ProtocolError::invalid_params(
                    "filter.center coordinates must be finite",
                ));
            }
            if !r.is_finite() || r < 0.0 {
                return Err(ProtocolError::invalid_params(
                    "filter.radius must be finite and >= 0.0",
                ));
            }
        }
        (None, None) => {}
    }
    if let (Some(min_hp), Some(max_hp)) = (f.min_hp, f.max_hp)
        && min_hp > max_hp
    {
        return Err(ProtocolError::invalid_params(
            "filter.min_hp must be <= filter.max_hp",
        ));
    }
    Ok(())
}
