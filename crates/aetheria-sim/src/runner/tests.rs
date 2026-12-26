use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aetheria_ecs::World;
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_spec::compile_project;

use super::{SimRunner, SimWorld};
use crate::input::InputFrame;
use crate::profiler::{CANONICAL_TICK_PHASES, ProfileCategory, Profiler, tick_phase_name};

fn make_sim() -> SimWorld {
    let mut files = BTreeMap::new();
    files.insert(
        "game.toml".to_string(),
        r#"
[project]
id = "prof-test"
name = "Profiler Test"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 128
tick_budget_us = 2000
checkpoint_every = 5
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
max_rooms_per_floor = 8
"#
        .to_string(),
    );
    files.insert(
        "levels/hub.toml".to_string(),
        r##"
[level]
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
"""
"##
        .to_string(),
    );
    let project = compile_project(&files, None).expect("project compiles");
    let world = World::new();
    let physics = Rapier2dBackend::new();
    let scripts = ScriptRegistry::new();
    SimWorld::new(project, world, physics, scripts, 5, 16)
}

#[test]
fn profiler_disabled_and_enabled_preserve_blake3_hashes() {
    let inputs = [InputFrame::new(0, 1, 0, 0, 0, 0)];
    let ticks = 12u64;

    // 1. Default (no profiler attached)
    let mut baseline = make_sim();
    assert!(baseline.profiler().is_none());
    let mut baseline_hashes = Vec::new();
    for _ in 0..ticks {
        baseline_hashes.push(baseline.step(&inputs).hash);
    }

    // 2. Attached but disabled profiler (must not call clock or alter hashes)
    let calls = Arc::new(AtomicU64::new(0));
    let calls_ref = Arc::clone(&calls);
    let mut disabled_prof = Profiler::new(move || calls_ref.fetch_add(1, Ordering::Relaxed));
    disabled_prof.set_enabled(false);
    let mut disabled_sim = make_sim().with_profiler(disabled_prof);
    let mut disabled_hashes = Vec::new();
    for _ in 0..ticks {
        disabled_hashes.push(disabled_sim.step(&inputs).hash);
    }
    assert_eq!(disabled_hashes, baseline_hashes);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let detached_disabled = disabled_sim.disable_profiler().expect("detached profiler");
    assert!(detached_disabled.spans().is_empty());

    // 3. Enabled profiler (must preserve exact hashes and capture all 7 phases per tick)
    let mut clock_us = 0u64;
    let prof = Profiler::new(move || {
        let cur = clock_us;
        clock_us = clock_us.saturating_add(5);
        cur
    });
    let mut enabled_sim = make_sim().with_profiler(prof);
    let mut enabled_hashes = Vec::new();
    for _ in 0..ticks {
        enabled_hashes.push(enabled_sim.step(&inputs).hash);
    }
    assert_eq!(enabled_hashes, baseline_hashes);

    let attached = enabled_sim.profiler().expect("profiler attached");
    assert_eq!(attached.spans().len(), (ticks as usize) * 7);

    let summary = attached.summary();
    assert_eq!(summary.total_spans, (ticks as usize) * 7);
    for phase in CANONICAL_TICK_PHASES {
        let name = tick_phase_name(phase);
        let entry = summary.phase(name).expect("canonical phase present");
        assert_eq!(entry.category, ProfileCategory::Sim);
        assert_eq!(entry.count, ticks as usize);
        assert_eq!(entry.p50_us, 5);
        assert_eq!(entry.max_us, 5);
    }

    let trace_json = attached
        .export_chrome_trace_json()
        .expect("chrome trace json");
    for phase in CANONICAL_TICK_PHASES {
        assert!(trace_json.contains(tick_phase_name(phase)));
    }
}
