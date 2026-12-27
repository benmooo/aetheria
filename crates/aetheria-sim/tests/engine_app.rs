use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aetheria_ecs::{Component, EntityId, GlobalTransform2D, LocalTransform2D, SystemStage, World};
use aetheria_math::{Tick, Vec2, canonicalize_f32};
use aetheria_physics::{
    BodyDesc, ColliderDesc, EntityKey, PhysicsBackend, Rapier2dBackend, SensorEvent, SensorVolume,
};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    EngineApp, EngineAppBuilder, EnginePlugin, InputFrame, PhaseContext, SimError, SimHooks,
    SimRunner, SimWorld, TRANSFORM_SCALE_BP, attach_hierarchy_child, register_hierarchy_components,
};
use aetheria_spec::{CompiledProject, compile_project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Transform2dTest {
    x: f32,
    y: f32,
    rot: f32,
}

impl Component for Transform2dTest {
    const NAME: &'static str = "core.transform2d";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
        self.rot = canonicalize_f32(self.rot);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Collider2dTest {
    layer: String,
}

impl Component for Collider2dTest {
    const NAME: &'static str = "core.collider2d";
}

fn minimal_project() -> CompiledProject {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"[project]
id = "engine-app-test"
name = "EngineApp Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"
[simulation]
tick_hz = 60
entity_cap = 1024
tick_budget_us = 2000
checkpoint_every = 10
max_retained_checkpoints = 16
[paths]
tables = "tables"
prefabs = "prefabs"
levels = "levels"
invariants = "invariants"
assets = "assets/manifest.toml"
scripts = "scripts"
replays = "replays"
[budgets]
max_texture_px = 1024
max_asset_memory_bytes = 16777216
max_collider_vertices = 16
max_rooms_per_floor = 8"#
            .to_string(),
    );
    files.insert(
        "levels/hub.toml".to_string(),
        r##"[level]
id = "hub"
tile_size = 16
theme = "slate"
encoding = "ascii"
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25
[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"X" = "door_exit"
layout = """
######
#P..X#
######
""""##
            .to_string(),
    );
    compile_project(&files, None).expect("minimal project compiles")
}

fn make_empty_sim() -> SimWorld {
    SimWorld::new(
        minimal_project(),
        World::with_config(1337, 60, 256),
        Rapier2dBackend::new(),
        ScriptRegistry::new(),
        10,
        16,
    )
}

#[test]
fn plugin_registration_and_topological_stage_ordering() {
    let trace: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));

    struct SimStepHook {
        trace: Rc<RefCell<Vec<&'static str>>>,
    }
    impl SimHooks for SimStepHook {
        fn on_gameplay_intent(&mut self, _ctx: &mut PhaseContext<'_>) {
            self.trace.borrow_mut().push("sim_step");
        }
    }

    struct CoreSystemsPlugin {
        trace: Rc<RefCell<Vec<&'static str>>>,
    }
    impl EnginePlugin for CoreSystemsPlugin {
        fn name(&self) -> &'static str {
            "core_systems"
        }

        fn build(&self, app: &mut EngineAppBuilder) -> Result<(), SimError> {
            let t1 = Rc::clone(&self.trace);
            app.add_system("z_pre", SystemStage::PreUpdate, &[], move |_| {
                t1.borrow_mut().push("z_pre");
            })?;
            let t2 = Rc::clone(&self.trace);
            app.add_system(
                "a_pre_after_z",
                SystemStage::PreUpdate,
                &["z_pre"],
                move |_| {
                    t2.borrow_mut().push("a_pre_after_z");
                },
            )?;
            let t3 = Rc::clone(&self.trace);
            app.add_system(
                "update_b",
                SystemStage::Update,
                &["a_pre_after_z"],
                move |_| {
                    t3.borrow_mut().push("update_b");
                },
            )?;
            let t4 = Rc::clone(&self.trace);
            app.add_system("update_a", SystemStage::Update, &[], move |_| {
                t4.borrow_mut().push("update_a");
            })?;
            Ok(())
        }
    }

    struct LateStagePlugin {
        trace: Rc<RefCell<Vec<&'static str>>>,
    }
    impl EnginePlugin for LateStagePlugin {
        fn name(&self) -> &'static str {
            "late_stages"
        }

        fn build(&self, app: &mut EngineAppBuilder) -> Result<(), SimError> {
            let t1 = Rc::clone(&self.trace);
            app.add_system(
                "phys_post",
                SystemStage::Physics,
                &["update_b"],
                move |_| {
                    t1.borrow_mut().push("phys_post");
                },
            )?;
            let t2 = Rc::clone(&self.trace);
            app.add_system("post_sync", SystemStage::PostUpdate, &[], move |_| {
                t2.borrow_mut().push("post_sync");
            })?;
            let t3 = Rc::clone(&self.trace);
            app.add_system("cleanup", SystemStage::Cleanup, &["post_sync"], move |_| {
                t3.borrow_mut().push("cleanup");
            })?;
            Ok(())
        }
    }

    let sim = make_empty_sim().with_hooks(Box::new(SimStepHook {
        trace: Rc::clone(&trace),
    }));

    let mut builder = EngineApp::builder();
    builder
        .add_plugin(&CoreSystemsPlugin {
            trace: Rc::clone(&trace),
        })
        .expect("core plugin builds")
        .add_plugin(&LateStagePlugin {
            trace: Rc::clone(&trace),
        })
        .expect("late plugin builds");

    let mut app = builder.build(sim).expect("valid DAG builds");
    assert_eq!(app.plugins(), &["core_systems", "late_stages"]);
    assert_eq!(app.schedule().len(), 7);

    let out = app.step(&[]).expect("step succeeds");
    assert_eq!(out.systems_executed, 7);
    assert_eq!(out.step.tick, Tick::new(1));
    assert_eq!(
        *trace.borrow(),
        vec![
            "z_pre",
            "a_pre_after_z",
            "update_a",
            "update_b",
            "sim_step",
            "phys_post",
            "post_sync",
            "cleanup",
        ]
    );
}

