//! Integration tests for deterministic 2D NavMesh construction, validation,
//! point location, A* corridor search, and Simple Stupid Funnel string-pulling.

use aetheria_gameplay::{
    GameplayError, GridCoord, NavGrid, NavMesh2D, NavMeshPath, NavPolygon, find_navmesh_path,
};
use aetheria_math::{Vec2, hypot_f64};

fn path_length_f64(pts: &[Vec2]) -> f64 {
    pts.windows(2)
        .map(|w| {
            hypot_f64(
                f64::from(w[1].x) - f64::from(w[0].x),
                f64::from(w[1].y) - f64::from(w[0].y),
            )
        })
        .sum()
}

#[test]
fn from_nav_grid_merges_rectangles_and_links_portals() {
    // Open 4x3 grid should merge into a single convex rectangle polygon.
    let open = NavGrid::new(4, 3, 16.0);
    let open_mesh = NavMesh2D::from_nav_grid(&open);
    assert_eq!(open_mesh.polygons.len(), 1);
    assert_eq!(
        open_mesh.polygons[0].vertices,
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(64.0, 0.0),
            Vec2::new(64.0, 48.0),
            Vec2::new(0.0, 48.0),
        ]
    );
    assert!(open_mesh.polygons[0].neighbors.is_empty());

    // U-shaped 3x2 grid with center-top cell (1, 0) blocked:
    // (0,0)-(0,1) -> poly 0 [0,10]x[0,20]
    // (2,0)-(2,1) -> poly 1 [20,30]x[0,20]
    // (1,1)       -> poly 2 [10,20]x[10,20]
    let mut grid = NavGrid::new(3, 2, 10.0);
    grid.set_blocked(GridCoord::new(1, 0), true);
    let mesh = NavMesh2D::from_nav_grid(&grid);
    assert_eq!(mesh.polygons.len(), 3);
    assert_eq!(mesh.polygons[0].id, 0);
    assert_eq!(mesh.polygons[1].id, 1);
    assert_eq!(mesh.polygons[2].id, 2);

    // Poly 0 connects to Poly 2 along partial edge x=10, y in [10, 20].
    assert_eq!(mesh.polygons[0].neighbors.len(), 1);
    assert_eq!(mesh.polygons[0].neighbors[0].neighbor_id, 2);
    assert_eq!(mesh.polygons[0].neighbors[0].left, Vec2::new(10.0, 10.0));
    assert_eq!(mesh.polygons[0].neighbors[0].right, Vec2::new(10.0, 20.0));

    // Poly 2 connects to Poly 0 and Poly 1, sorted by neighbor_id.
    assert_eq!(mesh.polygons[2].neighbors.len(), 2);
    assert_eq!(mesh.polygons[2].neighbors[0].neighbor_id, 0);
    assert_eq!(mesh.polygons[2].neighbors[1].neighbor_id, 1);
    assert_eq!(mesh.polygons[2].neighbors[0].left, Vec2::new(10.0, 20.0));
    assert_eq!(mesh.polygons[2].neighbors[0].right, Vec2::new(10.0, 10.0));

    // All-blocked grid yields 0 polygons.
    let mut blocked = NavGrid::new(2, 2, 8.0);
    for y in 0..2 {
        for x in 0..2 {
            blocked.set_blocked(GridCoord::new(x, y), true);
        }
    }
    let empty_mesh = NavMesh2D::from_nav_grid(&blocked);
    assert!(empty_mesh.polygons.is_empty());
    assert_eq!(empty_mesh.locate_point(Vec2::new(4.0, 4.0)), None);
    assert_eq!(
        find_navmesh_path(&empty_mesh, Vec2::new(1.0, 1.0), Vec2::new(6.0, 6.0), 64),
        None
    );
}

