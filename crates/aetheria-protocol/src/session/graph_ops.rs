//! `perceive.graph` command handler on [`SessionManager`].

use aetheria_perception::{SemanticWorldGraphConfig, build_semantic_world_graph};
use aetheria_sim::SimRunner;

use super::SessionManager;
use super::helpers::to_val;
use crate::commands::{PerceiveGraphParams, PerceiveGraphResult};
use crate::error::ProtocolError;

impl SessionManager {
    pub(super) fn perceive_graph(
        &self,
        p: PerceiveGraphParams,
    ) -> Result<PerceiveGraphResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let mut cfg = SemanticWorldGraphConfig::default();
        if let Some(v) = p.max_tokens {
            if v == 0 {
                return Err(ProtocolError::invalid_params("max_tokens must be > 0"));
            }
            cfg.max_tokens = v;
        }
        if let Some(v) = p.proximity_radius {
            cfg.proximity_radius = positive_finite(v, "proximity_radius")?;
        }
        if let Some(v) = p.los_radius {
            cfg.los_radius = positive_finite(v, "los_radius")?;
        }
        if let Some(v) = p.max_proximity_neighbors {
            if v == 0 {
                return Err(ProtocolError::invalid_params(
                    "max_proximity_neighbors must be > 0",
                ));
            }
            cfg.max_proximity_neighbors = v;
        }
        if let Some(v) = p.max_edges {
            if v == 0 {
                return Err(ProtocolError::invalid_params("max_edges must be > 0"));
            }
            cfg.max_edges = v;
        }
        if let Some(v) = p.reachability_cell_size {
            cfg.reachability_cell_size = positive_finite(v, "reachability_cell_size")?;
        }
        if let Some(v) = p.max_reachability_cells {
            if v == 0 {
                return Err(ProtocolError::invalid_params(
                    "max_reachability_cells must be > 0",
                ));
            }
            cfg.max_reachability_cells = v;
        }
        let graph = build_semantic_world_graph(
            s.sim.world(),
            s.sim.tick(),
            s.sim.last_hash(),
            Some(&s.scene_hierarchy),
            &cfg,
        );
        Ok(PerceiveGraphResult {
            graph: to_val(graph)?,
        })
    }
}

fn positive_finite(value: f32, field: &str) -> Result<f32, ProtocolError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(ProtocolError::invalid_params(format!(
            "{field} must be finite and > 0"
        )));
    }
    Ok(value)
}