#[test]
fn builder_rejects_invalid_schedule_dag() {
    let mut missing_dep = EngineApp::builder();
    missing_dep
        .add_system("orphan", SystemStage::Update, &["nonexistent"], |_| {})
        .expect("insertion succeeds; validation runs on build");
    let err = missing_dep
        .build(make_empty_sim())
        .expect_err("missing dependency rejected at build");
    assert_eq!(err.code(), "ERR_ECS");

    let mut cycle = EngineApp::builder();
    cycle
        .add_system("a", SystemStage::Update, &["b"], |_| {})
        .unwrap()
        .add_system("b", SystemStage::Update, &["a"], |_| {})
        .unwrap();
    let err = cycle
        .build(make_empty_sim())
        .expect_err("cycle rejected at build");
    assert_eq!(err.code(), "ERR_ECS");
}

#[test]
fn scene_hierarchy_propagates_and_prunes_during_step() {
    let mut sim = make_empty_sim();
    register_hierarchy_components(sim.world_mut());

    let parent = sim.world_mut().spawn().unwrap();
    let child = sim.world_mut().spawn().unwrap();
    let grandchild = sim.world_mut().spawn().unwrap();

    sim.world_mut()
        .insert(
            parent,
            LocalTransform2D::new(
                10 * TRANSFORM_SCALE_BP,
                0,
                90_000,
                TRANSFORM_SCALE_BP,
                TRANSFORM_SCALE_BP,
            ),
        )
        .unwrap();

    let observed_post_child_pos: Rc<RefCell<Option<(i64, i64)>>> = Rc::new(RefCell::new(None));
    let obs_ref = Rc::clone(&observed_post_child_pos);

    let mut builder = EngineApp::builder();
    attach_hierarchy_child(
        builder.hierarchy_mut(),
        sim.world_mut(),
        child,
        parent,
        LocalTransform2D::from_position(2 * TRANSFORM_SCALE_BP, 0),
    )
    .unwrap();
    attach_hierarchy_child(
        builder.hierarchy_mut(),
        sim.world_mut(),
        grandchild,
        child,
        LocalTransform2D::from_position(3 * TRANSFORM_SCALE_BP, 0),
    )
    .unwrap();

    builder
        .with_hierarchy_propagation(false)
        .add_system("move_parent", SystemStage::Update, &[], move |world| {
            if let Some(local) = world.get_mut::<LocalTransform2D>(parent) {
                local.pos_x_bp += 5 * TRANSFORM_SCALE_BP;
            }
        })
        .unwrap()
        .add_system(
            "read_child_global",
            SystemStage::PostUpdate,
            &[],
            move |world| {
                *obs_ref.borrow_mut() = world
                    .get::<GlobalTransform2D>(child)
                    .map(|g| (g.world_x_bp, g.world_y_bp));
            },
        )
        .unwrap();

    let mut app = builder.build(sim).unwrap();
    assert!(!app.hierarchy_propagation_enabled());

    // Step 1 with hierarchy propagation disabled: GlobalTransform2D is not populated.
    app.step(&[]).unwrap();
    assert_eq!(*observed_post_child_pos.borrow(), None);
    assert!(
        app.sim()
            .world()
            .get::<GlobalTransform2D>(grandchild)
            .is_none()
    );

    // Re-enable propagation: parent moved by +5 on step 1 and +5 on step 2 => pos=(20, 0), rot=90deg.
    // Child at local (+2, 0) under 90deg rotation => world (20, +2).
    // Grandchild at local (+3, 0) under 90deg rotation => world (20, +5).
    app.set_hierarchy_propagation(true);
    app.step(&[]).unwrap();
    assert_eq!(
        *observed_post_child_pos.borrow(),
        Some((20 * TRANSFORM_SCALE_BP, 2 * TRANSFORM_SCALE_BP))
    );
    let gc_global = app
        .sim()
        .world()
        .get::<GlobalTransform2D>(grandchild)
        .copied()
        .expect("grandchild global transform propagated");
    assert_eq!(gc_global.world_x_bp, 20 * TRANSFORM_SCALE_BP);
    assert_eq!(gc_global.world_y_bp, 5 * TRANSFORM_SCALE_BP);
    assert_eq!(gc_global.world_rot_mdeg, 90_000);

    // Despawning grandchild causes step() to prune dead hierarchy links automatically.
    app.sim_mut().world_mut().despawn(grandchild).unwrap();
    app.step(&[]).unwrap();
    assert!(app.hierarchy().children(child).is_empty());
    assert_eq!(app.hierarchy().parent(grandchild), None);
}