#[test]
fn from_polygons_validates_convexity_and_rejects_invalid_inputs() {
    // Valid adjacent CCW polygons (triangle + quad sharing edge (10,0)-(10,10)).
    let valid = NavMesh2D::from_polygons(vec![
        vec![
            Vec2::new(0.0, 5.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
        ],
        vec![
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
        ],
    ])
    .expect("valid convex CCW polygons should succeed");
    assert_eq!(valid.polygons.len(), 2);
    assert_eq!(valid.polygons[0].neighbors.len(), 1);
    assert_eq!(valid.polygons[0].neighbors[0].neighbor_id, 1);

    // Reject < 3 vertices.
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![Vec2::ZERO, Vec2::new(1.0, 0.0)]]),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Reject non-finite vertex.
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![
            Vec2::ZERO,
            Vec2::new(f32::NAN, 0.0),
            Vec2::new(0.0, 1.0),
        ]]),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Reject collinear / zero-area polygon.
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(10.0, 0.0),
        ]]),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Reject clockwise polygon (negative signed area).
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 0.0),
        ]]),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Reject concave L-shaped polygon.
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 5.0),
            Vec2::new(5.0, 5.0),
            Vec2::new(5.0, 10.0),
            Vec2::new(0.0, 10.0),
        ]]),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Reject self-intersecting bow-tie quad.
    assert!(matches!(
        NavMesh2D::from_polygons(vec![vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 10.0),
        ]]),
        Err(GameplayError::InvalidConfig { .. })
    ));
}

#[test]
fn locate_point_handles_interior_boundaries_and_lowest_id_tie_break() {
    let mesh = NavMesh2D::from_polygons(vec![
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ],
        vec![
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(10.0, 10.0),
        ],
    ])
    .expect("valid mesh");

    assert_eq!(mesh.locate_point(Vec2::new(5.0, 5.0)), Some(0));
    assert_eq!(mesh.locate_point(Vec2::new(15.0, 5.0)), Some(1));
    // Shared edge breaks tie by lowest polygon id.
    assert_eq!(mesh.locate_point(Vec2::new(10.0, 5.0)), Some(0));
    assert_eq!(mesh.locate_point(Vec2::new(25.0, 5.0)), None);
    assert_eq!(mesh.locate_point(Vec2::new(f32::INFINITY, 5.0)), None);
}

