import {
  EXCESS_CEILING,
  EXPECTED_WASM_CHECK_CRATES,
  SEVERE_LOC,
  WARN_LOC,
} from "./constants.mjs";
import { check, exists, hasRustModule, hasTsModule, round2 } from "./scanner.mjs";

export function evaluateRubricV1(ctx) {
  const {
    severeFiles,
    overWarnFiles,
    excessLoc,
    singleFileMonolithCrates,
    boundaryViolations,
    unusedWsDeps,
    text,
  } = ctx;

  const p1Checks = [
    {
      id: "qa.severe_monoliths",
      label: `No severe monolith files (> ${SEVERE_LOC} LOC) [currently ${severeFiles.length}]`,
      points: 6.0,
      earned: round2(Math.max(0, 6.0 - severeFiles.length * 0.5)),
      pass: severeFiles.length === 0,
      hint: severeFiles.length
        ? `Split ${severeFiles[0].path} (${severeFiles[0].loc} LOC) into cohesive <= 600 LOC submodules`
        : "Clean",
    },
    {
      id: "qa.warn_bloat",
      label: `No files > ${WARN_LOC} LOC [currently ${overWarnFiles.length}]`,
      points: 4.0,
      earned: round2(Math.max(0, 4.0 - overWarnFiles.length * 0.2)),
      pass: overWarnFiles.length === 0,
      hint: overWarnFiles.length ? `Decompose ${overWarnFiles.length} oversized production files` : "Clean",
    },
    {
      id: "qa.single_file_crates",
      label: `No single-file monolith crates (> ${WARN_LOC} LOC) [currently ${singleFileMonolithCrates.length}]`,
      points: 2.0,
      earned: round2(Math.max(0, 2.0 - singleFileMonolithCrates.length * 1.0)),
      pass: singleFileMonolithCrates.length === 0,
      hint: singleFileMonolithCrates.length
        ? `Split ${singleFileMonolithCrates.map((c) => `${c.crate} (${c.loc} LOC)`).join(", ")}`
        : "Clean",
    },
    {
      id: "qa.excess_loc_budget",
      label: `Excess LOC above ${WARN_LOC} budget [currently ${excessLoc} / ${EXCESS_CEILING}]`,
      points: 2.0,
      earned: round2(Math.max(0, 2.0 * (1 - excessLoc / EXCESS_CEILING))),
      pass: excessLoc === 0,
      hint: excessLoc > 0 ? `Reduce excess LOC above ${WARN_LOC} across largest modules` : "Clean",
    },
    {
      id: "qa.dep_boundaries",
      label: `Unidirectional simulation dependency boundaries [${boundaryViolations.length} violations]`,
      points: 4.0,
      earned: boundaryViolations.length === 0 ? 4.0 : 0.0,
      pass: boundaryViolations.length === 0,
      hint: boundaryViolations.length
        ? `Remove forbidden deps: ${boundaryViolations.map((v) => `${v.crate}->${v.forbiddenDep}`).join(", ")}`
        : "Clean",
    },
    {
      id: "qa.workspace_manifest",
      label: `Clean root Cargo.toml workspace deps [${unusedWsDeps.length} unused]`,
      points: 2.0,
      earned: unusedWsDeps.length === 0 ? 2.0 : 0.0,
      pass: unusedWsDeps.length === 0,
      hint: unusedWsDeps.length ? `Remove unused workspace.dependencies: ${unusedWsDeps.join(", ")}` : "Clean",
    },
  ];

  const p2Checks = [
    check(
      "core.sparse_ecs",
      "Deterministic Sparse-Set ECS + EntityId recycling + SchemaRegistry",
      3.0,
      text.ecs.includes("SparseColumn") &&
        text.ecs.includes("EntityAllocator") &&
        text.ecs.includes("SchemaRegistry"),
      "Implement SparseColumn, EntityAllocator, and SchemaRegistry in aetheria-ecs",
    ),
    check(
      "core.scene_hierarchy",
      "2D Scene Graph / Parent-Child Transform2D propagation (SceneHierarchy)",
      4.0,
      text.ecs.includes("SceneHierarchy") &&
        text.ecs.includes("LocalTransform2D") &&
        text.ecs.includes("GlobalTransform2D") &&
        text.ecs.includes("propagate_transforms"),
      "Add deterministic SceneHierarchy, LocalTransform2D, GlobalTransform2D & propagate_transforms to aetheria-ecs",
    ),
    check(
      "core.change_tracking",
      "Deterministic Component Change Tracking (ChangeTracker / changed_entities_since)",
      3.0,
      text.ecs.includes("ChangeTracker") && text.ecs.includes("changed_entities_since"),
      "Add ChangeTracker with changed_entities_since/removed_entities_since to aetheria-ecs",
    ),
    check(
      "core.event_observer",
      "Typed ECS Event Bus / Observer hooks (ObserverRegistry or EventBus)",
      2.0,
      /\b(ObserverRegistry|EventBus|ComponentObserver)\b/.test(`${text.ecs}\n${text.sim}`),
      "Add a deterministic typed EventBus/ObserverRegistry in aetheria-ecs or aetheria-sim",
    ),
    check(
      "core.physics_queries",
      "Physics raycasts & overlap queries (rapier2d enhanced-determinism)",
      2.0,
      text.phys.includes("fn raycast") && text.phys.includes("fn overlap_shape"),
      "Expose raycast and overlap_shape on PhysicsBackend",
    ),
    check(
      "core.physics_shapecast_joints",
      "Physics shape casts & joints (cast_shape / JointDesc)",
      3.0,
      /\b(cast_shape|shapecast)\b/.test(text.phys) &&
        /\b(JointDesc|add_joint|RevoluteJoint|DistanceJoint)\b/.test(text.phys),
      "Add deterministic shape casts (cast_shape) and 2D joints (JointDesc/add_joint) to aetheria-physics",
    ),
    check(
      "core.sim_runner",
      "Fixed-step runner, snapshot ring buffer & TOML spec compiler",
      3.0,
      text.sim.includes("SimRunner") &&
        text.sim.includes("SnapshotRingBuffer") &&
        text.spec.includes("CompiledProject"),
      "Provide SimRunner, SnapshotRingBuffer, and CompiledProject",
    ),
  ];

  const p3Checks = [
    check(
      "pres.wgpu_graph",
      "7-pass wgpu DAG + Normal2D G-buffer + Bloom + AgX tonemapping",
      4.0,
      text.render.includes("build_canonical_render_graph") &&
        text.render.includes("Normal2D") &&
        text.render.includes("BloomConfig") &&
        text.render.includes("TonemapOperator"),
      "Wire 7-pass DAG, Normal2D G-buffer, BloomConfig, and AgX tonemapping",
    ),
    check(
      "pres.fx_camera_anim",
      "Material FX, CameraRig, Parallax, Trail VFX, Particles & AnimStateMachine",
      4.0,
      text.render.includes("MaterialEffect") &&
        text.render.includes("CameraRig") &&
        text.render.includes("ParallaxStack") &&
        text.render.includes("TrailEmitter") &&
        text.render.includes("ParticleRingBuffer") &&
        text.render.includes("AnimStateMachine"),
      "Complete MaterialEffect, CameraRig, ParallaxStack, TrailEmitter, ParticleRingBuffer, and AnimStateMachine",
    ),
    check(
      "pres.live_presenters",
      "Live winit desktop player + browser WebGPU canvas presenter parity",
      3.0,
      text.player.includes("run_native_window") &&
        text.render.includes("WgpuSurfacePresenter") &&
        hasTsModule("viewer/src/engine/webgpuPresenter"),
      "Keep native winit/wgpu presenter and browser WebGPU presenter in parity",
    ),
    check(
      "pres.audio_dsp",
      "Pure-Rust Audio DSP mixer (biquad, reverb, sidechain) & adaptive music",
      3.0,
      text.audio.includes("SoftwareMixerBackend") &&
        text.audio.includes("BiquadFilter") &&
        text.audio.includes("SchroederReverb") &&
        text.audio.includes("SidechainDucker") &&
        text.audio.includes("AdaptiveMusicController"),
      "Provide pure-Rust DSP mixer and adaptive music controller in aetheria-audio",
    ),
    check(
      "pres.audio_io",
      "Real audio codecs (symphonia), OS output (cpal) & WebAudio backend",
      3.0,
      text.audio.includes("decode_audio_bytes") &&
        text.player.includes("CpalAudioSink") &&
        text.viewer.includes("WebAudioBackend"),
      "Wire symphonia codecs, cpal output, and WebAudioBackend",
    ),
    check(
      "pres.ui_engine",
      "Declarative UI (flex, nine-slice, rich text, focus nav, tweens, bindings)",
      3.0,
      text.ui.includes("NineSliceDef") &&
        text.ui.includes("RichText") &&
        text.ui.includes("UiFocusState") &&
        text.ui.includes("UiTweenDef") &&
        text.ui.includes("UiDataContext"),
      "Complete declarative UI layout, nine-slice, rich text, focus, tweens, and bindings",
    ),
  ];

  const p4Checks = [
    check(
      "ai.determinism_3arch",
      "Bit-exact 3-arch 10k-tick determinism harness (native + wasm32)",
      4.0,
      exists("scripts/canonical_determinism_hashes.json") &&
        exists("scripts/verify_wasm_determinism.mjs") &&
        exists("scripts/compare_determinism_artifacts.mjs"),
      "Maintain canonical hashes and 3-arch comparison scripts",
    ),
    check(
      "ai.timetravel_diff",
      "O(1) rewind & structural tick-to-tick diffing",
      3.0,
      text.ecs.includes("diff_snapshots") &&
        text.ecs.includes("WorldDiff") &&
        text.sim.includes("RewindReport"),
      "Expose rewind and structural snapshot diffing",
    ),
    check(
      "ai.perception_pyramid",
      "3-tier perception pyramid (Tier-0 digest, Tier-1 tiny-skia, Tier-2 wgpu)",
      4.0,
      text.perc.includes("build_semantic_digest") &&
        text.perc.includes("render_frame") &&
        text.render.includes("WgpuRenderBackend"),
      "Maintain Tier-0 digest, Tier-1 CPU raster, and Tier-2 wgpu render backend",
    ),
    check(
      "ai.protocol_surface",
      "Single-source-of-truth Protocol/CLI/Daemon/MCP + JSON Schema 2020-12",
      4.0,
      text.proto.includes("schemars") &&
        hasRustModule("crates/aetheria-cli/src/cli") &&
        hasRustModule("crates/aetheria-cli/src/daemon") &&
        text.cli.includes("mcp"),
      "Keep Protocol registry, CLI, daemon, and MCP synchronized",
    ),
    check(
      "ai.verify_harness",
      "Verification harness (invariants, reachability, bots, ddmin, FeelReport, bench.agent, net_fuzz)",
      5.0,
      hasRustModule("crates/aetheria-verify/src/invariants") &&
        hasRustModule("crates/aetheria-verify/src/reachability") &&
        hasRustModule("crates/aetheria-verify/src/playtest") &&
        hasRustModule("crates/aetheria-verify/src/minimizer") &&
        text.verify.includes("FeelReport") &&
        hasRustModule("crates/aetheria-verify/src/agent_bench") &&
        hasRustModule("crates/aetheria-verify/src/net_fuzz"),
      "Maintain full automated QA verification suite in aetheria-verify",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget.scripting",
      "WIT aetheria:sim@0.2.0 + Wasmtime + fuel/NaN guards + StaticGuestPlugin + JS bridge",
      4.0,
      text.script.includes("StaticGuestPlugin") &&
        text.script.includes("wasmtime") &&
        hasTsModule("viewer/src/engine/scriptBridge") &&
        text.wasm.includes("ScriptCapability"),
      "Maintain cross-target script parity across Wasmtime, StaticGuestPlugin, and JS bridge",
    ),
    check(
      "xtarget.rollback_net",
      "aetheria-net GGPO rollback + SimFaultTransport + UDP + WebRTC bridge",
      3.5,
      text.net.includes("RollbackSession") &&
        text.net.includes("SimFaultTransport") &&
        hasRustModule("crates/aetheria-net/src/udp") &&
        hasTsModule("viewer/src/engine/webrtcTransport"),
      "Maintain rollback netcode across fault simulator, UDP, and WebRTC",
    ),
    check(
      "xtarget.package_profile",
      "build.package + WASM gzip budget + profile.capture Chrome/speedscope trace",
      2.5,
      text.proto.includes("build.package") &&
        text.proto.includes("profile.capture") &&
        text.sim.includes("ChromeTrace"),
      "Maintain release packaging and opt-in profiling trace export",
    ),
  ];

  const wasmCheckLine =
    text.cargoCfg.split(/\r?\n/).find((l) => l.trim().startsWith("wasm-check")) ?? "";
  const missingWasmCheck = EXPECTED_WASM_CHECK_CRATES.filter((c) => !wasmCheckLine.includes(`-p ${c}`));
  const docsHasStaleProposed = text.docsReadme
    .split(/\r?\n/)
    .some(
      (line) =>
        /\|\s*\[(?:RFC-0002|ADR-0009|ADR-0010|ADR-0011|ADR-0012)\]/.test(line) &&
        /\|\s*Proposed\s*\|/.test(line),
    );

  const p6Checks = [
    check(
      "ci.wasm_check_coverage",
      `.cargo/config.toml wasm-check covers all ${EXPECTED_WASM_CHECK_CRATES.length} wasm crates`,
      2.5,
      missingWasmCheck.length === 0,
      missingWasmCheck.length ? `Add to wasm-check: ${missingWasmCheck.join(", ")}` : "Clean",
    ),
    check(
      "ci.qa_boundary_gate",
      "CI runs Project QA strict boundary audit (hill_climb_audit.mjs --strict-boundaries)",
      2.0,
      /hill_climb_audit\.mjs\s+(?:--rubric\s+\d+\s+)?--strict-boundaries/.test(text.ci),
      "Add `node scripts/hill_climb_audit.mjs --strict-boundaries` step to .github/workflows/ci.yml",
    ),
    check(
      "ci.feature_builds",
      "CI checks audio-codecs and native-desktop feature builds",
      2.0,
      text.ci.includes("audio-codecs") && text.ci.includes("native-desktop"),
      "Add audio-codecs test and native-desktop check to .github/workflows/ci.yml",
    ),
    check(
      "ci.h5_h7_tests",
      "CI explicitly tests H5-H7 crates (aetheria-net, aetheria-gameplay, aetheria-verify)",
      1.5,
      text.ci.includes("aetheria-net") &&
        text.ci.includes("aetheria-gameplay") &&
        text.ci.includes("aetheria-verify"),
      "Add explicit test commands for aetheria-net, aetheria-gameplay, and aetheria-verify in ci.yml",
    ),
    check(
      "docs.status_accuracy",
      "docs/README.md marks delivered RFC-0002 & ADR-0009..0012 as Implemented",
      1.0,
      !docsHasStaleProposed && text.docsReadme.includes("Implemented"),
      "Update RFC-0002 and ADR-0009..0012 status from Proposed to Implemented in docs/README.md",
    ),
    check(
      "dx.justfile_recipes",
      "justfile exposes qa, hill-climb, audio-codecs-test, and native-desktop-check",
      1.0,
      text.just.includes("qa:") &&
        text.just.includes("hill-climb:") &&
        text.just.includes("audio-codecs-test:") &&
        text.just.includes("native-desktop-check:"),
      "Add qa, hill-climb, audio-codecs-test, and native-desktop-check recipes to justfile",
    ),
  ];

  return [
    { id: 1, name: "Codebase Elegance & Project QA", max: 20.0, checks: p1Checks },
    { id: 2, name: "Core Engine Architecture & Modern Primitives", max: 20.0, checks: p2Checks },
    { id: 3, name: "Modern 2D Presentation, Audio & UI Engine", max: 20.0, checks: p3Checks },
    { id: 4, name: "AI-Native Superpowers & Agent Ergonomics", max: 20.0, checks: p4Checks },
    { id: 5, name: "Cross-Target Scripting, Rollback Netcode & Packaging", max: 10.0, checks: p5Checks },
    { id: 6, name: "CI, Verification Hygiene & Documentation Accuracy", max: 10.0, checks: p6Checks },
  ];
}
