//! Unit tests for `aetheria-perception`.

use std::collections::BTreeMap;

use aetheria_ecs::{Component, World};
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InvariantViolation, Severity, SimEvent, TickPhase};
use aetheria_spec::{CompiledLevel, LevelConnection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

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
struct Velocity {
    vx: f32,
    vy: f32,
}
impl Component for Velocity {
    const NAME: &'static str = "core.velocity";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Health {
    hp_bp: i64,
    max_hp_bp: i64,
}
impl Component for Health {
    const NAME: &'static str = "combat.health";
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
}
impl Component for Collider2d {
    const NAME: &'static str = "core.collider2d";
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
struct Cooldowns {
    primary_ticks: u32,
    dash_ticks: u32,
}
impl Component for Cooldowns {
    const NAME: &'static str = "combat.cooldowns";
}

fn sample_level() -> CompiledLevel {
    let mut legend = BTreeMap::new();
    legend.insert("#".to_string(), "wall_solid".to_string());
    legend.insert(".".to_string(), "floor_stone".to_string());
    let tiles = vec![
        "wall_solid",
        "wall_solid",
        "wall_solid",
        "wall_solid",
        "wall_solid",
        "floor_stone",
        "floor_stone",
        "wall_solid",
        "wall_solid",
        "floor_stone",
        "floor_stone",
        "wall_solid",
        "wall_solid",
        "wall_solid",
        "wall_solid",
        "wall_solid",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    CompiledLevel {
        id: "test_room".to_string(),
        tile_size: 16,
        theme: "crypt_slate".to_string(),
        width: 4,
        height: 4,
        tiles,
        legend,
        entry: "spawn_main".to_string(),
        exit: "door_exit".to_string(),
        entry_positions: vec![(1, 1)],
        player_clearance_margin: 1.25,
        connections: Vec::<LevelConnection>::new(),
    }
}

fn sample_world() -> (World, Vec<InvariantViolation>, Vec<SimEvent>) {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Velocity>();
    world.register::<Health>();
    world.register::<Tags>();
    world.register::<PrefabRef>();
    world.register::<Cooldowns>();
    world.set_tick(Tick::new(42));

    let player = world.spawn().expect("spawn player");
    world
        .insert(
            player,
            Transform2d {
                x: 24.0,
                y: 24.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(player, Velocity { vx: 40.0, vy: 0.0 })
        .expect("vel");
    world
        .insert(
            player,
            Health {
                hp_bp: 8_000,
                max_hp_bp: 10_000,
            },
        )
        .expect("hp");
    world
        .insert(player, Tags(vec!["player".to_string()]))
        .expect("tags");
    world
        .insert(
            player,
            PrefabRef {
                prefab_id: "player".to_string(),
            },
        )
        .expect("prefab");
    world
        .insert(
            player,
            Cooldowns {
                primary_ticks: 4,
                dash_ticks: 0,
            },
        )
        .expect("cd");

    let enemy = world.spawn().expect("spawn enemy");
    world
        .insert(
            enemy,
            Transform2d {
                x: 40.0,
                y: 24.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(
            enemy,
            Health {
                hp_bp: 3_000,
                max_hp_bp: 3_000,
            },
        )
        .expect("hp");
    world
        .insert(enemy, Tags(vec!["enemy".to_string()]))
        .expect("tags");

    let proj = world.spawn().expect("spawn projectile");
    world
        .insert(
            proj,
            Transform2d {
                x: 32.0,
                y: 24.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(proj, Velocity { vx: 120.0, vy: 0.0 })
        .expect("vel");
    world
        .insert(proj, Tags(vec!["projectile".to_string()]))
        .expect("tags");

    // Static wall entity (should be omitted by default in Tier-0 digest).
    let wall = world.spawn().expect("spawn wall");
    world
        .insert(
            wall,
            Transform2d {
                x: 8.0,
                y: 8.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(wall, Tags(vec!["wall".to_string(), "static".to_string()]))
        .expect("tags");

    let violations = vec![InvariantViolation {
        rule_id: "no_wall_tunneling".to_string(),
        severity: Severity::Error,
        tick: Tick::new(42),
        phase: TickPhase::InvariantCheck,
        entities: vec![enemy],
        detail: "penetration 1.5 > 1.0".to_string(),
    }];

    let events = vec![SimEvent {
        phase: TickPhase::PhysicsStep,
        source_entity: Some(player),
        target_entity: Some(enemy),
        kind: "contact_started".to_string(),
        seq: 1,
        payload_json: String::new(),
    }];

    (world, violations, events)
}

#[test]
fn draw_list_is_canonically_sorted() {
    let (world, violations, _) = sample_world();
    let lvl = sample_level();
    let dl = build_draw_list(&world, Some(&lvl), &violations, LayerMask::ALL, None);
    assert!(!dl.commands.is_empty());
    for pair in dl.commands.windows(2) {
        assert!(pair[0].sort_key() <= pair[1].sort_key());
    }
    assert!(dl.legend.iter().any(|l| l.label == "violation"));
}

#[test]
fn tier0_digest_ranks_priorities_and_enforces_token_budget() {
    let (mut world, violations, events) = sample_world();
    // Add 30 extra enemies to verify truncation and omitted_entities accounting.
    for i in 0..30 {
        let e = world.spawn().expect("spawn extra enemy");
        world
            .insert(
                e,
                Transform2d {
                    x: 100.0 + i as f32 * 8.0,
                    y: 24.0,
                    rot: 0.0,
                },
            )
            .expect("tf");
        world
            .insert(e, Tags(vec!["enemy".to_string()]))
            .expect("tags");
    }

    let hash = StateHash::from(blake3::hash(b"tick42"));
    let digest = build_semantic_digest(
        &world,
        hash,
        &events,
        &violations,
        DigestMode::Full,
        &DigestConfig::default(),
    );

    assert!(digest.player.is_some());
    assert_eq!(digest.player.as_ref().expect("player").hp_bp, Some(8_000));
    assert!(digest.estimated_tokens <= 600);
    assert!(digest.omitted_entities > 0);
    // First nearby entity must be priority 1 (the enemy in the active violation).
    assert_eq!(digest.nearby_entities[0].priority, 1);
}

#[test]
fn embedded_font_covers_printable_ascii() {
    for code in 0x20u8..=0x7Eu8 {
        let ch = code as char;
        let rows = glyph_rows(ch);
        if ch != ' ' {
            assert!(rows.iter().any(|&r| r != 0), "empty glyph for '{ch}'");
        }
        assert!(rows.iter().all(|&r| r <= 0x1F));
    }
    assert_eq!(measure_text_px("t=42"), (4 * FONT_ADVANCE - 1, FONT_HEIGHT));
}

#[test]
fn tier1_render_is_byte_identical_and_valid_png() {
    let (world, violations, _) = sample_world();
    let lvl = sample_level();
    let dl = build_draw_list(
        &world,
        Some(&lvl),
        &violations,
        LayerMask::DEFAULT_DEBUG,
        None,
    );

    let fb1 = render_frame(&dl, 128, 128).expect("render 1");
    let fb2 = render_frame(&dl, 128, 128).expect("render 2");
    assert_eq!(fb1.rgba, fb2.rgba);

    let png1 = fb1.encode_png().expect("png 1");
    let png2 = fb2.encode_png().expect("png 2");
    assert_eq!(png1, png2);
    assert_eq!(&png1[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn contact_sheet_renders_8_panels_with_sidecar_legend() {
    let (world, violations, _) = sample_world();
    let lvl = sample_level();
    let dl = build_draw_list(
        &world,
        Some(&lvl),
        &violations,
        LayerMask::DEFAULT_DEBUG,
        None,
    );
    let hash = StateHash::from(blake3::hash(b"sheet"));
    let frames: Vec<(Tick, StateHash, Vec<InvariantViolation>, &DrawList)> = (0..8)
        .map(|i| {
            let v = if i == 4 {
                violations.clone()
            } else {
                Vec::new()
            };
            (Tick::new(i * 10), hash, v, &dl)
        })
        .collect();

    let sheet = render_contact_sheet(&frames, 4, 64, 64).expect("contact sheet");
    assert_eq!(sheet.legend.cols, 4);
    assert_eq!(sheet.legend.rows, 2);
    assert_eq!(sheet.legend.width, 256);
    assert_eq!(sheet.legend.height, 128);
    assert_eq!(sheet.legend.panels.len(), 8);
    assert_eq!(sheet.legend.panels[4].violation_count, 1);
    assert_eq!(&sheet.png_bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn golden_diff_detects_exact_match_and_perturbed_bbox() {
    let base = FrameBuffer::filled(16, 16, Rgba8::new(10, 20, 30, 255)).expect("base");
    let exact = diff_png(&base.rgba, &base.rgba, 16, 16, 2, 0.0).expect("exact diff");
    assert!(exact.passed);
    assert_eq!(exact.diff_pixel_count, 0);
    assert_eq!(exact.diff_pct, 0.0);
    assert_eq!(exact.changed_bbox, None);

    let mut perturbed = base.clone();
    // Perturb pixels at (3, 4) and (5, 7) beyond tolerance 2.
    for (x, y) in [(3u32, 4u32), (5u32, 7u32)] {
        let idx = ((y * 16 + x) * 4) as usize;
        perturbed.rgba[idx] = 200;
    }
    let report = diff_png(&base.rgba, &perturbed.rgba, 16, 16, 2, 0.0).expect("diff");
    assert!(!report.passed);
    assert_eq!(report.diff_pixel_count, 2);
    assert_eq!(report.changed_bbox, Some([3, 4, 3, 4]));
    let hi = ((4 * 16 + 3) * 4) as usize;
    assert_eq!(&report.diff_rgba[hi..hi + 4], &[255, 0, 220, 255]);
}

#[test]
fn blueprint_cuboid_and_circle_colliders_render_expected_primitives() {
    let mut world = World::new();
    world.register::<Transform2d>();
    world.register::<Collider2d>();

    let box_ent = world.spawn().expect("spawn box");
    world
        .insert(
            box_ent,
            Transform2d {
                x: 32.0,
                y: 48.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(
            box_ent,
            Collider2d {
                shape: "cuboid".to_string(),
                radius: 0.0,
                half_width: 10.0,
                half_height: 6.0,
            },
        )
        .expect("cuboid collider");

    let circle_ent = world.spawn().expect("spawn circle");
    world
        .insert(
            circle_ent,
            Transform2d {
                x: 80.0,
                y: 48.0,
                rot: 0.0,
            },
        )
        .expect("tf");
    world
        .insert(
            circle_ent,
            Collider2d {
                shape: "circle".to_string(),
                radius: 7.0,
                half_width: 99.0,
                half_height: 99.0,
            },
        )
        .expect("circle collider");

    let dl = build_draw_list(&world, None, &[], LayerMask::DEFAULT_DEBUG, None);

    let box_sprite = dl
        .commands
        .iter()
        .find(|c| c.layer == DrawLayer::Sprites && c.entity_id == Some(box_ent))
        .expect("box sprite");
    assert!(matches!(
        box_sprite.shape,
        DrawShape::FillRect { rect, .. }
            if rect == RectF32::new(22.0, 42.0, 20.0, 12.0)
    ));
    let box_hurt = dl
        .commands
        .iter()
        .find(|c| c.layer == DrawLayer::Hurtboxes && c.entity_id == Some(box_ent))
        .expect("box hurtbox");
    assert!(matches!(
        box_hurt.shape,
        DrawShape::StrokeRect { rect, .. }
            if rect == RectF32::new(22.0, 42.0, 20.0, 12.0)
    ));

    let circle_sprite = dl
        .commands
        .iter()
        .find(|c| c.layer == DrawLayer::Sprites && c.entity_id == Some(circle_ent))
        .expect("circle sprite");
    assert!(matches!(
        circle_sprite.shape,
        DrawShape::FillCircle { cx, cy, radius, .. }
            if cx == 80.0 && cy == 48.0 && radius == 7.0
    ));
}
