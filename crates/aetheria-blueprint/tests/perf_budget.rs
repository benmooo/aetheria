//! Snapshot size and tick-stability performance budget gate (`ci3.perf_budget_gate`).

#![allow(clippy::disallowed_types)]

use std::time::Instant;

use aetheria_blueprint::{
    BENCHMARK_LEVEL_ID, BENCHMARK_SEED, build_blueprint_sim, canonical_benchmark_input_script,
};
use aetheria_sim::SimRunner;

/// Maximum allowed serialized snapshot payload size (512 KiB).
pub const SNAPSHOT_MAX_BYTES: usize = 512 * 1024;

/// Generous debug-mode wall-time ceiling for the 600-tick benchmark step (15 s).
pub const BENCHMARK_TICK_BUDGET_MS: u128 = 15_000;

const PERF_BUDGET_TICKS: u64 = 600;

#[test]
fn perf_budget_snapshot_size_and_tick_stability() {
    let mut sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 120, 8)
        .expect("build canonical benchmark sim");
    let script = canonical_benchmark_input_script();

    let start = Instant::now();
    for _ in 0..PERF_BUDGET_TICKS {
        let frames = script.frames_at(sim.tick());
        let report = sim.step(&frames);
        assert!(
            report.violations.is_empty(),
            "unexpected invariant violation at tick {}: {:?}",
            report.tick,
            report.violations
        );
    }
    let elapsed_ms = start.elapsed().as_millis();

    assert!(
        elapsed_ms <= BENCHMARK_TICK_BUDGET_MS,
        "{PERF_BUDGET_TICKS} benchmark ticks took {elapsed_ms} ms, exceeding budget {BENCHMARK_TICK_BUDGET_MS} ms"
    );

    let snap = sim.capture_snapshot().expect("capture benchmark snapshot");
    let snap_bytes = postcard::to_allocvec(&snap).expect("serialize benchmark snapshot");
    assert!(
        snap_bytes.len() <= SNAPSHOT_MAX_BYTES,
        "serialized snapshot size {} bytes exceeds budget {} bytes",
        snap_bytes.len(),
        SNAPSHOT_MAX_BYTES
    );

    let decoded = postcard::from_bytes(&snap_bytes).expect("deserialize benchmark snapshot");
    let mut restored = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 120, 8)
        .expect("build fresh benchmark sim for restore");
    restored
        .restore_snapshot(&decoded)
        .expect("restore serialized snapshot");

    assert_eq!(
        restored.tick(),
        sim.tick(),
        "restored tick must match original tick"
    );
    assert_eq!(
        restored.state_hash().expect("restored hash"),
        sim.state_hash().expect("original hash"),
        "snapshot round-trip state hash must match exactly"
    );
}
