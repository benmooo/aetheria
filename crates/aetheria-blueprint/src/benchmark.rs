//! Builders and canonical 10,000-tick cross-platform determinism benchmark scenario
//! (`docs/specs/blueprint-roguelike.md` §7).

use aetheria_math::{StateHash, Tick};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, HoldMode,
    InputFrame, InputScript, InvariantViolation, RunRequest, SimRunner, SimWorld,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::embedded::compile_default_project;
use crate::hooks::BlueprintHooks;
use crate::spawn::spawn_level;
use crate::state::BlueprintError;

/// Canonical determinism benchmark RNG seed (`docs/specs/blueprint-roguelike.md` §7).
pub const BENCHMARK_SEED: u64 = 0xAE74_E21A_0000_0001;

/// Canonical determinism benchmark floor ID.
pub const BENCHMARK_LEVEL_ID: &str = "floor_01_benchmark";

/// Canonical determinism benchmark duration in ticks (~166.7 s at 60 Hz).
pub const BENCHMARK_TOTAL_TICKS: u64 = 10_000;

/// Checkpoint stride for the 11 canonical benchmark hashes (`0, 1000, ..., 10000`).
pub const BENCHMARK_CHECKPOINT_STRIDE: u64 = 1_000;

/// Aggregate gameplay counters captured at the end of a benchmark run.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchmarkStats {
    /// Enemies defeated.
    pub enemies_killed: u32,
    /// Crates broken.
    pub crates_broken: u32,
    /// Keys picked up.
    pub keys_picked: u32,
    /// Locked doors unlocked.
    pub doors_unlocked: u32,
    /// Rooms cleared.
    pub rooms_cleared: u32,
    /// Coins/potions collected.
    pub pickups_collected: u32,
    /// Total projectiles spawned.
    pub projectiles_spawned: u32,
    /// True when the exit portal was reached.
    pub exit_reached: bool,
}

/// Output of [`canonical_benchmark_scenario`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchmarkResult {
    /// 11 canonical checkpoint `(tick, hash)` pairs (`tick = 0, 1000, ..., 10000`).
    pub checkpoints: Vec<(Tick, StateHash)>,
    /// Final state hash at tick `10_000`.
    pub final_hash: StateHash,
    /// Invariant violations emitted during the run.
    pub violations: Vec<InvariantViolation>,
    /// Final alive entity count.
    pub entity_count: u32,
    /// Run gameplay counters.
    pub stats: BenchmarkStats,
}

/// Constructs a ready-to-run [`SimWorld`] for `level_id` using the embedded default project.
pub fn build_blueprint_sim(
    level_id: &str,
    seed: u64,
    checkpoint_every: u64,
    max_retained: usize,
) -> Result<SimWorld, BlueprintError> {
    let project = compile_default_project()
        .map_err(|report| BlueprintError::SpecValidation(report.diagnostics))?;
    let (world, physics, state) = spawn_level(&project, level_id, seed)?;
    let sim = SimWorld::new(
        project,
        world,
        physics,
        ScriptRegistry::new(),
        checkpoint_every,
        max_retained,
    )
    .with_hooks(Box::new(BlueprintHooks::new(state)));
    Ok(sim)
}

