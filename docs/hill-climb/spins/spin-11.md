# Spin 11 — Rubric v4 Baseline

- **Rubric Version:** `v4`
- **Recorded:** `2026-12-27T03:10:14.390Z`
- **Score:** **10.00 / 100.00** (baseline)
- **Summary:** Spin 11: promote Rubric v4 (Integration, Performance & Live-Loop Reality) and trim release WASM gzip size to 65.6% (< 70%)

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Lightweight Modularity & Runtime Reachability | 5.00 | 15.00 | — |
| P2. Unified Runtime & 2D Authoring DX | 0.00 | 20.00 | — |
| P3. Live Presentation, Text Shaping & Audio Streaming | 0.00 | 20.00 | — |
| P4. Live AI-Native Loop & Hot-Reload Daemon | 0.00 | 25.00 | — |
| P5. Real-World Networking & WASM Headroom | 5.00 | 10.00 | — |
| P6. Benchmarks, Turnkey Packaging & Native CI | 0.00 | 10.00 | — |

## Project QA Snapshot

- Production files scanned: **375**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-audio/src/mixer/mixer_impl.rs` (599 LOC)

## Top Ranked Next-Spin Queue

- **+9.00 pts** `[P4] ai4.mcp_agent_eval` — Implement McpAgentEvalHarness/run_mcp_agent_eval in aetheria-verify and expose `bench mcp-eval` in aetheria-cli
- **+8.00 pts** `[P4] ai4.counterfactual_trace_ui` — Add CounterfactualTracePanel, worldTrace/compareReplayBranches in daemonClient, and counterfactual slice.compare support
- **+8.00 pts** `[P4] ai4.hot_reload_watcher` — Implement SpecWatcher and run_daemon_with_watcher in aetheria-cli wired with SpecHotReloader
- **+7.00 pts** `[P1] qa4.runtime_wiring_no_orphans` — Wire RenderSortKey, ColorGradingConfig, ScreenTransition, TilemapBatcher, MixerSnapshot, SystemSchedule, SceneHierarchy, and SensorZone into runtime paths
- **+7.00 pts** `[P3] pres4.render_pipeline_wired` — Wire ColorGradingConfig, ScreenTransition, RenderSortKey/sort_and_batch_draws, and TilemapBatcher into WgpuRenderBackend, WebGpuPresenter, and PlayerRuntime
- **+6.00 pts** `[P2] core4.engine_app_lifecycle` — Implement EngineApp, EnginePlugin, and EngineAppBuilder in crates/aetheria-sim/src/app.rs with integration tests
