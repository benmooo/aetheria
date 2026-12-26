use super::World;
use crate::commands::CommandBuffer;
use crate::schema::Component;
use aetheria_math::Tick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct TestPos {
    x: f32,
    y: f32,
}

impl Component for TestPos {
    const NAME: &'static str = "world.test_pos";

    fn canonicalize(&mut self) {
        self.x = aetheria_math::canonicalize_f32(self.x);
        self.y = aetheria_math::canonicalize_f32(self.y);
    }
}

#[test]
fn world_spawn_insert_snapshot_roundtrip() {
    let mut world = World::with_config(42, 60, 128);
    world.register::<TestPos>();
    let mut buf = CommandBuffer::new();
    let e = world.spawn_deferred(&mut buf).expect("reserve");
    buf.insert(e, TestPos { x: -0.0, y: 3.5 })
        .expect("queue insert");
    world.flush_commands(&mut buf).expect("flush");

    assert!(world.is_alive(e));
    assert_eq!(
        world.get::<TestPos>(e).unwrap().x.to_bits(),
        0.0_f32.to_bits()
    );
    world.set_tick(Tick::new(5));
    let bytes = world.snapshot_bytes().expect("encode");

    let mut restored = World::new();
    restored.register::<TestPos>();
    restored.restore_bytes(&bytes).expect("restore");
    assert_eq!(restored.state_hash().unwrap(), world.state_hash().unwrap());
}
