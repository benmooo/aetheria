//! Integration tests for deterministic semantic world graph perception.

use aetheria_ecs::{Component, EntityId, SceneHierarchy, World};
use aetheria_math::{StateHash, Tick};
use aetheria_perception::{
    SemanticWorldGraph, SemanticWorldGraphConfig, WorldGraphEdge, WorldGraphEdgeKind,
    build_semantic_world_graph,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Transform2d {
    x: f32,
    y: f32,
    rot: f32,
}
impl Component for Transform2d {
    const NAME: &'static str = "core.transform2d";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Tags(Vec<String>);
impl Component for Tags {
    const NAME: &'static str = "core.tags";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct PrefabRef {
    prefab_id: String,
}
impl Component for PrefabRef {
    const NAME: &'static str = "core.prefab_ref";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Collider2d {
    shape: String,
    radius: f32,
    half_width: f32,
    half_height: f32,
    layer: String,
    is_sensor: bool,
}
impl Component for Collider2d {
    const NAME: &'static str = "core.collider2d";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct RoomBounds {
    room_id: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl Component for RoomBounds {
    const NAME: &'static str = "world.room_bounds";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Door {
    door_id: String,
}
impl Component for Door {
    const NAME: &'static str = "world.door";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct KeyItem {
    key_id: String,
}
impl Component for KeyItem {
    const NAME: &'static str = "world.key_item";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Projectile {
    damage_bp: i64,
}
impl Component for Projectile {
    const NAME: &'static str = "combat.projectile";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct AiBrain {
    state: String,
}
impl Component for AiBrain {
    const NAME: &'static str = "ai.brain";
}

fn new_world() -> World {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Tags>();
    world.register::<PrefabRef>();
    world.register::<Collider2d>();
    world.register::<RoomBounds>();
    world.register::<Door>();
    world.register::<KeyItem>();
    world.register::<Projectile>();
    world.register::<AiBrain>();
    world
}

fn spawn_node(world: &mut World, x: f32, y: f32, tags: &[&str]) -> EntityId {
    let id = world.spawn().expect("spawn");
    world
        .insert(id, Transform2d { x, y, rot: 0.0 })
        .expect("insert transform");
    if !tags.is_empty() {
        world
            .insert(id, Tags(tags.iter().map(|s| (*s).to_string()).collect()))
            .expect("insert tags");
    }
    id
}

fn insert_circle(world: &mut World, id: EntityId, radius: f32, layer: &str) {
    world
        .insert(
            id,
            Collider2d {
                shape: "circle".to_string(),
                radius,
                half_width: 0.0,
                half_height: 0.0,
                layer: layer.to_string(),
                is_sensor: false,
            },
        )
        .expect("insert circle collider");
}

fn insert_cuboid(world: &mut World, id: EntityId, half_width: f32, half_height: f32, layer: &str) {
    world
        .insert(
            id,
            Collider2d {
                shape: "cuboid".to_string(),
                radius: 0.0,
                half_width,
                half_height,
                layer: layer.to_string(),
                is_sensor: false,
            },
        )
        .expect("insert cuboid collider");
}

fn insert_prefab(world: &mut World, id: EntityId, prefab_id: &str) {
    world
        .insert(
            id,
            PrefabRef {
                prefab_id: prefab_id.to_string(),
            },
        )
        .expect("insert prefab ref");
}

fn insert_room(world: &mut World, room_id: &str, x: f32, y: f32, w: f32, h: f32) -> EntityId {
    let id = world.spawn().expect("spawn room");
    world
        .insert(
            id,
            RoomBounds {
                room_id: room_id.to_string(),
                x,
                y,
                w,
                h,
            },
        )
        .expect("insert room bounds");
    id
}

struct Fixture {
    world: World,
    room: EntityId,
    player: EntityId,
    enemy: EntityId,
    key: EntityId,
    wall: EntityId,
    blocked_target: EntityId,
    visible_target: EntityId,
}

fn fixture() -> Fixture {
    let mut world = new_world();

    // Room entity e0 with no transform: falls back to room center (0, 0).
    let room = insert_room(&mut world, "room_main", -50.0, -50.0, 100.0, 100.0);

    // Player e1.
    let player = spawn_node(&mut world, 0.0, 0.0, &["player"]);
    insert_circle(&mut world, player, 6.0, "player");

    // Enemy e2.
    let enemy = spawn_node(&mut world, 20.0, 0.0, &["enemy"]);
    insert_circle(&mut world, enemy, 6.0, "enemy");

    // Key e3 (within room and reachable).
    let key = spawn_node(&mut world, 10.0, 10.0, &["key"]);
    world
        .insert(
            key,
            KeyItem {
                key_id: "key_a".to_string(),
            },
        )
        .expect("insert key");

    // Solid wall e4 between player and blocked_target.
    let wall = spawn_node(&mut world, 40.0, 0.0, &["wall_solid"]);
    insert_cuboid(&mut world, wall, 4.0, 16.0, "world");

    // Blocked target e5 beyond the wall (outside the room).
    let blocked_target = spawn_node(&mut world, 80.0, 0.0, &["prop"]);
    insert_prefab(&mut world, blocked_target, "crate_wood");

    // Visible target e6 west of player, inside the room.
    let visible_target = spawn_node(&mut world, -30.0, 0.0, &["prop"]);
    insert_prefab(&mut world, visible_target, "barrel");

    Fixture {
        world,
        room,
        player,
        enemy,
        key,
        wall,
        blocked_target,
        visible_target,
    }
}

fn generous_config() -> SemanticWorldGraphConfig {
    SemanticWorldGraphConfig {
        max_tokens: 100_000,
        proximity_radius: 64.0,
        los_radius: 192.0,
        max_proximity_neighbors: 4,
        max_edges: 512,
        reachability_cell_size: 8.0,
        max_reachability_cells: 4096,
    }
}

fn build(
    world: &World,
    hierarchy: Option<&SceneHierarchy>,
    config: &SemanticWorldGraphConfig,
) -> SemanticWorldGraph {
    build_semantic_world_graph(
        world,
        Tick::new(7),
        StateHash::from_bytes([0xAB; 32]),
        hierarchy,
        config,
    )
}

fn has_edge(
    graph: &SemanticWorldGraph,
    from: EntityId,
    to: EntityId,
    kind: WorldGraphEdgeKind,
) -> bool {
    graph
        .edges
        .iter()
        .any(|e| e.from == from && e.to == to && e.kind == kind)
}

fn assert_canonical(graph: &SemanticWorldGraph) {
    assert!(graph.nodes.windows(2).all(|w| w[0].entity < w[1].entity));
    assert!(
        graph
            .edges
            .windows(2)
            .all(|w| w[0].canonical_key() < w[1].canonical_key())
    );
    for node in &graph.nodes {
        let mut sorted = node.tags.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(node.tags, sorted);
    }
}

#[test]
fn all_five_edge_kinds_generated_and_los_blocked() {
    let fx = fixture();
    let mut hierarchy = SceneHierarchy::new();
    hierarchy.attach(fx.key, fx.player).expect("attach key");

    let graph = build(&fx.world, Some(&hierarchy), &generous_config());
    assert_canonical(&graph);

    assert_eq!(graph.tick, Tick::new(7));
    assert_eq!(graph.state_hash, StateHash::from_bytes([0xAB; 32]).to_hex());
    assert_eq!(graph.total_nodes, 7);
    assert_eq!(graph.nodes.len(), 7);
    assert_eq!(graph.omitted_nodes, 0);
    assert_eq!(graph.omitted_edges, 0);
    assert_eq!(graph.edges.len(), graph.total_edges);

    // All five edge kinds are actually produced.
    for kind in [
        WorldGraphEdgeKind::Spatial,
        WorldGraphEdgeKind::Hierarchy,
        WorldGraphEdgeKind::LineOfSight,
        WorldGraphEdgeKind::Reachability,
        WorldGraphEdgeKind::Proximity,
    ] {
        assert!(
            graph.edges.iter().any(|e| e.kind == kind),
            "missing edge kind {kind:?}"
        );
    }

    // Spatial: room containment from room -> contained nodes, distance 0.
    assert!(has_edge(
        &graph,
        fx.room,
        fx.player,
        WorldGraphEdgeKind::Spatial
    ));
    assert!(has_edge(
        &graph,
        fx.room,
        fx.enemy,
        WorldGraphEdgeKind::Spatial
    ));
    assert!(!has_edge(
        &graph,
        fx.room,
        fx.blocked_target,
        WorldGraphEdgeKind::Spatial
    ));
    let room_edge = graph
        .edges
        .iter()
        .find(|e| e.from == fx.room && e.to == fx.player && e.kind == WorldGraphEdgeKind::Spatial)
        .expect("room containment edge");
    assert_eq!(room_edge.distance, 0.0);

    // Hierarchy: parent -> child, distance 0.
    assert!(has_edge(
        &graph,
        fx.player,
        fx.key,
        WorldGraphEdgeKind::Hierarchy
    ));
    let hier_edge = graph
        .edges
        .iter()
        .find(|e| e.kind == WorldGraphEdgeKind::Hierarchy)
        .expect("hierarchy edge");
    assert_eq!(hier_edge.distance, 0.0);

    // LineOfSight: visible targets present; wall blocks the far target.
    assert!(has_edge(
        &graph,
        fx.player,
        fx.enemy,
        WorldGraphEdgeKind::LineOfSight
    ));
    assert!(has_edge(
        &graph,
        fx.player,
        fx.visible_target,
        WorldGraphEdgeKind::LineOfSight
    ));
    assert!(has_edge(
        &graph,
        fx.player,
        fx.wall,
        WorldGraphEdgeKind::LineOfSight
    ));
    assert!(!has_edge(
        &graph,
        fx.player,
        fx.blocked_target,
        WorldGraphEdgeKind::LineOfSight
    ));

    // Reachability: open and around-wall targets reachable; blocked target not LOS-blocked
    // from reachability and takes a longer grid path.
    assert!(has_edge(
        &graph,
        fx.player,
        fx.enemy,
        WorldGraphEdgeKind::Reachability
    ));
    assert!(has_edge(
        &graph,
        fx.player,
        fx.visible_target,
        WorldGraphEdgeKind::Reachability
    ));
    let reach_blocked = graph
        .edges
        .iter()
        .find(|e| {
            e.from == fx.player
                && e.to == fx.blocked_target
                && e.kind == WorldGraphEdgeKind::Reachability
        })
        .expect("around-wall reachability edge");
    assert!(
        reach_blocked.distance > 80.0,
        "around-wall path should exceed straight-line distance, got {}",
        reach_blocked.distance
    );

    // Proximity: canonical from smaller to larger EntityId, within radius only.
    assert!(has_edge(
        &graph,
        fx.player,
        fx.enemy,
        WorldGraphEdgeKind::Proximity
    ));
    let prox = graph
        .edges
        .iter()
        .find(|e| {
            e.from == fx.player && e.to == fx.enemy && e.kind == WorldGraphEdgeKind::Proximity
        })
        .expect("proximity edge");
    assert!((prox.distance - 20.0).abs() < 1e-4);
    let wall_prox: Vec<&WorldGraphEdge> = graph
        .edges
        .iter()
        .filter(|e| {
            e.kind == WorldGraphEdgeKind::Proximity
                && ((e.from == fx.wall && e.to == fx.visible_target)
                    || (e.from == fx.visible_target && e.to == fx.wall))
        })
        .collect();
    assert!(
        wall_prox.is_empty(),
        "proximity outside radius must be absent"
    );

    // Focus defaults to the player.
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == WorldGraphEdgeKind::LineOfSight)
            .all(|e| e.from == fx.player)
    );
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == WorldGraphEdgeKind::Reachability)
            .all(|e| e.from == fx.player)
    );
}

