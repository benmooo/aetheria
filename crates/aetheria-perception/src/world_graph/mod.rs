//! Deterministic semantic world graph perception (`SemanticWorldGraph`, `WorldGraphEdge`).
//!
//! Builds a typed, canonically sorted entity graph with five edge relations
//! (`Spatial`, `Hierarchy`, `LineOfSight`, `Reachability`, `Proximity`), a hard edge cap,
//! and deterministic token-budget pruning.
//!
//! Determinism notes:
//! - Nodes are constructed for every alive entity in ascending [`EntityId`] order. Entities
//!   without a finite `core.transform2d` fall back to their `world.room_bounds` center, then
//!   `(0.0, 0.0)`. Tags are sorted and deduplicated.
//! - Focus selection prefers the lowest-id `"player"` node, falling back to the lowest-id node.
//! - Edges are canonically sorted by `(from, to, kind, distance_bits)` and deduplicated.
//! - `Proximity` pairs keep each node's nearest `max_proximity_neighbors` neighbors and emit
//!   each undirected pair once from the smaller to the larger `EntityId`.
//! - The hard edge cap keeps higher-priority kinds first
//!   (`Hierarchy` > `Spatial` > `LineOfSight` > `Reachability` > `Proximity`), tie-broken by
//!   canonical key. Token pruning drops lowest-priority edges first, then lowest-priority nodes
//!   (keeping the player/focus and actors longest), recomputing the estimate after each step.

mod scene;
mod visibility;

use std::collections::BTreeSet;

use aetheria_ecs::{EntityId, World};
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use aetheria_sim::SceneHierarchy;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Relation kind for an edge in a [`SemanticWorldGraph`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WorldGraphEdgeKind {
    /// Room containment or collider overlap (`distance = 0.0`).
    Spatial,
    /// Scene hierarchy parent-to-child relation (`distance = 0.0`).
    Hierarchy,
    /// Unobstructed line of sight from focus to target.
    LineOfSight,
    /// Grid-reachable path from focus to target (cell-step path distance).
    Reachability,
    /// Nearby entity pair within `proximity_radius`.
    Proximity,
}

/// A directed typed edge between two graph nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldGraphEdge {
    /// Source node entity.
    pub from: EntityId,
    /// Destination node entity.
    pub to: EntityId,
    /// Semantic relation kind.
    pub kind: WorldGraphEdgeKind,
    /// Canonicalized distance (`0.0` for containment/hierarchy/overlap).
    pub distance: f32,
}

impl WorldGraphEdge {
    /// Creates a canonicalized edge.
    #[must_use]
    pub(crate) fn new(
        from: EntityId,
        to: EntityId,
        kind: WorldGraphEdgeKind,
        distance: f32,
    ) -> Self {
        Self {
            from,
            to,
            kind,
            distance: canonicalize_f32(distance),
        }
    }

    /// Returns the canonical sort and dedup key for this edge.
    #[must_use]
    pub fn canonical_key(&self) -> (EntityId, EntityId, WorldGraphEdgeKind, u32) {
        (
            self.from,
            self.to,
            self.kind,
            canonicalize_f32(self.distance).to_bits(),
        )
    }
}

/// Semantic graph node describing a single alive entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldGraphNode {
    /// Full versioned entity handle.
    pub entity: EntityId,
    /// Compact label (`"e<index>"`).
    pub label: String,
    /// Optional prefab identifier (`core.prefab_ref`).
    pub prefab: Option<String>,
    /// Canonical sorted, deduplicated semantic tags (`core.tags`).
    pub tags: Vec<String>,
    /// World X coordinate (canonicalized).
    pub x: f32,
    /// World Y coordinate (canonicalized).
    pub y: f32,
    /// Deterministic classification: `"player"`, `"enemy"`, `"pickup"`, `"projectile"`,
    /// `"door"`, `"key"`, `"room"`, `"wall"`, `"prop"`, or `"other"`.
    pub role: String,
}

/// Configuration for [`build_semantic_world_graph`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticWorldGraphConfig {
    /// Soft token budget for the serialized graph (default `600`).
    pub max_tokens: usize,
    /// Maximum Euclidean distance for `Proximity` edges (default `96.0`).
    pub proximity_radius: f32,
    /// Maximum Euclidean distance for `LineOfSight` edges (default `192.0`).
    pub los_radius: f32,
    /// Maximum nearest neighbors considered per node for `Proximity` (default `4`).
    pub max_proximity_neighbors: usize,
    /// Hard cap on edges retained after canonical sorting (default `512`).
    pub max_edges: usize,
    /// Reachability grid cell size in world units (default `8.0`).
    pub reachability_cell_size: f32,
    /// Maximum reachability grid cells before deterministic coarsening (default `4096`).
    pub max_reachability_cells: usize,
}

impl Default for SemanticWorldGraphConfig {
    fn default() -> Self {
        Self {
            max_tokens: 600,
            proximity_radius: 96.0,
            los_radius: 192.0,
            max_proximity_neighbors: 4,
            max_edges: 512,
            reachability_cell_size: 8.0,
            max_reachability_cells: 4096,
        }
    }
}

/// Token-budgeted deterministic semantic graph snapshot for a single tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticWorldGraph {
    /// Tick represented by this graph.
    pub tick: Tick,
    /// Lowercase hex `BLAKE3` state hash.
    pub state_hash: String,
    /// Retained nodes sorted by ascending `EntityId`.
    pub nodes: Vec<WorldGraphNode>,
    /// Retained edges sorted canonically by `canonical_key`.
    pub edges: Vec<WorldGraphEdge>,
    /// Total nodes generated before token pruning.
    pub total_nodes: usize,
    /// Total unique edges generated before edge cap/token pruning.
    pub total_edges: usize,
    /// Nodes omitted by token pruning.
    pub omitted_nodes: usize,
    /// Edges omitted by edge cap and token pruning.
    pub omitted_edges: usize,
    /// Deterministic token estimate (`ceil(serialized_json_bytes / 4)`).
    pub estimated_tokens: usize,
}

