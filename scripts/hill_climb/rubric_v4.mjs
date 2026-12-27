import { EXPECTED_WASM_CHECK_CRATES, TARGET_LOC } from "./constants.mjs";
import { check, exists } from "./scanner.mjs";

export function evaluateRubricV4(ctx) {
  const {
    overTargetFiles,
    scriptsOverTarget,
    boundaryViolations,
    unusedWsDeps,
    cratesMissingDocs,
    text,
  } = ctx;

  const modularClean =
    overTargetFiles.length === 0 &&
    scriptsOverTarget.length === 0 &&
    boundaryViolations.length === 0 &&
    unusedWsDeps.length === 0 &&
    cratesMissingDocs.length === 0;

  const wasmCheckLine =
    text.cargoCfg.split(/\r?\n/).find((l) => l.trim().startsWith("wasm-check")) ?? "";
  const wasmCheckSync =
    EXPECTED_WASM_CHECK_CRATES.includes("aetheria-guest-sdk") &&
    EXPECTED_WASM_CHECK_CRATES.every((c) => wasmCheckLine.includes(`-p ${c}`));

  const sortWired =
    (text.renderWgpuProd.includes("RenderSortKey") ||
      text.renderWgpuProd.includes("sort_and_batch_draws") ||
      text.renderSceneProd.includes("RenderSortKey") ||
      text.renderSceneProd.includes("sort_and_batch_draws")) &&
    (text.viewerPresenterPack.includes("RenderSortKey") ||
      text.viewerPresenterPack.includes("sort_and_batch_draws") ||
      text.viewerPresenterCore.includes("RenderSortKey") ||
      text.viewerPresenterCore.includes("sort_and_batch_draws"));

  const gradingTransitionWired =
    text.renderWgpuProd.includes("ColorGradingConfig") &&
    text.renderWgpuProd.includes("ScreenTransition") &&
    (text.viewerPresenterPack.includes("ColorGradingConfig") ||
      text.viewerPresenterCore.includes("ColorGradingConfig")) &&
    (text.viewerPresenterPack.includes("ScreenTransition") ||
      text.viewerPresenterCore.includes("ScreenTransition")) &&
    text.playerRuntimeProd.includes("ColorGradingConfig") &&
    text.playerRuntimeProd.includes("ScreenTransition");

  const tilemapWired =
    (text.renderWgpuProd.includes("TilemapBatcher") ||
      text.renderSceneProd.includes("TilemapBatcher")) &&
    text.playerRuntimeProd.includes("TilemapBatcher");

  const mixerSnapshotsWired =
    text.playerRuntimeProd.includes("MixerSnapshot") &&
    text.playerRuntimeProd.includes("AudioBusSnapshotBlend");

  const scheduleHierarchyWired =
    (text.simAppProd.includes("EngineApp") || text.simProd.includes("EngineApp")) &&
    (text.simAppProd.includes("SystemSchedule") || text.simProd.includes("SystemSchedule")) &&
    (text.simAppProd.includes("SceneHierarchy") || text.simProd.includes("SceneHierarchy"));

  const sensorWired =
    text.simProd.includes("SensorZone") || text.physRapierProd.includes("SensorZone");

  const noOrphans =
    sortWired &&
    gradingTransitionWired &&
    tilemapWired &&
    mixerSnapshotsWired &&
    scheduleHierarchyWired &&
    sensorWired;

  const p1Checks = [
    check(
      "qa4.modular_clean",
      `Zero prod/script files > ${TARGET_LOC} LOC, 0 boundary violations, 0 unused ws deps, 0 missing crate docs`,
      5.0,
      modularClean,
      "Keep all Rust prod, TS prod, and scripts <= 600 LOC with clean boundaries, manifest, and crate docs",
    ),
    check(
      "qa4.wasm_check_sync",
      ".cargo/config.toml wasm-check covers all EXPECTED_WASM_CHECK_CRATES (including aetheria-guest-sdk)",
      3.0,
      wasmCheckSync,
      "Add aetheria-guest-sdk to EXPECTED_WASM_CHECK_CRATES and .cargo/config.toml wasm-check",
    ),
    check(
      "qa4.runtime_wiring_no_orphans",
      "Spin 6-10 modules wired into production runtime paths (render/viewer/player/sim/physics)",
      7.0,
      noOrphans,
      "Wire RenderSortKey, ColorGradingConfig, ScreenTransition, TilemapBatcher, MixerSnapshot, SystemSchedule, SceneHierarchy, and SensorZone into runtime paths",
    ),
  ];

  const p2Checks = [
    check(
      "core4.engine_app_lifecycle",
      "EngineApp, EnginePlugin, EngineAppBuilder, SystemSchedule, SceneHierarchy, SensorZone, EventBus in aetheria-sim",
      6.0,
      text.simProd.includes("EngineApp") &&
        text.simProd.includes("EnginePlugin") &&
        text.simProd.includes("EngineAppBuilder") &&
        text.simProd.includes("SystemSchedule") &&
        text.simProd.includes("SceneHierarchy") &&
        text.simProd.includes("SensorZone") &&
        text.simProd.includes("EventBus") &&
        text.simTests.includes("EngineApp"),
      "Implement EngineApp, EnginePlugin, and EngineAppBuilder in crates/aetheria-sim/src/app.rs with integration tests",
    ),
    check(
      "core4.navmesh_2d",
      "NavMesh2D, NavPolygon, and find_navmesh_path in aetheria-gameplay",
      5.0,
      text.gameplayProd.includes("NavMesh2D") &&
        text.gameplayProd.includes("NavPolygon") &&
        text.gameplayProd.includes("find_navmesh_path") &&
        text.gameplayTests.includes("find_navmesh_path"),
      "Implement deterministic NavMesh2D, NavPolygon, and find_navmesh_path in aetheria-gameplay",
    ),
    check(
      "core4.physics_ccd_toggle",
      "set_ccd_enabled & is_ccd_enabled in aetheria-physics + ccd_toggle integration test",
      4.0,
      text.physProd.includes("set_ccd_enabled") &&
        text.physProd.includes("is_ccd_enabled") &&
        exists("crates/aetheria-physics/tests/ccd_toggle.rs") &&
        text.physTests.includes("set_ccd_enabled") &&
        text.physTests.includes("is_ccd_enabled"),
      "Add set_ccd_enabled/is_ccd_enabled to PhysicsBackend/Rapier2dBackend and crates/aetheria-physics/tests/ccd_toggle.rs",
    ),
    check(
      "core4.guest_sdk",
      "crates/aetheria-guest-sdk (GuestPlugin, GuestHost, define_guest_plugin) + ScriptHostApi kv_get/kv_set",
      5.0,
      exists("crates/aetheria-guest-sdk/src/lib.rs") &&
        text.guestSdk.includes("GuestPlugin") &&
        text.guestSdk.includes("GuestHost") &&
        text.guestSdk.includes("define_guest_plugin") &&
        text.scriptProd.includes("fn kv_get") &&
        text.scriptProd.includes("fn kv_set"),
      "Create crates/aetheria-guest-sdk and extend ScriptHostApi with kv_get/kv_set",
    ),
  ];

  const renderPipelineWired =
    text.renderWgpuProd.includes("ColorGradingConfig") &&
    text.renderWgpuProd.includes("ScreenTransition") &&
    (text.renderWgpuProd.includes("RenderSortKey") ||
      text.renderWgpuProd.includes("sort_and_batch_draws") ||
      text.renderSceneProd.includes("RenderSortKey") ||
      text.renderSceneProd.includes("sort_and_batch_draws")) &&
    (text.renderWgpuProd.includes("TilemapBatcher") ||
      text.renderSceneProd.includes("TilemapBatcher")) &&
    (text.viewerPresenterPack.includes("ColorGradingConfig") ||
      text.viewerPresenterCore.includes("ColorGradingConfig")) &&
    (text.viewerPresenterPack.includes("ScreenTransition") ||
      text.viewerPresenterCore.includes("ScreenTransition")) &&
    (text.viewerPresenterPack.includes("RenderSortKey") ||
      text.viewerPresenterPack.includes("sort_and_batch_draws") ||
      text.viewerPresenterCore.includes("RenderSortKey") ||
      text.viewerPresenterCore.includes("sort_and_batch_draws")) &&
    (text.viewerPresenterPack.includes("TilemapBatcher") ||
      text.viewerPresenterPack.includes("tile_chunks") ||
      text.viewerPresenterPack.includes("TileChunk")) &&
    text.playerRuntimeProd.includes("ColorGradingConfig") &&
    text.playerRuntimeProd.includes("ScreenTransition") &&
    text.playerRuntimeProd.includes("TilemapBatcher");

  const p3Checks = [
    check(
      "pres4.render_pipeline_wired",
      "ColorGradingConfig, ScreenTransition, RenderSortKey/sort_and_batch_draws & TilemapBatcher wired across render, viewer & player",
      7.0,
      renderPipelineWired,
      "Wire ColorGradingConfig, ScreenTransition, RenderSortKey/sort_and_batch_draws, and TilemapBatcher into WgpuRenderBackend, WebGpuPresenter, and PlayerRuntime",
    ),
    check(
      "pres4.audio_snapshots_wired",
      "MixerSnapshot & AudioBusSnapshotBlend wired in PlayerRuntime and aetheria-audio",
      4.0,
      text.playerRuntimeProd.includes("MixerSnapshot") &&
        text.playerRuntimeProd.includes("AudioBusSnapshotBlend") &&
        text.audioProd.includes("MixerSnapshot") &&
        text.audioProd.includes("AudioBusSnapshotBlend"),
      "Wire MixerSnapshot and AudioBusSnapshotBlend transitions into PlayerRuntime and SoftwareMixerBackend",
    ),
    check(
      "pres4.text_shaping_fallback",
      "TextShaper, ShapedText, GlyphAtlas & FontFallbackChain in aetheria-ui",
      5.0,
      text.uiProd.includes("TextShaper") &&
        text.uiProd.includes("ShapedText") &&
        text.uiProd.includes("GlyphAtlas") &&
        text.uiProd.includes("FontFallbackChain") &&
        text.uiTests.includes("TextShaper"),
      "Implement TextShaper, ShapedText, GlyphAtlas, and FontFallbackChain in aetheria-ui with tests",
    ),
    check(
      "pres4.audio_streaming",
      "StreamingAudioTrack & RingBufferedBgmStream chunked streaming in aetheria-audio",
      4.0,
      text.audioProd.includes("StreamingAudioTrack") &&
        text.audioProd.includes("RingBufferedBgmStream") &&
        text.audioTests.includes("StreamingAudioTrack"),
      "Implement StreamingAudioTrack and RingBufferedBgmStream in aetheria-audio and wire into SoftwareMixerBackend",
    ),
  ];

  const p4Checks = [
    check(
      "ai4.hot_reload_watcher",
      "SpecWatcher & run_daemon_with_watcher wired with SpecHotReloader in aetheria-cli",
      8.0,
      text.cliProd.includes("SpecWatcher") &&
        text.cliProd.includes("run_daemon_with_watcher") &&
        text.cliProd.includes("SpecHotReloader") &&
        text.cliTests.includes("SpecWatcher"),
      "Implement SpecWatcher and run_daemon_with_watcher in aetheria-cli wired with SpecHotReloader",
    ),
    check(
      "ai4.mcp_agent_eval",
      "McpAgentEvalHarness, run_mcp_agent_eval, McpEvalReport (pass_at_1, total_tokens) + CLI mcp-eval",
      9.0,
      text.verifyProd.includes("McpAgentEvalHarness") &&
        text.verifyProd.includes("run_mcp_agent_eval") &&
        text.verifyProd.includes("McpEvalReport") &&
        text.verifyProd.includes("pass_at_1") &&
        text.verifyProd.includes("total_tokens") &&
        text.cliProd.includes("mcp-eval") &&
        text.verifyTests.includes("McpAgentEvalHarness"),
      "Implement McpAgentEvalHarness/run_mcp_agent_eval in aetheria-verify and expose `bench mcp-eval` in aetheria-cli",
    ),
    check(
      "ai4.counterfactual_trace_ui",
      "CounterfactualTracePanel + worldTrace/compareReplayBranches in viewer + ReplayBranchReport in protocol",
      8.0,
      text.viewerComponentsProd.includes("CounterfactualTracePanel") &&
        (text.viewerDaemonClient.includes("worldTrace") ||
          text.viewerDaemonClient.includes("world.trace")) &&
        text.viewerDaemonClient.includes("compareReplayBranches") &&
        text.protoProd.includes("ReplayBranchReport") &&
        (text.viewerTests.includes("CounterfactualTracePanel") ||
          text.viewerTests.includes("compareReplayBranches")),
      "Add CounterfactualTracePanel, worldTrace/compareReplayBranches in daemonClient, and counterfactual slice.compare support",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget4.wasm_headroom_70pct",
      "WASM < 70% gzip budget gate, release LTO in Cargo.toml & aetheria-verify default-features = false in aetheria-wasm",
      5.0,
      text.verifyWasm.includes("MAX_WASM_GZIP_BUDGET_PCT") &&
        (text.verifyWasm.includes("0.70") || text.verifyWasm.includes("70")) &&
        /\[profile\.release\][\s\S]*\blto\s*=/.test(text.rootCargoToml) &&
        /aetheria-verify\s*=\s*\{[^}]*default-features\s*=\s*false/.test(text.wasmCargoToml),
      "Configure release LTO, set aetheria-verify default-features = false in aetheria-wasm, and enforce < 70% gzip budget in verify_wasm_determinism.mjs",
    ),
    check(
      "xtarget4.udp_webrtc_soak",
      "Multi-peer UDP soak + late-join SpectatorSession (Rust) & WebRtcTransport soak (viewer)",
      5.0,
      exists("crates/aetheria-net/tests/udp_webrtc_soak.rs") &&
        text.netUdpWebrtcSoakTest.includes("UdpTransport") &&
        text.netUdpWebrtcSoakTest.includes("RollbackSession") &&
        text.netUdpWebrtcSoakTest.includes("SpectatorSession") &&
        text.netUdpWebrtcSoakTest.includes("SnapshotCatchupFrame") &&
        exists("viewer/src/engine/__tests__/webrtcSoak.test.ts") &&
        text.viewerWebrtcSoakTest.includes("WebRtcTransport") &&
        text.viewerWebrtcSoakTest.includes("SnapshotCatchupFrame"),
      "Add loopback UDP + SpectatorSession soak in crates/aetheria-net/tests/udp_webrtc_soak.rs and WebRtcTransport soak in viewer/src/engine/__tests__/webrtcSoak.test.ts",
    ),
  ];

  const p6Checks = [
    check(
      "ci4.cpu_gpu_benchmarks",
      "CPU p95/p99 tick-budget benchmark + conditional wgpu gpu_bench + bench-cpu/gpu-bench justfile recipes",
      4.0,
      text.blueprintPerfBudgetTest.includes("percentile_sorted_us") &&
        text.blueprintPerfBudgetTest.includes("p95") &&
        text.blueprintPerfBudgetTest.includes("p99") &&
        exists("crates/aetheria-render/tests/gpu_bench.rs") &&
        text.renderGpuBenchTest.includes("WgpuRenderBackend") &&
        text.renderGpuBenchTest.includes("RenderProfiler") &&
        text.just.includes("bench-cpu:") &&
        text.just.includes("gpu-bench:"),
      "Add p95/p99 assertions to perf_budget.rs, create gpu_bench.rs, and add bench-cpu/gpu-bench to justfile",
    ),
    check(
      "ci4.turnkey_web_bundle",
      "Turnkey web bundle (runtime.js, aetheria_create_world, aetheria_step, zero dev chrome) + integration test",
      3.0,
      text.buildPackageProd.includes("runtime.js") &&
        text.buildPackageProd.includes("aetheria_create_world") &&
        text.buildPackageProd.includes("aetheria_step") &&
        (text.cliBuildWebBundleTest.includes("runtime.js") ||
          text.protocolTests.includes("runtime.js")),
      "Emit bootable runtime.js in build_package.rs without dev chrome and add integration test",
    ),
    check(
      "ci4.rubric_v4_ci_docs",
      "CI runs --rubric 4, --rubric 3 & gpu_bench; rubric.md, protocol-and-cli.md & docs/README.md synced",
      3.0,
      text.ci.includes("--rubric 4 --strict-boundaries") &&
        text.ci.includes("--rubric 3 --strict-boundaries") &&
        (text.ci.includes("gpu_bench") || text.ci.includes("gpu-bench")) &&
        text.docsRubric.includes("Rubric v4") &&
        text.protoDocs.includes("mcp-eval") &&
        text.protoDocs.includes("--watch") &&
        text.docsReadme.includes("Rubric v4"),
      "Update .github/workflows/ci.yml (--rubric 4, --rubric 3, gpu_bench) and sync docs/hill-climb/rubric.md, docs/specs/protocol-and-cli.md, docs/README.md",
    ),
  ];

  return [
    { id: 1, name: "Lightweight Modularity & Runtime Reachability", max: 15.0, checks: p1Checks },
    { id: 2, name: "Unified Runtime & 2D Authoring DX", max: 20.0, checks: p2Checks },
    { id: 3, name: "Live Presentation, Text Shaping & Audio Streaming", max: 20.0, checks: p3Checks },
    { id: 4, name: "Live AI-Native Loop & Hot-Reload Daemon", max: 25.0, checks: p4Checks },
    { id: 5, name: "Real-World Networking & WASM Headroom", max: 10.0, checks: p5Checks },
    { id: 6, name: "Benchmarks, Turnkey Packaging & Native CI", max: 10.0, checks: p6Checks },
  ];
}