#[test]
fn no_hierarchy_yields_no_hierarchy_edges_but_other_kinds() {
    let fx = fixture();
    let graph = build(&fx.world, None, &generous_config());
    assert_canonical(&graph);
    assert!(
        graph
            .edges
            .iter()
            .all(|e| e.kind != WorldGraphEdgeKind::Hierarchy)
    );
    for kind in [
        WorldGraphEdgeKind::Spatial,
        WorldGraphEdgeKind::LineOfSight,
        WorldGraphEdgeKind::Reachability,
        WorldGraphEdgeKind::Proximity,
    ] {
        assert!(graph.edges.iter().any(|e| e.kind == kind));
    }
}

#[test]
fn spatial_overlap_without_rooms_produces_spatial_edge() {
    let mut world = new_world();
    let player = spawn_node(&mut world, 0.0, 0.0, &["player"]);
    insert_circle(&mut world, player, 8.0, "player");
    let enemy = spawn_node(&mut world, 5.0, 0.0, &["enemy"]);
    insert_circle(&mut world, enemy, 8.0, "enemy");

    let graph = build(&world, None, &generous_config());
    assert_canonical(&graph);
    assert!(has_edge(&graph, player, enemy, WorldGraphEdgeKind::Spatial));
    let spatial = graph
        .edges
        .iter()
        .find(|e| e.kind == WorldGraphEdgeKind::Spatial)
        .expect("overlap spatial edge");
    assert_eq!(spatial.distance, 0.0);
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.nodes[0].role, "player");
    assert_eq!(graph.nodes[1].role, "enemy");
}

