//! Integration tests for deterministic 2D crowd steering / ORCA local avoidance
//! (`CrowdAgent2D`, `RvoSolver2D`, `step_crowd_avoidance`) with `NavMesh2D`.

use aetheria_gameplay::{
    CrowdAgent2D, CrowdStepReport, GameplayError, GridCoord, NavGrid, NavMesh2D, RvoSolver2D,
    find_navmesh_path, step_crowd_avoidance,
};
use aetheria_math::Vec2;

fn open_mesh(width: u32, height: u32, cell: f32) -> NavMesh2D {
    NavMesh2D::from_nav_grid(&NavGrid::new(width, height, cell))
}

fn walled_mesh() -> NavMesh2D {
    // 12x14 grid with a vertical wall at x = 5 spanning y in [0, 10); agents
    // must detour through the open gap at y in [10, 14].
    let mut grid = NavGrid::new(12, 14, 1.0);
    for y in 0..10 {
        grid.set_blocked(GridCoord::new(5, y), true);
    }
    NavMesh2D::from_nav_grid(&grid)
}

fn assert_bits_equal(a: &[CrowdAgent2D], b: &[CrowdAgent2D]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.id, y.id);
        assert_eq!(x.position.x.to_bits(), y.position.x.to_bits());
        assert_eq!(x.position.y.to_bits(), y.position.y.to_bits());
        assert_eq!(x.velocity.x.to_bits(), y.velocity.x.to_bits());
        assert_eq!(x.velocity.y.to_bits(), y.velocity.y.to_bits());
    }
}

fn min_pair_separation(agents: &[CrowdAgent2D]) -> f32 {
    let mut min_sep = f32::INFINITY;
    for i in 0..agents.len() {
        for j in (i + 1)..agents.len() {
            min_sep = min_sep.min(agents[i].position.distance(agents[j].position));
        }
    }
    min_sep
}

#[test]
fn two_agents_swap_positions_deterministically_without_overlap() {
    let mesh = open_mesh(12, 10, 1.0);
    let solver = RvoSolver2D {
        neighbor_distance: 8.0,
        ..RvoSolver2D::default()
    };
    let dt = 1.0 / 60.0;
    let make_agents = || {
        vec![
            CrowdAgent2D::new(0, Vec2::new(2.0, 5.0), Vec2::new(10.0, 5.0), 2.5, 0.45).unwrap(),
            CrowdAgent2D::new(1, Vec2::new(10.0, 5.0), Vec2::new(2.0, 5.0), 2.5, 0.45).unwrap(),
        ]
    };
    let mut run_a = make_agents();
    let mut run_b = make_agents();
    let mut min_sep = f32::INFINITY;
    let mut reached_step = None;

    for step in 0..2000 {
        let report_a = step_crowd_avoidance(&mesh, &mut run_a, dt, &solver).unwrap();
        let report_b = step_crowd_avoidance(&mesh, &mut run_b, dt, &solver).unwrap();
        assert_eq!(report_a, report_b);
        assert_bits_equal(&run_a, &run_b);
        for agent in &run_a {
            assert!(mesh.locate_point(agent.position).is_some());
            assert!(agent.velocity.length() <= agent.max_speed + 1e-4);
        }
        min_sep = min_sep.min(run_a[0].position.distance(run_a[1].position));
        if run_a
            .iter()
            .all(|agent| agent.position.distance(agent.goal) <= 0.2)
        {
            reached_step = Some(step);
            break;
        }
    }

    assert!(
        reached_step.is_some(),
        "agents should swap goals, ended at {:?}",
        run_a.iter().map(|a| a.position).collect::<Vec<_>>()
    );
    assert!(
        min_sep >= 0.88,
        "agents overlapped during swap: min separation {min_sep}"
    );
    assert_bits_equal(&run_a, &run_b);
}