/// Builds the deterministic multi-room scripted [`InputScript`] for the 10,000-tick benchmark.
///
/// Exercises diagonal movement, wall sliding, CCD dashes, burst weapon fire, secondary fan,
/// potion consumption, key/door interaction, and sweeping across all four rooms.
#[must_use]
pub fn canonical_benchmark_input_script() -> InputScript {
    let mut script = InputScript::with_hold_mode(HoldMode::HoldLast);

    let segments: &[(u64, i8, i8, i16, i16, u16)] = &[
        // Room 1 (NW): move South out of spawn nook, fire East, dash South-East.
        (0, 0, 1, 32767, 0, BUTTON_PRIMARY),
        (60, 1, 1, 32767, 16000, BUTTON_PRIMARY),
        (120, 1, 0, 32767, 0, BUTTON_PRIMARY | BUTTON_DASH),
        (180, 1, 1, 23000, 23000, BUTTON_PRIMARY),
        (300, -1, 1, -16000, 28000, BUTTON_PRIMARY | BUTTON_SECONDARY),
        (450, 0, 1, 0, 32767, BUTTON_PRIMARY),
        // Corridor into Room 3 (SW): sweep for enemies and bronze key.
        (650, -1, 1, -24000, 24000, BUTTON_PRIMARY | BUTTON_DASH),
        (900, -1, 0, -32767, 0, BUTTON_PRIMARY | BUTTON_INTERACT),
        (1100, 0, -1, 0, -32767, BUTTON_PRIMARY | BUTTON_USE_ITEM),
        (1400, 1, 0, 32767, 0, BUTTON_PRIMARY | BUTTON_DASH),
        // Return North through Room 1 into Room 2 (NE).
        (1700, 0, -1, 12000, -30000, BUTTON_PRIMARY),
        (2000, 1, 0, 32767, 0, BUTTON_PRIMARY | BUTTON_SECONDARY),
        (2400, 1, -1, 28000, -16000, BUTTON_PRIMARY | BUTTON_DASH),
        (2800, 1, 1, 24000, 24000, BUTTON_PRIMARY | BUTTON_INTERACT),
        // Push South through locked door toward Room 4 (SE) and sweep arena.
        (3200, 0, 1, 0, 32767, BUTTON_PRIMARY | BUTTON_INTERACT),
        (3600, 1, 1, 23000, 23000, BUTTON_PRIMARY | BUTTON_DASH),
        (4000, -1, 0, -32767, 0, BUTTON_PRIMARY | BUTTON_USE_ITEM),
        (4500, 1, 0, 32767, 0, BUTTON_PRIMARY | BUTTON_SECONDARY),
        (5000, 0, -1, 0, -32767, BUTTON_PRIMARY | BUTTON_DASH),
        (5600, -1, -1, -23000, -23000, BUTTON_PRIMARY),
        (6200, -1, 1, -23000, 23000, BUTTON_PRIMARY | BUTTON_INTERACT),
        (6800, 1, 1, 23000, 23000, BUTTON_PRIMARY | BUTTON_DASH),
        (7400, 1, -1, 23000, -23000, BUTTON_PRIMARY | BUTTON_USE_ITEM),
        (8000, -1, 0, -32767, 0, BUTTON_PRIMARY | BUTTON_SECONDARY),
        (8600, 0, 1, 0, 32767, BUTTON_PRIMARY | BUTTON_DASH),
        (9200, 1, 0, 32767, 0, BUTTON_PRIMARY | BUTTON_INTERACT),
        (9700, 0, 0, 32767, 0, BUTTON_PRIMARY),
    ];

    for &(t, mx, my, ax, ay, buttons) in segments {
        script.set_frame(Tick::new(t), InputFrame::new(0, mx, my, ax, ay, buttons));
    }

    script
}

/// Runs the canonical 10,000-tick `floor_01_benchmark` scenario and returns all 11 checkpoint hashes.
pub fn canonical_benchmark_scenario() -> Result<BenchmarkResult, BlueprintError> {
    let mut sim = build_blueprint_sim(
        BENCHMARK_LEVEL_ID,
        BENCHMARK_SEED,
        BENCHMARK_CHECKPOINT_STRIDE,
        16,
    )?;
    let tick0_hash = sim.last_hash();
    let req = RunRequest {
        seed: BENCHMARK_SEED,
        start_tick: Tick::ZERO,
        ticks: BENCHMARK_TOTAL_TICKS,
        inputs: canonical_benchmark_input_script(),
        checkpoint_every: Some(BENCHMARK_CHECKPOINT_STRIDE),
    };
    let report = sim.run(&req);

    let mut checkpoints = vec![(Tick::ZERO, tick0_hash)];
    for (t, h) in report.tick_hashes {
        if t.as_u64() > 0 && t.as_u64() % BENCHMARK_CHECKPOINT_STRIDE == 0 {
            checkpoints.push((t, h));
        }
    }

    let stats = sim
        .hooks()
        .snapshot_hooks()
        .and_then(|bytes| postcard::from_bytes::<crate::state::BlueprintState>(&bytes).ok())
        .map(|s| BenchmarkStats {
            enemies_killed: s.enemies_killed,
            crates_broken: s.crates_broken,
            keys_picked: s.keys_picked,
            doors_unlocked: s.doors_unlocked,
            rooms_cleared: s.rooms_cleared,
            pickups_collected: s.pickups_collected,
            projectiles_spawned: s.projectiles_spawned,
            exit_reached: s.exit_reached,
        })
        .unwrap_or(BenchmarkStats {
            enemies_killed: 0,
            crates_broken: 0,
            keys_picked: 0,
            doors_unlocked: 0,
            rooms_cleared: 0,
            pickups_collected: 0,
            projectiles_spawned: 0,
            exit_reached: false,
        });

    Ok(BenchmarkResult {
        checkpoints,
        final_hash: report.final_hash,
        violations: report.violations,
        entity_count: report.entity_count,
        stats,
    })
}
