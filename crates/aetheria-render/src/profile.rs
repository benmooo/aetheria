//! Opt-in render-pass profiler hooks reusing [`aetheria_sim::Profiler`] (ADR-0012 §4.2).
//!
//! Records CPU-side pass-encoding spans for the canonical 7-pass DAG without requiring
//! optional GPU timestamp query features, staying `wasm32`-compatible and zero-overhead
//! when disabled.

pub use aetheria_sim::{
    CANONICAL_TICK_PHASES, ChromeTrace, ChromeTraceEvent, DEFAULT_TRACE_PID, PhasePercentiles,
    ProfileCategory, ProfileCounter, ProfileSpan, ProfileSummary, Profiler, percentile_sorted_us,
    tick_phase_name,
};

/// Canonical 7-pass render DAG names in execution order (ADR-0008 / ADR-0009).
pub const CANONICAL_RENDER_PASSES: [&str; 7] = [
    "scene_hdr_pass",
    "lighting_2d_pass",
    "bloom_downsample_pass",
    "bloom_upsample_pass",
    "post_tonemap_pass",
    "particle_pass",
    "overlay_debug_pass",
];

/// Zero-overhead opt-in profiler wrapper attached to render backends.
#[derive(Debug, Default)]
pub struct RenderProfiler {
    inner: Option<Profiler>,
}

impl RenderProfiler {
    /// Creates a disabled [`RenderProfiler`] with zero runtime overhead.
    #[must_use]
    pub const fn disabled() -> Self {
        Self { inner: None }
    }

    /// Wraps an existing [`Profiler`] instance.
    #[must_use]
    pub const fn from_profiler(profiler: Profiler) -> Self {
        Self {
            inner: Some(profiler),
        }
    }

    /// Creates an enabled [`RenderProfiler`] backed by an injected monotonic microsecond clock.
    #[must_use]
    pub fn with_clock(clock: impl FnMut() -> u64 + Send + 'static) -> Self {
        Self {
            inner: Some(Profiler::new(clock)),
        }
    }

    /// Creates an enabled [`RenderProfiler`] using `std::time::Instant` on non-`wasm32` targets.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_native_clock() -> Self {
        let origin = std::time::Instant::now();
        Self::with_clock(move || u64::try_from(origin.elapsed().as_micros()).unwrap_or(u64::MAX))
    }

    /// Returns `true` when profiling is attached and enabled.
    #[inline]
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.inner.as_ref().is_some_and(Profiler::is_enabled)
    }

    /// Returns a shared reference to the inner [`Profiler`], if attached.
    #[inline]
    #[must_use]
    pub const fn profiler(&self) -> Option<&Profiler> {
        self.inner.as_ref()
    }

    /// Returns a mutable reference to the inner [`Profiler`], if attached.
    #[inline]
    pub fn profiler_mut(&mut self) -> Option<&mut Profiler> {
        self.inner.as_mut()
    }

    /// Detaches and returns the inner [`Profiler`], leaving this wrapper disabled.
    pub fn take_profiler(&mut self) -> Option<Profiler> {
        self.inner.take()
    }

    /// Begins timing a render pass; returns `None` immediately when disabled.
    #[inline]
    pub fn begin_pass(&mut self) -> Option<u64> {
        let prof = self.inner.as_mut()?;
        if !prof.is_enabled() {
            return None;
        }
        Some(prof.now_us())
    }

    /// Finishes timing a render pass started by [`Self::begin_pass`].
    #[inline]
    pub fn end_pass(&mut self, pass_name: &str, frame: u64, start_us: Option<u64>) {
        let Some(start) = start_us else {
            return;
        };
        if let Some(prof) = self.inner.as_mut()
            && prof.is_enabled()
        {
            let end = prof.now_us();
            prof.record_render_pass(pass_name, frame, start, end);
        }
    }

    /// Measures `f` as a named render-graph pass; calls `f` directly when disabled.
    #[inline]
    pub fn measure_pass<R>(&mut self, pass_name: &str, frame: u64, f: impl FnOnce() -> R) -> R {
        let start = self.begin_pass();
        let result = f();
        self.end_pass(pass_name, frame, start);
        result
    }

    /// Records a render-pass span with explicit microsecond timestamps.
    pub fn record_pass(&mut self, pass_name: &str, frame: u64, start_us: u64, end_us: u64) {
        if let Some(prof) = self.inner.as_mut() {
            prof.record_render_pass(pass_name, frame, start_us, end_us);
        }
    }

    /// Computes a percentile summary when a profiler is attached.
    #[must_use]
    pub fn summary(&self) -> Option<ProfileSummary> {
        self.inner.as_ref().map(Profiler::summary)
    }

    /// Exports Chrome Trace JSON (`*.trace.json`) when a profiler is attached.
    #[must_use]
    pub fn export_chrome_trace_json(&self) -> Option<String> {
        self.inner
            .as_ref()
            .and_then(|p| p.export_chrome_trace_json().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_render_profiler_is_noop() {
        let mut rp = RenderProfiler::disabled();
        assert!(!rp.is_enabled());
        assert_eq!(rp.begin_pass(), None);
        let out = rp.measure_pass("scene_hdr_pass", 0, || 123);
        assert_eq!(out, 123);
        rp.end_pass("scene_hdr_pass", 0, None);
        assert!(rp.summary().is_none());
        assert!(rp.export_chrome_trace_json().is_none());
    }

    #[test]
    fn enabled_render_profiler_records_canonical_passes() {
        let mut t = 0u64;
        let mut rp = RenderProfiler::with_clock(move || {
            let cur = t;
            t = t.saturating_add(25);
            cur
        });
        assert!(rp.is_enabled());

        for pass in CANONICAL_RENDER_PASSES {
            rp.measure_pass(pass, 7, || {});
        }

        let summary = rp.summary().expect("summary");
        assert_eq!(summary.total_spans, 7);
        for pass in CANONICAL_RENDER_PASSES {
            let entry = summary.phase(pass).expect("pass entry");
            assert_eq!(entry.category, ProfileCategory::Render);
            assert_eq!(entry.count, 1);
            assert_eq!(entry.p50_us, 25);
        }

        let json = rp.export_chrome_trace_json().expect("trace json");
        assert!(json.contains("scene_hdr_pass"));
        assert!(json.contains("overlay_debug_pass"));
        assert!(json.contains("\"displayTimeUnit\":\"us\""));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn native_clock_profiler_runs_cleanly() {
        let mut rp = RenderProfiler::with_native_clock();
        rp.measure_pass("scene_hdr_pass", 0, || {});
        let summary = rp.summary().expect("summary");
        assert_eq!(summary.total_spans, 1);
    }
}
