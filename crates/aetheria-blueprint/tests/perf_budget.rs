//! Snapshot size, CPU p95/p99 tick-latency, and stability performance budget gate
//! (`ci3.perf_budget_gate` + `ci4.cpu_gpu_benchmarks`).

#![allow(clippy::disallowed_types)]

use std::time::Instant;

use aetheria_blueprint::{
    BENCHMARK_LEVEL_ID, BENCHMARK_SEED, build_blueprint_sim, canonical_benchmark_input_script,
};
use aetheria_sim::{SimRunner, percentile_sorted_us};

/// Maximum allowed serialized snapshot payload size (512 KiB).
pub const SNAPSHOT_MAX_BYTES: usize = 512 * 1024;

/// Generous debug-mode wall-time ceiling for the 600-tick benchmark step (15 s).
pub const BENCHMARK_TICK_BUDGET_MS: u128 = 15_000;

/// Debug-safe p95 per-tick CPU budget (50 ms).
pub const TICK_P95_BUDGET_US: u64 = 50_000;

/// Debug-safe p99 per-tick CPU budget (100 ms).
pub const TICK_P99_BUDGET_US: u64 = 100_000;

/// Release-mode throughput floor for the 600-tick benchmark (ticks per second).
pub const MIN_RELEASE_TICKS_PER_SEC: f64 = 2_000.0;

const PERF_BUDGET_TICKS: u64 = 600;

#[test]
fn perf_budget_snapshot_size_and_tick_stability() {
    let mut sim = build_blueprint_sim(BENCHMARK_LEVEL_ID, BENCHMARK_SEED, 120, 8)
        .expect("build canonical benchmark sim");
    let script = canonical_benchmark_input_script();

    let mut tick_us: Vec<u64> = Vec::with_capacity(PERF_BUDGET_TICKS as usize);
    let start = Instant::now();
    for _ in 0..PERF_BUDGET_TICKS {
        let frames = script.frames_at(sim.tick());
        let t0 = Instant::now();
        let report = sim.step(&frames);
        let dt_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
        tick_us.push(dt_us);
        assert!(
            report.violations.is_empty(),
            "unexpected invariant violation at tick {}: {:?}",
            report.tick,
            report.violations
        );
    }
    let elapsed = start.elapsed();
    let elapsed_ms = elapsed.as_millis();
    let ticks_per_sec = PERF_BUDGET_TICKS as f64 / elapsed.as_secs_f64().max(f64::EPSILON);

    tick_us.sort_unstable();
    let p50_us = percentile_sorted_us(&tick_us, 50);
    let p95_us = percentile_sorted_us(&tick_us, 95);
    let p99_us = percentile_sorted_us(&tick_us, 99);
    eprintln!(
        "bench-cpu: {PERF_BUDGET_TICKS} ticks | total={elapsed_ms}ms | {ticks_per_sec:.1} ticks/s | p50={p50_us}us | p95={p95_us}us | p99={p99_us}us"
    );

    assert!(
        elapsed_ms <= BENCHMARK_TICK_BUDGET_MS,
        "{PERF_BUDGET_TICKS} benchmark ticks took {elapsed_ms} ms, exceeding budget {BENCHMARK_TICK_BUDGET_MS} ms"
    );
    if !cfg!(debug_assertions) {
        assert!(
            ticks_per_sec >= MIN_RELEASE_TICKS_PER_SEC,
            "release throughput {ticks_per_sec:.1} ticks/s is below floor {MIN_RELEASE_TICKS_PER_SEC} ticks/s"
        );
    }
    assert!(
        p95_us <= TICK_P95_BUDGET_US,
        "tick p95={p95_us}us exceeds budget {TICK_P95_BUDGET_US}us"
    );
    assert!(
        p99_us <= TICK_P99_BUDGET_US,
        "tick p99={p99_us}us exceeds budget {TICK_P99_BUDGET_US}us"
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