#[test]
fn funnel_string_pulling_produces_taut_corner_path_shorter_than_centroids() {
    // 3x3 grid with an L-shaped barrier forcing a tight bend around (20, 10):
    // [ . . . ]   row 0: (0,0)-(30,10)
    // [ X X . ]   row 1: (20,10)-(30,20)
    // [ . . . ]   row 2: (0,20)-(30,30)
    let mut grid = NavGrid::new(3, 3, 10.0);
    grid.set_blocked(GridCoord::new(0, 1), true);
    grid.set_blocked(GridCoord::new(1, 1), true);
    let mesh = NavMesh2D::from_nav_grid(&grid);

    let start = Vec2::new(2.0, 8.0);
    let goal = Vec2::new(2.0, 22.0);
    let path = find_navmesh_path(&mesh, start, goal, 128).expect("path exists around U-bend");

    assert_eq!(path.waypoints.first().copied(), Some(start));
    assert_eq!(path.waypoints.last().copied(), Some(goal));
    // Must hug both inner corners (20, 10) and (20, 20) tightly!
    assert_eq!(
        path.waypoints,
        vec![
            Vec2::new(2.0, 8.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(20.0, 20.0),
            Vec2::new(2.0, 22.0),
        ]
    );

    // Compare against raw centroid polyline length.
    let mut centroid_pts = vec![start];
    for &poly_id in &path.polygon_ids {
        let poly = &mesh.polygons[poly_id as usize];
        let n = poly.vertices.len() as f32;
        let cx = poly.vertices.iter().map(|v| v.x).sum::<f32>() / n;
        let cy = poly.vertices.iter().map(|v| v.y).sum::<f32>() / n;
        centroid_pts.push(Vec2::new(cx, cy));
    }
    centroid_pts.push(goal);
    let centroid_cost = path_length_f64(&centroid_pts);
    assert!(
        path.total_cost < centroid_cost - 1.0,
        "funnel cost {} should be strictly shorter than centroid cost {}",
        path.total_cost,
        centroid_cost
    );
}

#[test]
fn funnel_handles_s_bend_left_and_right_turns() {
    // 4x4 grid with two staggered walls forming an S-corridor:
    // row 0: . . X .
    // row 1: . . X .
    // row 2: . X . .
    // row 3: . X . .
    //Wait: ensure connected through middle? Let's make an explicit S-bend:
    // row 0: [ . . . . ]
    // row 1: [ X X X . ]  -> turn around (30, 10)-(30, 20)
    // row 2: [ . . . . ]
    // row 3: [ . X X X ]  -> turn around (10, 30)-(10, 40)
    // row 4: [ . . . . ]
    let mut grid = NavGrid::new(4, 5, 10.0);
    for x in 0..3 {
        grid.set_blocked(GridCoord::new(x, 1), true);
    }
    for x in 1..4 {
        grid.set_blocked(GridCoord::new(x, 3), true);
    }
    let mesh = NavMesh2D::from_nav_grid(&grid);

    let start = Vec2::new(2.0, 2.0);
    let goal = Vec2::new(38.0, 48.0);
    let path = find_navmesh_path(&mesh, start, goal, 256).expect("S-bend path exists");

    assert_eq!(path.waypoints.first().copied(), Some(start));
    assert_eq!(path.waypoints.last().copied(), Some(goal));
    assert_eq!(
        path.waypoints,
        vec![
            Vec2::new(2.0, 2.0),
            Vec2::new(30.0, 10.0),
            Vec2::new(30.0, 20.0),
            Vec2::new(10.0, 30.0),
            Vec2::new(10.0, 40.0),
            Vec2::new(38.0, 48.0),
        ]
    );
}

#[test]
fn unreachable_goal_and_expansion_limit_return_none() {
    let mut grid = NavGrid::new(4, 3, 10.0);
    for y in 0..3 {
        grid.set_blocked(GridCoord::new(2, y), true);
    }
    let mesh = NavMesh2D::from_nav_grid(&grid);

    // Goal is separated by a full vertical wall.
    assert_eq!(
        find_navmesh_path(&mesh, Vec2::new(5.0, 15.0), Vec2::new(35.0, 15.0), 128),
        None
    );

    // Goal outside mesh bounds returns None.
    assert_eq!(
        find_navmesh_path(&mesh, Vec2::new(5.0, 15.0), Vec2::new(100.0, 15.0), 128),
        None
    );

    // Same-polygon query succeeds even with tight budget.
    let same = find_navmesh_path(&mesh, Vec2::new(2.0, 2.0), Vec2::new(15.0, 25.0), 1)
        .expect("same-polygon straight path");
    assert_eq!(
        same.waypoints,
        vec![Vec2::new(2.0, 2.0), Vec2::new(15.0, 25.0)]
    );

    // Multi-polygon query fails when max_expansions == 0.
    let mut open_split = NavGrid::new(3, 2, 10.0);
    open_split.set_blocked(GridCoord::new(1, 0), true);
    let split_mesh = NavMesh2D::from_nav_grid(&open_split);
    assert_eq!(
        find_navmesh_path(&split_mesh, Vec2::new(5.0, 5.0), Vec2::new(25.0, 5.0), 0),
        None
    );
}

#[test]
fn navmesh_pathfinding_is_byte_identical_and_schema_valid() {
    let mut grid = NavGrid::new(6, 5, 16.0);
    grid.set_blocked(GridCoord::new(2, 0), true);
    grid.set_blocked(GridCoord::new(2, 1), true);
    grid.set_blocked(GridCoord::new(2, 2), true);
    grid.set_blocked(GridCoord::new(4, 2), true);
    grid.set_blocked(GridCoord::new(4, 3), true);
    grid.set_blocked(GridCoord::new(4, 4), true);

    let mesh_a = NavMesh2D::from_nav_grid(&grid);
    let mesh_b = NavMesh2D::from_nav_grid(&grid);
    assert_eq!(
        postcard::to_allocvec(&mesh_a).expect("encode mesh_a"),
        postcard::to_allocvec(&mesh_b).expect("encode mesh_b")
    );

    let p1 = find_navmesh_path(&mesh_a, Vec2::new(8.0, 8.0), Vec2::new(88.0, 72.0), 512)
        .expect("path exists");
    let p2 = find_navmesh_path(&mesh_b, Vec2::new(8.0, 8.0), Vec2::new(88.0, 72.0), 512)
        .expect("path exists");

    assert_eq!(p1, p2);
    assert_eq!(
        postcard::to_allocvec(&p1).expect("encode path 1"),
        postcard::to_allocvec(&p2).expect("encode path 2")
    );
    assert_eq!(
        serde_json::to_string(&p1).expect("json 1"),
        serde_json::to_string(&p2).expect("json 2")
    );

    let mesh_schema = schemars::schema_for!(NavMesh2D);
    let poly_schema = schemars::schema_for!(NavPolygon);
    let path_schema = schemars::schema_for!(NavMeshPath);
    assert!(
        serde_json::to_string(&mesh_schema)
            .unwrap()
            .contains("polygons")
    );
    assert!(
        serde_json::to_string(&poly_schema)
            .unwrap()
            .contains("neighbors")
    );
    assert!(
        serde_json::to_string(&path_schema)
            .unwrap()
            .contains("waypoints")
    );
}
