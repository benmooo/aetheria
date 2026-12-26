use std::cell::RefCell;
use std::rc::Rc;

use aetheria_ecs::{
    Component, EntityId, Query3, ScheduleError, SystemSchedule, SystemStage, World,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Pos {
    x: i32,
    y: i32,
}

impl Component for Pos {
    const NAME: &'static str = "test.pos";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Vel {
    dx: i32,
    dy: i32,
}

impl Component for Vel {
    const NAME: &'static str = "test.vel";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
struct Tag(String);

impl Component for Tag {
    const NAME: &'static str = "test.tag";
}

#[test]
fn query3_returns_ascending_entity_order_and_skips_incomplete_and_dead() {
    let mut world = World::new();
    world.register::<Pos>();
    world.register::<Vel>();
    world.register::<Tag>();

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();
    let e3 = world.spawn().unwrap();
    let e4 = world.spawn().unwrap();

    // Insert in reverse/mixed order to verify canonical sorting.
    world.insert(e4, Pos { x: 4, y: 0 }).unwrap();
    world.insert(e4, Vel { dx: 4, dy: 1 }).unwrap();
    world.insert(e4, Tag("e4".into())).unwrap();

    world.insert(e2, Pos { x: 2, y: 0 }).unwrap();
    world.insert(e2, Vel { dx: 2, dy: 1 }).unwrap();
    // e2 missing Tag

    world.insert(e1, Pos { x: 1, y: 0 }).unwrap();
    world.insert(e1, Vel { dx: 1, dy: 1 }).unwrap();
    world.insert(e1, Tag("e1".into())).unwrap();

    world.insert(e0, Pos { x: 0, y: 0 }).unwrap();
    world.insert(e0, Tag("e0".into())).unwrap();
    // e0 missing Vel

    world.insert(e3, Pos { x: 3, y: 0 }).unwrap();
    world.insert(e3, Vel { dx: 3, dy: 1 }).unwrap();
    world.insert(e3, Tag("e3".into())).unwrap();
    world.despawn(e3).unwrap();

    let mut q: Query3<'_, Pos, Vel, Tag> = world.query3();
    assert_eq!(q.len(), 2);
    assert!(!q.is_empty());

    let collected: Vec<(EntityId, i32, i32, &str)> = q
        .by_ref()
        .map(|(id, p, v, t)| (id, p.x, v.dx, t.0.as_str()))
        .collect();
    assert_eq!(collected, vec![(e1, 1, 1, "e1"), (e4, 4, 4, "e4")]);
    assert!(q.is_empty());
    assert_eq!(q.next(), None);
    assert_eq!(q.next(), None); // FusedIterator
}

#[test]
fn query3_handles_missing_column_and_each_smallest_branch() {
    let mut world = World::new();
    world.register::<Pos>();
    world.register::<Vel>();
    assert!(world.query3::<Pos, Vel, Tag>().is_empty());

    world.register::<Tag>();
    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();

    // Make Tag smallest (1), Vel medium (2), Pos largest (3).
    world.insert(e0, Pos { x: 0, y: 0 }).unwrap();
    world.insert(e1, Pos { x: 1, y: 0 }).unwrap();
    world.insert(e2, Pos { x: 2, y: 0 }).unwrap();
    world.insert(e1, Vel { dx: 1, dy: 0 }).unwrap();
    world.insert(e2, Vel { dx: 2, dy: 0 }).unwrap();
    world.insert(e2, Tag("only".into())).unwrap();

    let owned = world.query3::<Pos, Vel, Tag>().to_owned_vec();
    assert_eq!(owned.len(), 1);
    assert_eq!(owned[0].0, e2);

    // Reverse argument order so smallest is first / middle.
    assert_eq!(world.query3::<Tag, Vel, Pos>().len(), 1);
    assert_eq!(world.query3::<Pos, Tag, Vel>().len(), 1);

    let from_cols = Query3::from_columns(
        world.column::<Pos>(),
        world.column::<Vel>(),
        world.column::<Tag>(),
    );
    assert_eq!(from_cols.as_slice().len(), 1);
    assert_eq!(from_cols.as_slice()[0].0, e2);
}

#[test]
fn schedule_orders_by_stage_and_lexicographic_kahn_tie_break() {
    let log: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
    let mut schedule = SystemSchedule::new();

    let push = |name: &'static str| {
        let log = Rc::clone(&log);
        move |_w: &mut World| log.borrow_mut().push(name)
    };

    schedule
        .add_system("zebra", SystemStage::Update, &[], push("zebra"))
        .unwrap()
        .add_system("alpha", SystemStage::Update, &[], push("alpha"))
        .unwrap()
        .add_system("mid", SystemStage::Update, &["zebra"], push("mid"))
        .unwrap()
        .add_system("input", SystemStage::PreUpdate, &[], push("input"))
        .unwrap()
        .add_system(
            "integrate",
            SystemStage::Physics,
            &["mid"],
            push("integrate"),
        )
        .unwrap()
        .add_system("sync", SystemStage::PostUpdate, &[], push("sync"))
        .unwrap()
        .add_system("gc", SystemStage::Cleanup, &[], push("gc"))
        .unwrap();

    let order = schedule.execution_order().unwrap();
    assert_eq!(
        order,
        vec![
            ("input", SystemStage::PreUpdate),
            ("alpha", SystemStage::Update),
            ("zebra", SystemStage::Update),
            ("mid", SystemStage::Update),
            ("integrate", SystemStage::Physics),
            ("sync", SystemStage::PostUpdate),
            ("gc", SystemStage::Cleanup),
        ]
    );

    let mut world = World::new();
    let executed = schedule.run(&mut world).unwrap();
    assert_eq!(executed, 7);
    assert_eq!(
        *log.borrow(),
        vec!["input", "alpha", "zebra", "mid", "integrate", "sync", "gc"]
    );

    log.borrow_mut().clear();
    let update_count = schedule.run_stage(&mut world, SystemStage::Update).unwrap();
    assert_eq!(update_count, 3);
    assert_eq!(*log.borrow(), vec!["alpha", "zebra", "mid"]);
}

#[test]
fn schedule_reports_duplicate_missing_and_cycle_errors() {
    let mut dup = SystemSchedule::new();
    dup.add_system("a", SystemStage::Update, &[], |_| {})
        .unwrap();
    assert_eq!(
        dup.add_system("a", SystemStage::Physics, &[], |_| {})
            .unwrap_err(),
        ScheduleError::DuplicateSystem("a".into())
    );

    let mut missing = SystemSchedule::new();
    missing
        .add_system("a", SystemStage::Update, &["ghost"], |_| {})
        .unwrap();
    assert_eq!(
        missing.execution_order().unwrap_err(),
        ScheduleError::MissingDependency {
            system: "a".into(),
            dependency: "ghost".into(),
        }
    );

    let mut self_loop = SystemSchedule::new();
    self_loop
        .add_system("a", SystemStage::Update, &["a"], |_| {})
        .unwrap();
    assert!(matches!(
        self_loop.execution_order().unwrap_err(),
        ScheduleError::CycleDetected(path) if path == vec!["a", "a"]
    ));

    let mut cycle = SystemSchedule::new();
    cycle
        .add_system("a", SystemStage::Update, &["b"], |_| {})
        .unwrap()
        .add_system("b", SystemStage::Update, &["c"], |_| {})
        .unwrap()
        .add_system("c", SystemStage::Update, &["a"], |_| {})
        .unwrap();
    let mut world = World::new();
    assert!(matches!(
        cycle.run(&mut world).unwrap_err(),
        ScheduleError::CycleDetected(path) if path.len() >= 4 && path.first() == path.last()
    ));

    let mut backward = SystemSchedule::new();
    backward
        .add_system("early", SystemStage::PreUpdate, &["late"], |_| {})
        .unwrap()
        .add_system("late", SystemStage::Physics, &[], |_| {})
        .unwrap();
    assert!(matches!(
        backward.execution_order().unwrap_err(),
        ScheduleError::CycleDetected(_)
    ));
}