#[test]
fn agents_follow_navmesh_path_around_blocked_wall() {
    let mesh = walled_mesh();
    let solver = RvoSolver2D {
        neighbor_distance: 8.0,
        ..RvoSolver2D::default()
    };
    let straight = find_navmesh_path(&mesh, Vec2::new(2.0, 2.0), Vec2::new(10.0, 2.0), 4096)
        .expect("path around wall exists");
    assert!(
        straight.total_cost > 8.0 + 4.0,
        "path should detour around wall, cost {}",
        straight.total_cost
    );

    let mut agents = vec![
        CrowdAgent2D::new(0, Vec2::new(2.0, 2.0), Vec2::new(10.0, 2.0), 2.5, 0.35).unwrap(),
        CrowdAgent2D::new(1, Vec2::new(2.0, 4.0), Vec2::new(10.0, 4.0), 2.5, 0.35).unwrap(),
    ];
    let dt = 1.0 / 60.0;
    let mut saw_path_recomputed = false;
    let mut reached_step = None;

    for step in 0..4000 {
        let report = step_crowd_avoidance(&mesh, &mut agents, dt, &solver).unwrap();
        assert_eq!(report.agent_count, 2);
        if report.path_recomputed > 0 {
            saw_path_recomputed = true;
        }
        for agent in &agents {
            assert!(mesh.locate_point(agent.position).is_some());
            assert!(agent.velocity.length() <= agent.max_speed + 1e-4);
        }
        if agents
            .iter()
            .all(|agent| agent.position.distance(agent.goal) <= 0.25)
        {
            reached_step = Some(step);
            break;
        }
    }

    assert!(saw_path_recomputed, "navmesh paths should be recomputed");
    assert!(
        reached_step.is_some(),
        "agents should detour around wall, ended at {:?}",
        agents.iter().map(|a| a.position).collect::<Vec<_>>()
    );
}

#[test]
fn agents_stay_on_navmesh_and_respect_speed_and_velocity_clamps() {
    let mesh = walled_mesh();
    let solver = RvoSolver2D {
        neighbor_distance: 10.0,
        ..RvoSolver2D::default()
    };
    // Fast agent with large dt stresses navmesh clipping near concave corners.
    let mut agents =
        vec![CrowdAgent2D::new(0, Vec2::new(4.5, 1.0), Vec2::new(6.5, 1.0), 20.0, 0.3).unwrap()];
    let dt = 0.1;
    let max_step = agents[0].max_speed * dt;
    for _ in 0..1000 {
        let old = agents[0].position;
        let report = step_crowd_avoidance(&mesh, &mut agents, dt, &solver).unwrap();
        let agent = &agents[0];
        assert!(mesh.locate_point(agent.position).is_some());
        assert!(agent.position.is_finite());
        assert!(agent.velocity.length() <= agent.max_speed + 1e-4);
        assert!(report.moved + report.stuck == 1);
        assert!(report.blocked <= 1);
        assert!(agent.position.distance(old) <= max_step + 1e-4);
    }
    // Wall detour with high speed and large steps must never leave walkable area.
    for agent in &agents {
        assert!(mesh.locate_point(agent.position).is_some());
    }

    // Preferred velocity far above max_speed is clamped by the solver.
    let single =
        vec![CrowdAgent2D::new(7, Vec2::new(1.0, 1.0), Vec2::new(9.0, 9.0), 3.0, 0.4).unwrap()];
    let clamped = solver.solve_with_desired(&single, &[Vec2::new(100.0, -50.0)]);
    assert_eq!(clamped.len(), 1);
    assert!(clamped[0].length() <= 3.0 + 1e-5);
    assert!(clamped[0].length() > 2.99);

    // Goal off the navmesh: desired velocity collapses to zero and agent stays put.
    let off_mesh_mesh = open_mesh(10, 10, 1.0);
    let mut off_goal =
        vec![CrowdAgent2D::new(1, Vec2::new(5.0, 5.0), Vec2::new(-4.0, 5.0), 2.0, 0.4).unwrap()];
    let report = step_crowd_avoidance(&off_mesh_mesh, &mut off_goal, 1.0 / 60.0, &solver).unwrap();
    assert_eq!(report.moved, 0);
    assert_eq!(report.stuck, 1);
    assert_eq!(report.path_recomputed, 0);
    assert_eq!(off_goal[0].position, Vec2::new(5.0, 5.0));
    assert_eq!(off_goal[0].velocity, Vec2::ZERO);
    assert!(off_mesh_mesh.locate_point(off_goal[0].position).is_some());
}