#[test]
fn sensor_zone_publishes_enter_stay_exit_events_with_layer_filtering() {
    let mut sim = make_empty_sim();
    sim.world_mut().register::<Transform2dTest>();
    sim.world_mut().register::<Collider2dTest>();

    let player = sim.world_mut().spawn().unwrap();
    let ghost = sim.world_mut().spawn().unwrap();
    let prop = sim.world_mut().spawn().unwrap();

    sim.world_mut()
        .insert(
            player,
            Collider2dTest {
                layer: "player".to_string(),
            },
        )
        .unwrap();
    sim.world_mut()
        .insert(
            ghost,
            Collider2dTest {
                layer: "ghost".to_string(),
            },
        )
        .unwrap();
    sim.world_mut()
        .insert(
            prop,
            Transform2dTest {
                x: 50.0,
                y: 0.0,
                rot: 0.0,
            },
        )
        .unwrap();

    let player_key = EntityKey::from_parts(player.index, player.r#gen);
    let ghost_key = EntityKey::from_parts(ghost.index, ghost.r#gen);
    let prop_key = EntityKey::from_parts(prop.index, prop.r#gen);

    sim.physics_mut()
        .add_body(
            player_key,
            BodyDesc::kinematic().with_position(Vec2::new(0.0, 0.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();
    sim.physics_mut()
        .add_body(
            ghost_key,
            BodyDesc::kinematic().with_position(Vec2::new(0.0, 0.0)),
            ColliderDesc::circle(4.0),
        )
        .unwrap();

    let mut builder = EngineApp::builder();
    let player_bit = builder.layers_mut().define_layer("player").unwrap();
    let _ghost_bit = builder.layers_mut().define_layer("ghost").unwrap();
    let prop_bit = builder.layers_mut().define_layer("prop").unwrap();
    let player_mask = 1u32 << player_bit;
    let prop_mask = 1u32 << prop_bit;

    builder
        .set_entity_layer_mask(prop, prop_mask)
        .register_sensor(
            10,
            SensorVolume::aabb(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), player_mask),
        )
        .register_sensor(
            20,
            SensorVolume::circle(Vec2::new(50.0, 0.0), 8.0, player_mask | prop_mask),
        );

    let mut app = builder.build(sim).unwrap();

    let enter = |sensor, entity| SensorEvent::Enter { sensor, entity };
    let stay = |sensor, entity| SensorEvent::Stay { sensor, entity };
    let exit = |sensor, entity| SensorEvent::Exit { sensor, entity };

    // Tick 1: player enters sensor 10 (ghost filtered out by layer), prop enters sensor 20.
    let out1 = app.step(&[]).unwrap();
    assert_eq!(
        out1.sensor_events,
        vec![enter(10, player_key.raw()), enter(20, prop_key.raw())]
    );
    let bus_events = app.event_bus().read::<SensorEvent>();
    assert_eq!(bus_events.len(), 2);
    assert_eq!(bus_events[0].tick, Tick::new(1));
    assert_eq!(bus_events[0].seq, 0);
    assert_eq!(bus_events[1].seq, 1);

    // Tick 2: player stays in 10, prop moves out of sensor 20 -> Exit.
    app.sim_mut()
        .world_mut()
        .insert(
            prop,
            Transform2dTest {
                x: 200.0,
                y: 0.0,
                rot: 0.0,
            },
        )
        .unwrap();
    let out2 = app.step(&[]).unwrap();
    assert_eq!(
        out2.sensor_events,
        vec![stay(10, player_key.raw()), exit(20, prop_key.raw())]
    );

    // Tick 3: player teleports into sensor 20 -> Exit 10, Enter 20.
    app.sim_mut()
        .physics_mut()
        .set_position(player_key, Vec2::new(52.0, 0.0))
        .unwrap();
    let out3 = app.step(&[]).unwrap();
    assert_eq!(
        out3.sensor_events,
        vec![enter(20, player_key.raw()), exit(10, player_key.raw())]
    );
    assert_eq!(app.event_bus().len::<SensorEvent>(), 6);
    assert_eq!(
        app.event_bus()
            .read_since::<SensorEvent>(4)
            .into_iter()
            .map(|r| (r.tick, r.event))
            .collect::<Vec<_>>(),
        vec![
            (Tick::new(3), enter(20, player_key.raw())),
            (Tick::new(3), exit(10, player_key.raw())),
        ]
    );
}

#[test]
fn identical_engine_app_runs_are_bit_deterministic_and_preserve_sim_world_hash() {
    fn build_app() -> (EngineApp, EntityId) {
        let mut sim = make_empty_sim();
        register_hierarchy_components(sim.world_mut());
        let parent = sim.world_mut().spawn().unwrap();
        let child = sim.world_mut().spawn().unwrap();
        let key = EntityKey::from_parts(parent.index, parent.r#gen);
        sim.physics_mut()
            .add_body(
                key,
                BodyDesc::dynamic().with_position(Vec2::new(0.0, 0.0)),
                ColliderDesc::circle(4.0),
            )
            .unwrap();
        sim.world_mut()
            .insert(parent, LocalTransform2D::IDENTITY)
            .unwrap();

        struct MotionPlugin {
            parent: EntityId,
        }
        impl EnginePlugin for MotionPlugin {
            fn name(&self) -> &'static str {
                "motion_plugin"
            }

            fn build(&self, app: &mut EngineAppBuilder) -> Result<(), SimError> {
                let p = self.parent;
                app.add_system("advance_local", SystemStage::Update, &[], move |world| {
                    if let Some(local) = world.get_mut::<LocalTransform2D>(p) {
                        local.pos_x_bp += TRANSFORM_SCALE_BP;
                    }
                })?;
                app.register_sensor(
                    1,
                    SensorVolume::aabb(Vec2::new(3.0, 0.0), Vec2::new(1.5, 5.0), 1),
                );
                Ok(())
            }
        }

        let mut builder = EngineApp::builder();
        attach_hierarchy_child(
            builder.hierarchy_mut(),
            sim.world_mut(),
            child,
            parent,
            LocalTransform2D::from_position(2 * TRANSFORM_SCALE_BP, 0),
        )
        .unwrap();
        builder
            .set_entity_layer_mask(parent, 1)
            .set_entity_layer_mask(child, 1)
            .add_plugin(&MotionPlugin { parent })
            .unwrap();

        (builder.build(sim).unwrap(), child)
    }

    let (mut app_a, child_a) = build_app();
    let (mut app_b, child_b) = build_app();
    let inputs = [InputFrame::new(0, 1, 0, 32767, 0, 0)];

    for _ in 0..10 {
        let out_a = app_a.step(&inputs).unwrap();
        let out_b = app_b.step(&inputs).unwrap();
        assert_eq!(out_a, out_b);
        assert_eq!(
            app_a.sim().world().get::<GlobalTransform2D>(child_a),
            app_b.sim().world().get::<GlobalTransform2D>(child_b)
        );
    }

    assert_eq!(
        app_a.event_bus().read::<SensorEvent>(),
        app_b.event_bus().read::<SensorEvent>()
    );

    // Baseline check: an EngineApp with no ECS-mutating systems and no hierarchy components
    // produces the exact same SimWorld state hash as a standalone SimWorld.
    let mut bare_sim = make_empty_sim();
    let mut bare_builder = EngineApp::builder();
    bare_builder
        .add_system("noop_pre", SystemStage::PreUpdate, &[], |_| {})
        .unwrap()
        .add_system("noop_post", SystemStage::PostUpdate, &[], |_| {})
        .unwrap();
    let mut wrapped_app = bare_builder.build(make_empty_sim()).unwrap();

    for _ in 0..15 {
        let r_bare = bare_sim.step(&inputs);
        let r_app = wrapped_app.step(&inputs).unwrap();
        assert_eq!(r_app.step.hash, r_bare.hash);
    }
}
