use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aetheria_math::Tick;

use super::*;
use crate::events::TickPhase;

fn step_clock(step_us: u64) -> impl FnMut() -> u64 + Send + 'static {
    let mut t = 0u64;
    move || {
        let cur = t;
        t = t.saturating_add(step_us);
        cur
    }
}

#[test]
fn percentile_calculation_nearest_rank() {
    assert_eq!(percentile_sorted_us(&[], 50), 0);
    assert_eq!(percentile_sorted_us(&[42], 50), 42);
    assert_eq!(percentile_sorted_us(&[42], 99), 42);

    let samples: Vec<u64> = (1..=100).collect();
    assert_eq!(percentile_sorted_us(&samples, 50), 50);
    assert_eq!(percentile_sorted_us(&samples, 95), 95);
    assert_eq!(percentile_sorted_us(&samples, 99), 99);
    assert_eq!(percentile_sorted_us(&samples, 100), 100);

    let mut p = Profiler::new(|| 0);
    for &d in &[40u64, 10, 30, 20] {
        p.record_sim_phase(TickPhase::PhysicsStep, Tick::new(0), 0, d);
    }
    let summary = p.summary();
    let phys = summary.phase("PhysicsStep").expect("PhysicsStep summary");
    assert_eq!(phys.count, 4);
    assert_eq!(phys.min_us, 10);
    assert_eq!(phys.p50_us, 20);
    assert_eq!(phys.p95_us, 40);
    assert_eq!(phys.p99_us, 40);
    assert_eq!(phys.max_us, 40);
    assert_eq!(phys.total_us, 100);
}

#[test]
fn disabled_profiler_does_not_call_clock_or_record() {
    let calls = Arc::new(AtomicU64::new(0));
    let calls_ref = Arc::clone(&calls);
    let mut p = Profiler::new(move || calls_ref.fetch_add(1, Ordering::Relaxed));
    p.set_enabled(false);

    let out = p.measure_span(
        "InputIngest",
        ProfileCategory::Sim,
        Some(0),
        None,
        None,
        || 7,
    );
    assert_eq!(out, 7);
    p.record_sim_phase(TickPhase::PhysicsStep, Tick::new(1), 0, 50);
    p.record_render_pass("scene_hdr_pass", 0, 0, 100);
    p.record_audio_mix("audio_mix", 0, 0, 20);
    p.record_rollback_depth(Tick::new(2), 5, 0, 80);
    p.record_counter("rollback_depth", ProfileCategory::Rollback, 5, Some(2));

    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert!(p.spans().is_empty());
    assert!(p.counters().is_empty());
    assert_eq!(p.max_rollback_depth(), 0);
}

#[test]
fn chrome_trace_json_structure_and_categories() {
    let mut p = Profiler::new(step_clock(10));
    for phase in CANONICAL_TICK_PHASES {
        p.measure_span(
            tick_phase_name(phase),
            ProfileCategory::Sim,
            Some(3),
            None,
            None,
            || {},
        );
    }
    p.record_render_pass("scene_hdr_pass", 1, 200, 350);
    p.record_audio_mix("kira_mix", 1, 360, 390);
    p.record_rollback_depth(Tick::new(3), 4, 400, 520);

    let json = p.export_chrome_trace_json().expect("chrome trace json");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
    assert_eq!(parsed["displayTimeUnit"], "us");

    let events = parsed["traceEvents"].as_array().expect("traceEvents array");
    // 5 metadata + 7 sim + 1 render + 1 audio + 1 rollback span + 1 rollback counter = 16
    assert_eq!(events.len(), 16);

    let span_events: Vec<&serde_json::Value> = events.iter().filter(|e| e["ph"] == "X").collect();
    assert_eq!(span_events.len(), 10);
    for ev in &span_events {
        assert!(ev["name"].is_string());
        assert!(ev["cat"].is_string());
        assert!(ev["ts"].is_u64());
        assert!(ev["dur"].is_u64());
        assert_eq!(ev["pid"], DEFAULT_TRACE_PID);
        assert!(ev["tid"].is_u64());
    }

    let counter_events: Vec<&serde_json::Value> =
        events.iter().filter(|e| e["ph"] == "C").collect();
    assert_eq!(counter_events.len(), 1);
    assert_eq!(counter_events[0]["name"], "rollback_depth");
    assert_eq!(counter_events[0]["args"]["rollback_depth"], 4);

    let summary_json = p.summary().to_json().expect("summary json");
    let summary: ProfileSummary = serde_json::from_str(&summary_json).expect("summary roundtrip");
    assert_eq!(summary.total_spans, 10);
    assert_eq!(summary.total_counters, 1);
    assert_eq!(summary.max_rollback_depth, 4);
    assert_eq!(summary.phase("InputIngest").map(|s| s.p50_us), Some(10));
    assert_eq!(summary.phase("scene_hdr_pass").map(|s| s.p50_us), Some(150));
    assert_eq!(summary.phase("kira_mix").map(|s| s.p50_us), Some(30));
    assert_eq!(
        summary.phase("rollback_replay").map(|s| s.max_us),
        Some(120)
    );
}

#[test]
fn max_spans_cap_and_merge() {
    let mut a = Profiler::new(|| 0).with_max_spans(Some(2));
    a.record_sim_phase(TickPhase::InputIngest, Tick::new(0), 0, 5);
    a.record_sim_phase(TickPhase::ScriptPreStep, Tick::new(0), 5, 15);
    a.record_sim_phase(TickPhase::GameplayIntent, Tick::new(0), 15, 30);
    assert_eq!(a.spans().len(), 2);

    let mut b = Profiler::new(|| 0);
    b.record_render_pass("post_tonemap_pass", 0, 0, 40);
    b.record_rollback_depth(Tick::new(5), 3, 40, 100);

    let mut merged = Profiler::new(|| 0);
    merged.merge(&a);
    merged.merge(&b);
    assert_eq!(merged.spans().len(), 4);
    assert_eq!(merged.counters().len(), 1);
    assert_eq!(merged.max_rollback_depth(), 3);
}