#[test]
fn node_roles_tags_prefab_and_sorting_are_deterministic() {
    let mut world = new_world();

    let room = insert_room(&mut world, "room_a", 10.0, 20.0, 100.0, 50.0);
    let player = spawn_node(
        &mut world,
        0.0,
        0.0,
        &["zeta", "player", "alpha", "alpha", "beta"],
    );
    let enemy = spawn_node(&mut world, 20.0, 0.0, &["enemy"]);
    let projectile = spawn_node(&mut world, 25.0, 0.0, &[]);
    world
        .insert(projectile, Projectile { damage_bp: 500 })
        .expect("projectile");
    let door = spawn_node(&mut world, 30.0, 0.0, &[]);
    world
        .insert(
            door,
            Door {
                door_id: "door_a".to_string(),
            },
        )
        .expect("door");
    let key = spawn_node(&mut world, 35.0, 0.0, &[]);
    world
        .insert(
            key,
            KeyItem {
                key_id: "key_a".to_string(),
            },
        )
        .expect("key");
    let pickup = spawn_node(&mut world, 40.0, 0.0, &["pickup"]);
    let wall = spawn_node(&mut world, 45.0, 0.0, &["wall"]);
    insert_cuboid(&mut world, wall, 4.0, 4.0, "world");
    let prop = spawn_node(&mut world, 50.0, 0.0, &["crate"]);
    insert_prefab(&mut world, prop, "crate_wood");
    insert_cuboid(&mut world, prop, 4.0, 4.0, "crate");
    let other = spawn_node(&mut world, 55.0, 0.0, &[]);

    let graph = build(&world, None, &generous_config());
    assert_canonical(&graph);
    assert_eq!(graph.nodes.len(), 10);

    let roles: Vec<&str> = graph.nodes.iter().map(|n| n.role.as_str()).collect();
    assert_eq!(
        roles,
        vec![
            "room",
            "player",
            "enemy",
            "projectile",
            "door",
            "key",
            "pickup",
            "wall",
            "prop",
            "other"
        ]
    );

    let player_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == player)
        .expect("player node");
    assert_eq!(player_node.tags, vec!["alpha", "beta", "player", "zeta"]);
    assert_eq!(player_node.label, player.short_label());
    assert_eq!(player_node.prefab, None);

    let enemy_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == enemy)
        .expect("enemy node");
    assert_eq!(enemy_node.role, "enemy");
    let pickup_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == pickup)
        .expect("pickup node");
    assert_eq!(pickup_node.role, "pickup");

    let prop_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == prop)
        .expect("prop node");
    assert_eq!(prop_node.prefab.as_deref(), Some("crate_wood"));
    assert_eq!(prop_node.tags, vec!["crate"]);

    let room_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == room)
        .expect("room node");
    assert_eq!(room_node.x, 60.0);
    assert_eq!(room_node.y, 45.0);

    let other_node = graph
        .nodes
        .iter()
        .find(|n| n.entity == other)
        .expect("other node");
    assert_eq!(other_node.role, "other");
    assert!(other_node.tags.is_empty());

    // Focus is the player even though the room has a lower EntityId.
    assert!(
        graph
            .edges
            .iter()
            .filter(|e| e.kind == WorldGraphEdgeKind::LineOfSight)
            .all(|e| e.from == player)
    );
}