#[test]
fn invalid_inputs_are_rejected_and_empty_crowd_is_noop() {
    let mesh = open_mesh(10, 10, 1.0);
    let solver = RvoSolver2D::default();
    let mut ok_agents =
        vec![CrowdAgent2D::new(0, Vec2::new(2.0, 2.0), Vec2::new(8.0, 8.0), 2.0, 0.4).unwrap()];

    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut ok_agents, 0.0, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));
    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut ok_agents, -0.1, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));
    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut ok_agents, f32::NAN, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));
    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut ok_agents, f32::INFINITY, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));

    let bad_solvers = [
        RvoSolver2D {
            time_horizon: f32::NAN,
            ..RvoSolver2D::default()
        },
        RvoSolver2D {
            time_horizon: 0.0,
            ..RvoSolver2D::default()
        },
        RvoSolver2D {
            neighbor_distance: f32::INFINITY,
            ..RvoSolver2D::default()
        },
        RvoSolver2D {
            max_neighbors: 0,
            ..RvoSolver2D::default()
        },
        RvoSolver2D {
            safety_margin: -0.1,
            ..RvoSolver2D::default()
        },
        RvoSolver2D {
            separation_weight: f32::NAN,
            ..RvoSolver2D::default()
        },
    ];
    for bad in &bad_solvers {
        assert!(bad.validate().is_err());
        assert!(matches!(
            step_crowd_avoidance(&mesh, &mut ok_agents, 1.0 / 60.0, bad),
            Err(GameplayError::InvalidConfig { .. })
        ));
    }
    assert!(RvoSolver2D::default().validate().is_ok());

    // Constructor validation.
    assert!(CrowdAgent2D::new(0, Vec2::new(f32::NAN, 1.0), Vec2::ZERO, 1.0, 0.5).is_err());
    assert!(CrowdAgent2D::new(0, Vec2::ZERO, Vec2::new(f32::INFINITY, 0.0), 1.0, 0.5).is_err());
    assert!(CrowdAgent2D::new(0, Vec2::ZERO, Vec2::new(1.0, 1.0), 0.0, 0.5).is_err());
    assert!(CrowdAgent2D::new(0, Vec2::ZERO, Vec2::new(1.0, 1.0), 1.0, -0.5).is_err());
    assert!(CrowdAgent2D::new(0, Vec2::ZERO, Vec2::new(1.0, 1.0), 1.0, f32::NAN).is_err());

    // Duplicate ids are rejected.
    let mut dup = vec![
        CrowdAgent2D::new(3, Vec2::new(2.0, 2.0), Vec2::new(8.0, 8.0), 2.0, 0.4).unwrap(),
        CrowdAgent2D::new(3, Vec2::new(4.0, 4.0), Vec2::new(8.0, 2.0), 2.0, 0.4).unwrap(),
    ];
    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut dup, 1.0 / 60.0, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Mutated non-finite agent rejected at step time.
    let mut bad_agent = ok_agents.clone();
    bad_agent[0].velocity = Vec2::new(f32::NAN, 0.0);
    assert!(matches!(
        step_crowd_avoidance(&mesh, &mut bad_agent, 1.0 / 60.0, &solver),
        Err(GameplayError::InvalidConfig { .. })
    ));

    // Zero agents is a no-op.
    let mut empty: Vec<CrowdAgent2D> = Vec::new();
    let report = step_crowd_avoidance(&mesh, &mut empty, 1.0 / 60.0, &solver).unwrap();
    assert_eq!(report, CrowdStepReport::default());
    assert_eq!(report.agent_count, 0);
    assert!(solver.solve_velocities(&empty).is_empty());
}

#[test]
fn single_agent_heads_straight_to_goal_and_reaches_it() {
    let mesh = open_mesh(12, 10, 1.0);
    let solver = RvoSolver2D::default();
    let mut agents =
        vec![CrowdAgent2D::new(42, Vec2::new(2.0, 5.0), Vec2::new(10.0, 5.0), 3.0, 0.4).unwrap()];
    let dt = 1.0 / 60.0;
    let report = step_crowd_avoidance(&mesh, &mut agents, dt, &solver).unwrap();
    assert_eq!(report.moved, 1);
    assert_eq!(report.path_recomputed, 1);
    let agent = &agents[0];
    assert!(agent.velocity.x > 0.0);
    assert!(agent.velocity.y.abs() <= 1e-6);
    assert!(agent.position.y == 5.0);
    assert!(agent.velocity.length() <= agent.max_speed + 1e-4);

    let mut reached = false;
    for _ in 0..600 {
        step_crowd_avoidance(&mesh, &mut agents, dt, &solver).unwrap();
        if agents[0].position.distance(agents[0].goal) <= 0.05 {
            reached = true;
            break;
        }
    }
    assert!(reached, "single agent should reach goal");
    let final_report = step_crowd_avoidance(&mesh, &mut agents, dt, &solver).unwrap();
    assert_eq!(final_report.arrived, 1);
    assert_eq!(final_report.moved, 0);
}

