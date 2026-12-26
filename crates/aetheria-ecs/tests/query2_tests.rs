use aetheria_ecs::{Component, EntityId, Query2, World};
use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Pos {
    x: f32,
    y: f32,
}

impl Component for Pos {
    const NAME: &'static str = "test.query2.pos";

    fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Vel {
    dx: f32,
    dy: f32,
}

impl Component for Vel {
    const NAME: &'static str = "test.query2.vel";

    fn canonicalize(&mut self) {
        self.dx = canonicalize_f32(self.dx);
        self.dy = canonicalize_f32(self.dy);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Tag {
    id: u32,
}

impl Component for Tag {
    const NAME: &'static str = "test.query2.tag";
}

#[test]
fn query2_handles_unregistered_and_empty_worlds() {
    let mut world = World::new();
    assert_eq!(world.query2::<Pos, Vel>().len(), 0);
    assert!(world.query2::<Pos, Vel>().is_empty());
    assert!(world.query2::<Pos, Vel>().next().is_none());

    world.register::<Pos>();
    assert!(world.query2::<Pos, Vel>().is_empty());
    assert!(world.query2::<Vel, Pos>().is_empty());

    let e = world.spawn().unwrap();
    world.insert(e, Pos { x: 1.0, y: 2.0 }).unwrap();
    assert!(world.query2::<Pos, Vel>().is_empty());
}

#[test]
fn query2_joins_and_orders_canonically_across_swap_remove_and_recycle() {
    let mut world = World::new();
    world.register::<Pos>();
    world.register::<Vel>();
    world.register::<Tag>();

    let e0 = world.spawn().unwrap();
    let e1 = world.spawn().unwrap();
    let e2 = world.spawn().unwrap();
    let e3 = world.spawn().unwrap();
    let e4 = world.spawn().unwrap();

    // Populate in non-trivial order; make Pos larger than Vel first, then reverse.
    world.insert(e4, Pos { x: 4.0, y: 40.0 }).unwrap();
    world.insert(e0, Pos { x: 0.0, y: 0.0 }).unwrap();
    world.insert(e2, Pos { x: 2.0, y: 20.0 }).unwrap();
    world.insert(e1, Pos { x: 1.0, y: 10.0 }).unwrap();
    world.insert(e3, Pos { x: 3.0, y: 30.0 }).unwrap();

    world.insert(e4, Vel { dx: 4.0, dy: -4.0 }).unwrap();
    world.insert(e1, Vel { dx: 1.0, dy: -1.0 }).unwrap();
    world.insert(e2, Tag { id: 22 }).unwrap();

    let results: Vec<(EntityId, Pos, Vel)> = world.query2::<Pos, Vel>().to_owned_vec();
    assert_eq!(
        results,
        vec![
            (e1, Pos { x: 1.0, y: 10.0 }, Vel { dx: 1.0, dy: -1.0 }),
            (e4, Pos { x: 4.0, y: 40.0 }, Vel { dx: 4.0, dy: -4.0 }),
        ]
    );

    // Despawn e1 (triggers swap-remove in dense arrays) and recycle slot 1 with gen=2.
    world.despawn(e1).unwrap();
    let e1_gen2 = world.spawn().unwrap();
    assert_eq!(e1_gen2.index, e1.index);
    assert_eq!(e1_gen2.r#gen, e1.r#gen + 1);

    world.insert(e1_gen2, Pos { x: 11.0, y: 110.0 }).unwrap();
    world
        .insert(
            e1_gen2,
            Vel {
                dx: 11.0,
                dy: -11.0,
            },
        )
        .unwrap();
    world.insert(e0, Vel { dx: 0.5, dy: -0.5 }).unwrap();
    world.insert(e3, Vel { dx: 3.5, dy: -3.5 }).unwrap();

    // Remove Pos from e4 so now Vel has more items than Pos (tests symmetric branch).
    world.remove::<Pos>(e4).unwrap();

    let mut q: Query2<'_, Pos, Vel> = world.query2::<Pos, Vel>();
    assert_eq!(q.len(), 3);
    assert_eq!(q.size_hint(), (3, Some(3)));
    let collected: Vec<_> = (&mut q).collect();
    assert!(q.next().is_none());
    assert!(q.is_empty());

    assert_eq!(
        collected,
        vec![
            (e0, &Pos { x: 0.0, y: 0.0 }, &Vel { dx: 0.5, dy: -0.5 }),
            (
                e1_gen2,
                &Pos { x: 11.0, y: 110.0 },
                &Vel {
                    dx: 11.0,
                    dy: -11.0
                }
            ),
            (e3, &Pos { x: 3.0, y: 30.0 }, &Vel { dx: 3.5, dy: -3.5 }),
        ]
    );
    assert!(
        collected.windows(2).all(|w| w[0].0 < w[1].0),
        "results must be strictly sorted by EntityId"
    );
}

#[test]
fn query2_supports_same_component_type_and_matches_across_insertion_orders() {
    fn build_world(reverse: bool) -> World {
        let mut world = World::new();
        world.register::<Pos>();
        world.register::<Vel>();

        let entities: Vec<_> = (0..6).map(|_| world.spawn().unwrap()).collect();
        let indices: Vec<usize> = if reverse {
            (0..6).rev().collect()
        } else {
            (0..6).collect()
        };

        for &i in &indices {
            world
                .insert(
                    entities[i],
                    Pos {
                        x: -0.0 + i as f32,
                        y: (i as f32) * 2.0,
                    },
                )
                .unwrap();
            if i % 2 == 0 {
                world
                    .insert(
                        entities[i],
                        Vel {
                            dx: i as f32,
                            dy: -0.0,
                        },
                    )
                    .unwrap();
            }
        }
        world
    }

    let w_fwd = build_world(false);
    let w_rev = build_world(true);

    assert_eq!(
        w_fwd.query2::<Pos, Vel>().to_owned_vec(),
        w_rev.query2::<Pos, Vel>().to_owned_vec()
    );
    assert_eq!(w_fwd.query2::<Pos, Pos>().len(), 6);
    for (id, a, b) in w_fwd.query2::<Pos, Pos>() {
        assert_eq!(a, b);
        assert!(w_fwd.is_alive(id));
    }

    let q = Query2::from_columns(w_fwd.column::<Pos>(), w_fwd.column::<Vel>());
    assert_eq!(q.as_slice().len(), 3);
    assert_eq!(q.to_owned_vec(), w_fwd.query2::<Pos, Vel>().to_owned_vec());
}
