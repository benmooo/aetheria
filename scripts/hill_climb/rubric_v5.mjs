import { EXPECTED_WASM_CHECK_CRATES, TARGET_LOC } from "./constants.mjs";
import { check, exists } from "./scanner.mjs";

export function evaluateRubricV5(ctx) {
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
      "qa5.v4_invariants",
      `Preserve v4 summit hygiene (0 prod/script files > ${TARGET_LOC} LOC, 0 boundary/dep violations, crate docs, wasm-check synced)`,
      10.0,
      modularClean && wasmCheckSync,
      "Keep all Rust prod, TS prod, and scripts <= 600 LOC with clean boundaries, manifest, crate docs, and synced wasm-check",
    ),
  ];

  const p2Checks = [
    check(
      "core5.asset_pack_vfs",
      "Deterministic content-addressed AssetPack (.apkg), AssetServer & AssetHandle in aetheria-spec + integration tests",
      7.0,
      text.specProd.includes("AssetPack") &&
        text.specProd.includes("AssetServer") &&
        text.specProd.includes("AssetHandle") &&
        text.specTests.includes("AssetPack"),
      "Implement AssetPack, AssetServer, and AssetHandle with hot-reload invalidation in crates/aetheria-spec and add integration tests",
    ),
    check(
      "core5.physics_compound_slopes",
      "Compound collider shape + one-way platform & max_slope handling in KinematicCharacterController2D (aetheria-physics)",
      7.0,
      text.physProd.includes("Compound") &&
        text.physProd.includes("max_slope") &&
        text.physProd.includes("one_way") &&
        text.physTests.includes("Compound") &&
        text.physTests.includes("one_way"),
      "Add Compound collider shape plus max_slope/one_way handling to KinematicCharacterController2D in aetheria-physics with tests",
    ),
    check(
      "core5.crowd_steering_rvo",
      "Deterministic 2D crowd steering / local avoidance (CrowdAgent2D, RvoSolver2D, step_crowd_avoidance) in aetheria-gameplay",
      6.0,
      text.gameplayProd.includes("CrowdAgent2D") &&
        text.gameplayProd.includes("RvoSolver2D") &&
        text.gameplayProd.includes("step_crowd_avoidance") &&
        text.gameplayTests.includes("step_crowd_avoidance"),
      "Implement CrowdAgent2D, RvoSolver2D, and step_crowd_avoidance integrated with NavMesh2D in aetheria-gameplay with tests",
    ),
  ];

  const p3Checks = [
    check(
      "pres5.skeletal_2d_ik",
      "Deterministic 2D skeletal animation & IK (Skeleton2D, Bone2D, TwoBoneIk2D, evaluate_skeleton_2d) in aetheria-render",
      7.0,
      text.renderProd.includes("Skeleton2D") &&
        text.renderProd.includes("Bone2D") &&
        text.renderProd.includes("TwoBoneIk2D") &&
        text.renderProd.includes("evaluate_skeleton_2d") &&
        text.renderTests.includes("evaluate_skeleton_2d"),
      "Implement Skeleton2D, Bone2D, TwoBoneIk2D, and evaluate_skeleton_2d in crates/aetheria-render with tests",
    ),
    check(
      "pres5.material_asset_registry",
      "Data-driven MaterialAsset & ShaderUniformBlock (aetheria-spec) + MaterialRegistry (aetheria-render)",
      6.0,
      text.specProd.includes("MaterialAsset") &&
        text.specProd.includes("ShaderUniformBlock") &&
        text.renderProd.includes("MaterialRegistry") &&
        text.renderTests.includes("MaterialRegistry"),
      "Add MaterialAsset/ShaderUniformBlock in aetheria-spec and MaterialRegistry uniform binding in aetheria-render with tests",
    ),
    check(
      "pres5.interactive_ui_widgets",
      "Stateful ScrollView, TextInput & Slider widgets in aetheria-ui + live ui.inspect command in aetheria-protocol",
      6.0,
      text.uiProd.includes("ScrollView") &&
        text.uiProd.includes("TextInput") &&
        text.uiProd.includes("Slider") &&
        text.protoProd.includes("ui.inspect") &&
        text.uiTests.includes("TextInput"),
      "Add ScrollView, TextInput, and Slider widget state/actions in aetheria-ui and expose ui.inspect in aetheria-protocol with tests",
    ),
    check(
      "pres5.audio_bus_graph_synth",
      "AudioBusGraph (submix/send routing) & deterministic ProceduralSynth in aetheria-audio + integration tests",
      6.0,
      text.audioProd.includes("AudioBusGraph") &&
        text.audioProd.includes("ProceduralSynth") &&
        text.audioTests.includes("AudioBusGraph") &&
        text.audioTests.includes("ProceduralSynth"),
      "Implement AudioBusGraph and zero-asset ProceduralSynth in aetheria-audio with integration tests",
    ),
  ];

  const pcgProd = `${text.specProd}\n${text.gameplayProd}`;
  const protoCliTests = `${text.protocolTests}\n${text.cliTests}`;

  const p4Checks = [
    check(
      "ai5.deterministic_pcg",
      "Deterministic Wfc2D & BspDungeonGenerator + pcg.generate command across protocol & CLI",
      9.0,
      pcgProd.includes("Wfc2D") &&
        pcgProd.includes("BspDungeonGenerator") &&
        text.protoProd.includes("pcg.generate") &&
        protoCliTests.includes("pcg.generate"),
      "Implement Wfc2D and BspDungeonGenerator in aetheria-spec/aetheria-gameplay and expose pcg.generate in protocol/CLI with tests",
    ),
    check(
      "ai5.mcp_root_cause_tools",
      "First-class verify.bisect & verify.branch_compare commands in aetheria-protocol & CLI",
      8.0,
      text.protoProd.includes("verify.bisect") &&
        text.protoProd.includes("verify.branch_compare") &&
        protoCliTests.includes("verify.bisect") &&
        protoCliTests.includes("verify.branch_compare"),
      "Expose verify.bisect and verify.branch_compare in aetheria-protocol and aetheria-cli with integration tests",
    ),
    check(
      "ai5.semantic_scene_patch",
      "Semantic scene.patch command (ScenePatchParams, ScenePatchResult) with dry-run & invariant preflight",
      8.0,
      text.protoProd.includes("scene.patch") &&
        text.protoProd.includes("ScenePatchParams") &&
        text.protoProd.includes("ScenePatchResult") &&
        text.protocolTests.includes("scene.patch"),
      "Implement scene.patch (ScenePatchParams/ScenePatchResult) with dry-run diff preview and preflight in aetheria-protocol with tests",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget5.replay_delta_codec",
      "Compact lossless ReplayDeltaCodec (encode_replay_delta / decode_replay_delta) in aetheria-sim + tests",
      5.0,
      text.simProd.includes("ReplayDeltaCodec") &&
        text.simProd.includes("encode_replay_delta") &&
        text.simProd.includes("decode_replay_delta") &&
        text.simTests.includes("decode_replay_delta"),
      "Implement ReplayDeltaCodec with encode_replay_delta/decode_replay_delta in aetheria-sim and round-trip tests",
    ),
    check(
      "xtarget5.wasm_headroom_68pct",
      "Release WASM gzip budget <= 68% (MAX_WASM_GZIP_BUDGET_PCT) + aetheria-net reconnect_resync_soak test",
      5.0,
      text.verifyWasm.includes("MAX_WASM_GZIP_BUDGET_PCT") &&
        text.verifyWasm.includes("0.68") &&
        text.netTests.includes("reconnect_resync_soak"),
      "Tighten MAX_WASM_GZIP_BUDGET_PCT to 0.68 in scripts/verify_wasm_determinism.mjs and add reconnect_resync_soak in aetheria-net/tests",
    ),
  ];

  const p6Checks = [
    check(
      "ci5.turnkey_apkg_boot_smoke",
      "build_package.rs embeds assets.apkg + headless WASM boot smoke script (scripts/verify_web_bundle_boot.mjs)",
      6.0,
      text.buildPackageProd.includes("assets.apkg") &&
        exists("scripts/verify_web_bundle_boot.mjs") &&
        text.verifyWebBundleBoot.includes("aetheria_step"),
      "Embed assets.apkg in build_package.rs and add scripts/verify_web_bundle_boot.mjs to instantiate and step the packaged WASM bundle",
    ),
    check(
      "ci5.rubric_v5_ci_docs_perf",
      "MIN_RELEASE_TICKS_PER_SEC perf floor, CI runs --rubric 5 --strict-boundaries & docs synced",
      4.0,
      text.blueprintPerfBudgetTest.includes("MIN_RELEASE_TICKS_PER_SEC") &&
        text.ci.includes("--rubric 5 --strict-boundaries") &&
        text.docsRubric.includes("Rubric v5") &&
        text.protoDocs.includes("scene.patch") &&
        text.protoDocs.includes("pcg.generate") &&
        text.docsReadme.includes("Rubric v5"),
      "Add MIN_RELEASE_TICKS_PER_SEC in perf_budget.rs, run --rubric 5 --strict-boundaries in CI, and sync rubric.md, protocol-and-cli.md & docs/README.md",
    ),
  ];

  return [
    { id: 1, name: "Lightweight Modularity & Runtime Hygiene", max: 10.0, checks: p1Checks },
    { id: 2, name: "Production Asset Packs, Compound Physics & Crowd Steering", max: 20.0, checks: p2Checks },
    { id: 3, name: "2D Skeletal Animation, Custom Materials, Interactive UI & Audio Graph", max: 25.0, checks: p3Checks },
    { id: 4, name: "AI-Native PCG, Autonomous Root-Cause MCP & Semantic Scene Patching", max: 25.0, checks: p4Checks },
    { id: 5, name: "Multi-Peer Determinism, Replay Compression & WASM Headroom", max: 10.0, checks: p5Checks },
    { id: 6, name: "Turnkey .apkg Packaging, Headless Boot Smoke & Perf Floor", max: 10.0, checks: p6Checks },
  ];
}
