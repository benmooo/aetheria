import { EXPECTED_WASM_CHECK_CRATES, TARGET_LOC } from "./constants.mjs";
import { check, exists } from "./scanner.mjs";

export function evaluateRubricV6(ctx) {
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

  const p1Checks = [
    check(
      "qa6.v5_invariants",
      `Preserve v5 summit hygiene (0 prod/script files > ${TARGET_LOC} LOC, 0 boundary/dep violations, crate docs, wasm-check synced)`,
      10.0,
      modularClean && wasmCheckSync,
      "Keep all Rust prod, TS prod, and scripts <= 600 LOC with clean boundaries, manifest, crate docs, and synced wasm-check",
    ),
  ];

  const p2Checks = [
    check(
      "core6.world_streaming_chunks",
      "Deterministic WorldStreamingRegion, SceneChunk & ChunkStreamer in aetheria-sim + tests",
      7.0,
      text.simProd.includes("WorldStreamingRegion") &&
        text.simProd.includes("SceneChunk") &&
        text.simProd.includes("ChunkStreamer") &&
        text.simTests.includes("ChunkStreamer"),
      "Implement deterministic WorldStreamingRegion, SceneChunk, and ChunkStreamer in crates/aetheria-sim with integration tests",
    ),
    check(
      "core6.visibility_polygon_2d",
      "Deterministic VisibilityPolygon2D, OccluderSegment2D & compute_visibility_2d in aetheria-physics + tests",
      7.0,
      text.physProd.includes("VisibilityPolygon2D") &&
        text.physProd.includes("OccluderSegment2D") &&
        text.physProd.includes("compute_visibility_2d") &&
        text.physTests.includes("compute_visibility_2d"),
      "Implement VisibilityPolygon2D, OccluderSegment2D, and compute_visibility_2d in crates/aetheria-physics with integration tests",
    ),
    check(
      "core6.input_buffer_coyote",
      "Responsive InputBuffer, CoyoteTimer & ActionGesture in aetheria-gameplay + tests",
      6.0,
      text.gameplayProd.includes("InputBuffer") &&
        text.gameplayProd.includes("CoyoteTimer") &&
        text.gameplayProd.includes("ActionGesture") &&
        text.gameplayTests.includes("InputBuffer") &&
        text.gameplayTests.includes("CoyoteTimer"),
      "Implement InputBuffer, CoyoteTimer, and ActionGesture in crates/aetheria-gameplay with integration tests",
    ),
  ];

  const p3Checks = [
    check(
      "pres6.skeletal_blend_tree",
      "Deterministic SkeletonClip2D, SkeletonBlendTree & blend_skeleton_poses in aetheria-render + tests",
      7.0,
      text.renderProd.includes("SkeletonClip2D") &&
        text.renderProd.includes("SkeletonBlendTree") &&
        text.renderProd.includes("blend_skeleton_poses") &&
        text.renderTests.includes("blend_skeleton_poses"),
      "Implement SkeletonClip2D, SkeletonBlendTree, and blend_skeleton_poses in crates/aetheria-render with tests",
    ),
    check(
      "pres6.sprite_atlas_packer",
      "Deterministic SpriteAtlasPacker, AtlasRect & AtlasPage in aetheria-render + tests",
      6.0,
      text.renderProd.includes("SpriteAtlasPacker") &&
        text.renderProd.includes("AtlasRect") &&
        text.renderProd.includes("AtlasPage") &&
        text.renderTests.includes("SpriteAtlasPacker"),
      "Implement deterministic SpriteAtlasPacker, AtlasRect, and AtlasPage in crates/aetheria-render with tests",
    ),
    check(
      "pres6.ui_event_router_toml",
      "UiEventRouter + UiWidgetKind::{ScrollView,TextInput,Slider} TOML support in aetheria-ui + tests",
      6.0,
      text.uiProd.includes("UiEventRouter") &&
        text.uiProd.includes("UiWidgetKind::ScrollView") &&
        text.uiProd.includes("UiWidgetKind::TextInput") &&
        text.uiProd.includes("UiWidgetKind::Slider") &&
        text.uiTests.includes("UiEventRouter"),
      "Wire ScrollView, TextInput, and Slider into UiWidgetKind and implement UiEventRouter in crates/aetheria-ui with tests",
    ),
    check(
      "pres6.audio_live_graph_fx",
      "Live SoftwareMixerBackend::set_bus_graph + AudioEffectChain (ParametricEq, DelayLine) in aetheria-audio + tests",
      6.0,
      text.audioProd.includes("set_bus_graph") &&
        text.audioProd.includes("AudioEffectChain") &&
        text.audioProd.includes("ParametricEq") &&
        text.audioProd.includes("DelayLine") &&
        text.audioTests.includes("set_bus_graph") &&
        text.audioTests.includes("AudioEffectChain"),
      "Wire set_bus_graph into SoftwareMixerBackend and implement AudioEffectChain (ParametricEq, DelayLine) in crates/aetheria-audio with tests",
    ),
  ];

  const protoCliTests = `${text.protocolTests}\n${text.cliTests}`;

  const p4Checks = [
    check(
      "ai6.semantic_world_graph",
      "SemanticWorldGraph & WorldGraphEdge in aetheria-perception + perceive.graph in protocol/CLI",
      9.0,
      text.percProd.includes("SemanticWorldGraph") &&
        text.percProd.includes("WorldGraphEdge") &&
        text.protoProd.includes("perceive.graph") &&
        protoCliTests.includes("perceive.graph"),
      "Implement SemanticWorldGraph and WorldGraphEdge in crates/aetheria-perception and expose perceive.graph in protocol/CLI with tests",
    ),
    check(
      "ai6.behavior_tree_goap",
      "Deterministic BehaviorTree (BtNode, BtTrace) & GoapPlanner in aetheria-gameplay + tests",
      8.0,
      text.gameplayProd.includes("BehaviorTree") &&
        text.gameplayProd.includes("BtNode") &&
        text.gameplayProd.includes("BtTrace") &&
        text.gameplayProd.includes("GoapPlanner") &&
        text.gameplayTests.includes("BehaviorTree") &&
        text.gameplayTests.includes("GoapPlanner"),
      "Implement BehaviorTree/BtNode/BtTrace and GoapPlanner in crates/aetheria-gameplay with integration tests",
    ),
    check(
      "ai6.autonomous_repair_loop",
      "AutoRepairEngine & RepairProposal in aetheria-verify + verify.auto_repair in protocol/CLI",
      8.0,
      text.verifyProd.includes("AutoRepairEngine") &&
        text.verifyProd.includes("RepairProposal") &&
        text.protoProd.includes("verify.auto_repair") &&
        protoCliTests.includes("verify.auto_repair"),
      "Implement AutoRepairEngine and RepairProposal in crates/aetheria-verify and expose verify.auto_repair in protocol/CLI with tests",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget6.net_delta_and_4peer",
      "NetSnapshotDelta (encode_snapshot_delta / decode_snapshot_delta) + four_peer_rollback_soak in aetheria-net",
      5.0,
      text.netProd.includes("NetSnapshotDelta") &&
        text.netProd.includes("encode_snapshot_delta") &&
        text.netProd.includes("decode_snapshot_delta") &&
        text.netTests.includes("four_peer_rollback_soak"),
      "Implement NetSnapshotDelta with encode_snapshot_delta/decode_snapshot_delta in aetheria-net and add four_peer_rollback_soak test",
    ),
    check(
      "xtarget6.wasm_apkg_loader",
      "In-WASM aetheria_load_apkg export wired in runtime.js & verify_web_bundle_boot.mjs under <= 68% budget",
      5.0,
      text.wasmProd.includes("aetheria_load_apkg") &&
        text.buildPackageProd.includes("aetheria_load_apkg") &&
        text.verifyWebBundleBoot.includes("aetheria_load_apkg") &&
        text.verifyWasm.includes("MAX_WASM_GZIP_BUDGET_RATIO"),
      "Add aetheria_load_apkg export to aetheria-wasm, invoke it from runtime.js in build_package.rs, and verify it in verify_web_bundle_boot.mjs",
    ),
  ];

  const p6Checks = [
    check(
      "ci6.desktop_bundle_smoke",
      "Desktop turnkey launcher artifact + scripts/verify_desktop_bundle.mjs smoke verification",
      5.0,
      exists("scripts/verify_desktop_bundle.mjs") &&
        text.verifyDesktopBundle.includes("assets.apkg") &&
        text.verifyDesktopBundle.includes("release_manifest.json") &&
        text.buildPackageProd.includes("launcher") &&
        text.cliTests.includes("launcher"),
      "Emit desktop launcher artifact in build_package.rs with CLI test and add scripts/verify_desktop_bundle.mjs verifying assets.apkg and release_manifest.json",
    ),
    check(
      "ci6.rubric_v6_ci_docs_perf",
      "Stricter 2,000 ticks/s release perf floor, CI runs --rubric 6 & verify_desktop_bundle.mjs & docs synced",
      5.0,
      (text.blueprintPerfBudgetTest.includes("2_000.0") ||
        text.blueprintPerfBudgetTest.includes("2000.0")) &&
        text.ci.includes("--rubric 6 --strict-boundaries") &&
        text.ci.includes("verify_desktop_bundle.mjs") &&
        text.docsRubric.includes("Rubric v6") &&
        text.protoDocs.includes("perceive.graph") &&
        text.protoDocs.includes("verify.auto_repair") &&
        text.docsReadme.includes("Rubric v6"),
      "Raise MIN_RELEASE_TICKS_PER_SEC to 2_000.0, run --rubric 6 --strict-boundaries & verify_desktop_bundle.mjs in CI, and sync rubric.md, protocol-and-cli.md & docs/README.md",
    ),
  ];

  return [
    { id: 1, name: "Lightweight Modularity & Runtime Hygiene", max: 10.0, checks: p1Checks },
    { id: 2, name: "World Streaming, 2D Visibility/LOS & Responsive Input Buffering", max: 20.0, checks: p2Checks },
    { id: 3, name: "Skeletal Pose Blending, Sprite Atlas Packing, Live UI Router & Audio FX", max: 25.0, checks: p3Checks },
    { id: 4, name: "Semantic World Graph, Behavior Trees/GOAP & Autonomous Repair Loop", max: 25.0, checks: p4Checks },
    { id: 5, name: "4-Peer Rollback Delta Snapshots & In-WASM .apkg Loading", max: 10.0, checks: p5Checks },
    { id: 6, name: "Desktop Turnkey Smoke, Stricter Perf Floor & Rubric v6 CI/Docs", max: 10.0, checks: p6Checks },
  ];
}