#[test]
fn output_is_deterministic_across_repeated_builds() {
    let fx = fixture();
    let mut hierarchy = SceneHierarchy::new();
    hierarchy.attach(fx.key, fx.player).expect("attach");

    let config = generous_config();
    let a = build(&fx.world, Some(&hierarchy), &config);
    let b = build(&fx.world, Some(&hierarchy), &config);
    assert_eq!(a, b);
    assert_eq!(
        serde_json::to_string(&a).expect("json a"),
        serde_json::to_string(&b).expect("json b")
    );
}

#[test]
fn max_edges_cap_is_deterministic_and_prioritizes_structural_edges() {
    let fx = fixture();
    let mut hierarchy = SceneHierarchy::new();
    hierarchy.attach(fx.key, fx.player).expect("attach");

    let full = build(&fx.world, Some(&hierarchy), &generous_config());
    assert!(full.total_edges > 3);

    let capped_config = SemanticWorldGraphConfig {
        max_edges: 3,
        ..generous_config()
    };
    let capped_a = build(&fx.world, Some(&hierarchy), &capped_config);
    let capped_b = build(&fx.world, Some(&hierarchy), &capped_config);
    assert_eq!(capped_a, capped_b);
    assert_canonical(&capped_a);
    assert_eq!(capped_a.total_edges, full.total_edges);
    assert_eq!(capped_a.edges.len(), 3);
    assert_eq!(capped_a.omitted_edges, full.total_edges - 3);
    assert!(capped_a.edges.iter().all(|e| matches!(
        e.kind,
        WorldGraphEdgeKind::Hierarchy | WorldGraphEdgeKind::Spatial
    )));
    assert!(
        capped_a
            .edges
            .iter()
            .any(|e| e.kind == WorldGraphEdgeKind::Hierarchy)
    );

    let zero_config = SemanticWorldGraphConfig {
        max_edges: 0,
        ..generous_config()
    };
    let zero = build(&fx.world, Some(&hierarchy), &zero_config);
    assert!(zero.edges.is_empty());
    assert_eq!(zero.total_edges, full.total_edges);
    assert_eq!(zero.omitted_edges, full.total_edges);
    assert_eq!(zero.nodes.len(), 7);
}