#[test]
fn head_on_crowd_stays_deterministic_and_separated() {
    let mesh = open_mesh(12, 10, 1.0);
    let solver = RvoSolver2D {
        neighbor_distance: 8.0,
        time_horizon: 2.0,
        safety_margin: 0.08,
        max_neighbors: 8,
        ..RvoSolver2D::default()
    };
    let dt = 1.0 / 60.0;
    let make_agents = || {
        let mut a =
            CrowdAgent2D::new(0, Vec2::new(2.0, 4.5), Vec2::new(10.0, 4.5), 2.0, 0.35).unwrap();
        a.priority = 1;
        let mut d =
            CrowdAgent2D::new(3, Vec2::new(10.0, 5.5), Vec2::new(2.0, 5.5), 2.0, 0.35).unwrap();
        d.max_neighbors = 4;
        vec![
            a,
            CrowdAgent2D::new(1, Vec2::new(2.0, 5.5), Vec2::new(10.0, 5.5), 2.0, 0.35).unwrap(),
            CrowdAgent2D::new(2, Vec2::new(10.0, 4.5), Vec2::new(2.0, 4.5), 2.0, 0.35).unwrap(),
            d,
        ]
    };
    let mut run_a = make_agents();
    let mut run_b = make_agents();
    let mut min_sep = f32::INFINITY;
    let mut reached_step = None;

    for step in 0..4000 {
        let report_a = step_crowd_avoidance(&mesh, &mut run_a, dt, &solver).unwrap();
        let report_b = step_crowd_avoidance(&mesh, &mut run_b, dt, &solver).unwrap();
        assert_eq!(report_a, report_b);
        assert_bits_equal(&run_a, &run_b);
        for agent in &run_a {
            assert!(mesh.locate_point(agent.position).is_some());
            assert!(agent.position.is_finite());
            assert!(agent.velocity.is_finite());
            assert!(agent.velocity.length() <= agent.max_speed + 1e-4);
        }
        min_sep = min_sep.min(min_pair_separation(&run_a));
        if run_a
            .iter()
            .all(|agent| agent.position.distance(agent.goal) <= 0.3)
        {
            reached_step = Some(step);
            break;
        }
    }

    assert!(
        reached_step.is_some(),
        "head-on crowd should reach goals, ended at {:?}",
        run_a.iter().map(|a| a.position).collect::<Vec<_>>()
    );
    assert!(
        min_sep >= 0.65,
        "crowd overlapped: min separation {min_sep} (radius sum 0.7)"
    );
    assert_bits_equal(&run_a, &run_b);

    // Coincident agents resolve deterministically without NaNs.
    let mut coincident = vec![
        CrowdAgent2D::new(10, Vec2::new(5.0, 5.0), Vec2::new(8.0, 5.0), 2.0, 0.4).unwrap(),
        CrowdAgent2D::new(11, Vec2::new(5.0, 5.0), Vec2::new(2.0, 5.0), 2.0, 0.4).unwrap(),
    ];
    for _ in 0..120 {
        step_crowd_avoidance(&mesh, &mut coincident, dt, &solver).unwrap();
        assert!(coincident.iter().all(|a| a.position.is_finite()));
        assert!(coincident.iter().all(|a| a.velocity.is_finite()));
    }
    assert!(coincident[0].position.distance(coincident[1].position) > 0.5);
}

#[test]
fn crowd_types_and_report_round_trip_json() {
    let mut agent =
        CrowdAgent2D::new(5, Vec2::new(1.5, 2.25), Vec2::new(7.0, 8.0), 3.0, 0.4).unwrap();
    agent.priority = 2;
    agent.max_neighbors = 4;
    let json = serde_json::to_string(&agent).expect("serialize agent");
    let decoded: CrowdAgent2D = serde_json::from_str(&json).expect("deserialize agent");
    assert_eq!(agent, decoded);

    let mut mesh_agents = vec![agent];
    let mesh = open_mesh(10, 10, 1.0);
    let report = step_crowd_avoidance(&mesh, &mut mesh_agents, 1.0 / 60.0, &RvoSolver2D::default())
        .expect("step");
    let report_json = serde_json::to_string(&report).expect("serialize report");
    let decoded_report: CrowdStepReport =
        serde_json::from_str(&report_json).expect("deserialize report");
    assert_eq!(report, decoded_report);

    let schema = schemars::schema_for!(CrowdAgent2D);
    assert!(serde_json::to_value(schema).is_ok());
}