pub(crate) fn sanitize_radius(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.max(0.0))
    } else {
        0.0
    }
}

const fn kind_priority(kind: WorldGraphEdgeKind) -> u8 {
    match kind {
        WorldGraphEdgeKind::Hierarchy => 0,
        WorldGraphEdgeKind::Spatial => 1,
        WorldGraphEdgeKind::LineOfSight => 2,
        WorldGraphEdgeKind::Reachability => 3,
        WorldGraphEdgeKind::Proximity => 4,
    }
}

fn node_drop_rank(node: &WorldGraphNode, focus: Option<EntityId>) -> u8 {
    if node.role == "player" || focus == Some(node.entity) {
        return 0;
    }
    match node.role.as_str() {
        "enemy" => 1,
        "door" => 2,
        "key" => 3,
        "pickup" => 4,
        "projectile" => 5,
        "room" => 6,
        "wall" => 7,
        "prop" => 8,
        _ => 9,
    }
}

/// Recomputes `estimated_tokens` to a fixed point so the stored value matches serialization.
fn refresh_estimate(graph: &mut SemanticWorldGraph) {
    let mut estimate = 0usize;
    for _ in 0..16 {
        graph.estimated_tokens = estimate;
        let bytes = serde_json::to_string(&graph).map_or(0, |json| json.len());
        let next = bytes.div_ceil(4);
        if next == estimate {
            break;
        }
        estimate = next;
    }
    graph.estimated_tokens = estimate;
}

fn prune_to_budget(graph: &mut SemanticWorldGraph, max_tokens: usize, focus: Option<EntityId>) {
    // Keep a compact node core first so relation edges survive the default token budget,
    // then shed edges and finally nodes when even the core exceeds the budget.
    const COMPACT_NODE_CORE: usize = 4;
    loop {
        refresh_estimate(graph);
        if graph.estimated_tokens <= max_tokens {
            break;
        }
        if graph.nodes.len() > COMPACT_NODE_CORE {
            let drop_idx = graph
                .nodes
                .iter()
                .enumerate()
                .max_by_key(|(_, node)| (node_drop_rank(node, focus), node.entity))
                .map(|(idx, _)| idx);
            if let Some(idx) = drop_idx {
                let removed = graph.nodes.remove(idx);
                graph
                    .edges
                    .retain(|edge| edge.from != removed.entity && edge.to != removed.entity);
                continue;
            }
        }
        if !graph.edges.is_empty() {
            let drop_idx = graph
                .edges
                .iter()
                .enumerate()
                .max_by_key(|(_, edge)| (kind_priority(edge.kind), edge.canonical_key()))
                .map(|(idx, _)| idx);
            if let Some(idx) = drop_idx {
                graph.edges.remove(idx);
                continue;
            }
        }
        if !graph.nodes.is_empty() {
            let drop_idx = graph
                .nodes
                .iter()
                .enumerate()
                .max_by_key(|(_, node)| (node_drop_rank(node, focus), node.entity))
                .map(|(idx, _)| idx);
            if let Some(idx) = drop_idx {
                let removed = graph.nodes.remove(idx);
                graph
                    .edges
                    .retain(|edge| edge.from != removed.entity && edge.to != removed.entity);
                continue;
            }
        }
        break;
    }
    refresh_estimate(graph);
}

/// Builds a deterministic token-budgeted [`SemanticWorldGraph`] from an immutable [`World`].
#[must_use]
pub fn build_semantic_world_graph(
    world: &World,
    tick: Tick,
    state_hash: StateHash,
    hierarchy: Option<&SceneHierarchy>,
    config: &SemanticWorldGraphConfig,
) -> SemanticWorldGraph {
    let scene = scene::SceneData::extract(world);
    let focus = scene.focus;
    let total_nodes = scene.nodes.len();

    let mut edges = Vec::new();
    edges.extend(scene::build_hierarchy_edges(&scene, hierarchy));
    edges.extend(scene::build_spatial_edges(&scene));
    edges.extend(visibility::build_los_edges(&scene, config));
    edges.extend(visibility::build_reachability_edges(&scene, config));
    edges.extend(scene::build_proximity_edges(&scene, config));

    edges.sort_by_key(WorldGraphEdge::canonical_key);
    let mut seen: BTreeSet<(EntityId, EntityId, WorldGraphEdgeKind, u32)> = BTreeSet::new();
    edges.retain(|edge| seen.insert(edge.canonical_key()));
    let total_edges = edges.len();

    if edges.len() > config.max_edges {
        edges.sort_by_key(|edge| (kind_priority(edge.kind), edge.canonical_key()));
        edges.truncate(config.max_edges);
        edges.sort_by_key(WorldGraphEdge::canonical_key);
    }

    let mut graph = SemanticWorldGraph {
        tick,
        state_hash: state_hash.to_hex(),
        nodes: scene.nodes,
        edges,
        total_nodes,
        total_edges,
        omitted_nodes: 0,
        omitted_edges: 0,
        estimated_tokens: 0,
    };

    prune_to_budget(&mut graph, config.max_tokens, focus);
    graph.omitted_nodes = graph.total_nodes.saturating_sub(graph.nodes.len());
    graph.omitted_edges = graph.total_edges.saturating_sub(graph.edges.len());
    refresh_estimate(&mut graph);
    graph
}