#[test]
fn token_budget_prunes_edges_then_nodes_and_reports_omissions() {
    let fx = fixture();
    let mut hierarchy = SceneHierarchy::new();
    hierarchy.attach(fx.key, fx.player).expect("attach");

    let full = build(&fx.world, Some(&hierarchy), &generous_config());
    assert!(full.estimated_tokens > 120);

    let budget_config = SemanticWorldGraphConfig {
        max_tokens: 120,
        ..generous_config()
    };
    let pruned = build(&fx.world, Some(&hierarchy), &budget_config);
    assert_canonical(&pruned);
    assert_eq!(pruned.total_nodes, full.total_nodes);
    assert_eq!(pruned.total_edges, full.total_edges);
    assert!(pruned.estimated_tokens <= 120);
    assert!(pruned.estimated_tokens > 0);
    assert_eq!(
        pruned.omitted_nodes,
        pruned.total_nodes - pruned.nodes.len()
    );
    assert_eq!(
        pruned.omitted_edges,
        pruned.total_edges - pruned.edges.len()
    );
    assert!(pruned.omitted_edges > 0);
    assert!(pruned.edges.is_empty(), "edges must be pruned before nodes");
    assert!(pruned.omitted_nodes > 0);
    if !pruned.nodes.is_empty() {
        assert!(
            pruned.nodes.iter().any(|n| n.entity == fx.player),
            "focus player should be retained longest"
        );
    }
    let serialized = serde_json::to_string(&pruned).expect("serialize pruned");
    assert_eq!(pruned.estimated_tokens, serialized.len().div_ceil(4));

    let tiny_config = SemanticWorldGraphConfig {
        max_tokens: 1,
        ..generous_config()
    };
    let tiny = build(&fx.world, Some(&hierarchy), &tiny_config);
    assert!(tiny.edges.is_empty());
    assert!(tiny.nodes.is_empty());
    assert_eq!(tiny.omitted_nodes, tiny.total_nodes);
    assert_eq!(tiny.omitted_edges, tiny.total_edges);
    let serialized_tiny = serde_json::to_string(&tiny).expect("serialize tiny");
    assert_eq!(tiny.estimated_tokens, serialized_tiny.len().div_ceil(4));
}

#[test]
fn schema_and_serde_roundtrip_preserve_contract() {
    let default = SemanticWorldGraphConfig::default();
    assert_eq!(default.max_tokens, 600);
    assert_eq!(default.proximity_radius, 96.0);
    assert_eq!(default.los_radius, 192.0);
    assert_eq!(default.max_proximity_neighbors, 4);
    assert_eq!(default.max_edges, 512);
    assert_eq!(default.reachability_cell_size, 8.0);
    assert_eq!(default.max_reachability_cells, 4096);

    let fx = fixture();
    let graph = build(&fx.world, None, &generous_config());

    let json = serde_json::to_string(&graph).expect("serialize graph");
    let decoded: SemanticWorldGraph = serde_json::from_str(&json).expect("deserialize graph");
    assert_eq!(graph, decoded);

    let config_json = serde_json::to_string(&default).expect("serialize config");
    let decoded_config: SemanticWorldGraphConfig =
        serde_json::from_str(&config_json).expect("deserialize config");
    assert_eq!(default, decoded_config);

    // Snake-case enum encoding.
    let edge = WorldGraphEdge {
        from: fx.player,
        to: fx.enemy,
        kind: WorldGraphEdgeKind::LineOfSight,
        distance: -0.0,
    };
    let edge_json = serde_json::to_value(&edge).expect("edge json");
    assert_eq!(edge_json["kind"], "line_of_sight");
    assert_eq!(edge.canonical_key().3, 0u32);
    let negative_zero = WorldGraphEdge {
        distance: -0.0,
        ..edge.clone()
    };
    let positive_zero = WorldGraphEdge {
        distance: 0.0,
        ..edge
    };
    assert_eq!(negative_zero.canonical_key(), positive_zero.canonical_key());

    // JsonSchema derivation works for the public graph and config types.
    let graph_schema = schemars::schema_for!(SemanticWorldGraph);
    let graph_schema_json = serde_json::to_string(&graph_schema).expect("graph schema json");
    assert!(graph_schema_json.contains("total_edges"));
    assert!(graph_schema_json.contains("line_of_sight"));
    let config_schema = schemars::schema_for!(SemanticWorldGraphConfig);
    let config_schema_json = serde_json::to_string(&config_schema).expect("config schema json");
    assert!(config_schema_json.contains("max_reachability_cells"));
}
