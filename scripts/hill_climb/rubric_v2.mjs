import { TARGET_LOC } from "./constants.mjs";
import { check, round2 } from "./scanner.mjs";

export function evaluateRubricV2(ctx) {
  const {
    overTargetFiles,
    overWarnFiles,
    singleFileMonolithCrates,
    boundaryViolations,
    unusedWsDeps,
    cratesMissingDocs,
    text,
  } = ctx;

  const p1TargetCapScore = round2(Math.max(0, 8.0 - overTargetFiles.length * 0.5));
  const p1V1CleanPass =
    overWarnFiles.length === 0 &&
    singleFileMonolithCrates.length === 0 &&
    boundaryViolations.length === 0 &&
    unusedWsDeps.length === 0;

  const p1Checks = [
    {
      id: "qa2.target_600_cap",
      label: `All prod files <= ${TARGET_LOC} LOC [currently ${overTargetFiles.length} above ${TARGET_LOC}]`,
      points: 8.0,
      earned: p1TargetCapScore,
      pass: overTargetFiles.length === 0,
      hint: overTargetFiles.length
        ? `Split ${overTargetFiles[0].path} (${overTargetFiles[0].loc} LOC) into <= ${TARGET_LOC} LOC modules`
        : "Clean",
    },
    check(
      "qa2.v1_clean",
      "Zero >800 LOC bloat, 0 single-file monoliths, 0 boundary violations, 0 unused ws deps",
      4.0,
      p1V1CleanPass,
      "Preserve Rubric v1 modularity, boundary, and manifest invariants",
    ),
    check(
      "qa2.crate_docs",
      `Crate-level //! docs on all crates/*/src/lib.rs [${cratesMissingDocs.length} missing]`,
      3.0,
      cratesMissingDocs.length === 0,
      cratesMissingDocs.length ? `Add //! crate docs to: ${cratesMissingDocs.join(", ")}` : "Clean",
    ),
  ];

  const p2Checks = [
    check(
      "core2.ecs_query2",
      "Deterministic multi-component join (World::query2 / Query2) in aetheria-ecs",
      5.0,
      text.ecs.includes("fn query2") && text.ecs.includes("Query2"),
      "Implement deterministic World::query2 / Query2 in aetheria-ecs",
    ),
    check(
      "core2.char_controller",
      "KinematicCharacterController2D + move_and_slide using cast_shape in aetheria-physics",
      5.0,
      text.phys.includes("KinematicCharacterController2D") && text.phys.includes("move_and_slide"),
      "Implement KinematicCharacterController2D with move_and_slide in aetheria-physics",
    ),
    check(
      "core2.joint_motors_limits",
      "JointMotorDesc + set_joint_motor + motor snapshot parity in aetheria-physics",
      5.0,
      text.phys.includes("JointMotorDesc") && text.phys.includes("fn set_joint_motor"),
      "Implement JointMotorDesc and set_joint_motor in aetheria-physics",
    ),
    check(
      "core2.hierarchy_blueprint",
      "Opt-in propagate_scene_hierarchy + SceneHierarchy wired into sim/blueprint",
      5.0,
      (text.sim.includes("propagate_scene_hierarchy") ||
        text.blueprint.includes("propagate_scene_hierarchy")) &&
        text.blueprint.includes("SceneHierarchy"),
      "Wire opt-in propagate_scene_hierarchy + SceneHierarchy in aetheria-sim / aetheria-blueprint",
    ),
  ];

  const p3Checks = [
    check(
      "pres2.normal2d_lighting_parity",
      "NormalPointLight2D diffuse/specular shading parity across wgpu_backend & webgpuPresenter",
      6.0,
      text.render.includes("NormalPointLight2D") && text.viewer.includes("NormalPointLight2D"),
      "Implement NormalPointLight2D shading parity in aetheria-render and viewer/src/engine/webgpuPresenter",
    ),
    check(
      "pres2.tilemap_batcher",
      "TilemapBatcher + cull_tile_chunks chunk culling & atlas batching in aetheria-render",
      5.0,
      text.render.includes("TilemapBatcher") && text.render.includes("cull_tile_chunks"),
      "Implement TilemapBatcher and cull_tile_chunks in aetheria-render",
    ),
    check(
      "pres2.camera_framing",
      "CameraRig::frame_targets + screen_to_world / world_to_screen in aetheria-render",
      4.0,
      text.render.includes("fn frame_targets") &&
        text.render.includes("fn screen_to_world") &&
        text.render.includes("fn world_to_screen"),
      "Implement frame_targets, screen_to_world, and world_to_screen on CameraRig",
    ),
    check(
      "pres2.audio_priority_occlusion",
      "VoicePriority voice stealing + occlusion filter parity in aetheria-audio & webAudioBackend",
      5.0,
      text.audio.includes("VoicePriority") &&
        text.audio.includes("occlusion") &&
        text.viewer.includes("occlusion"),
      "Implement VoicePriority and occlusion filter parity in aetheria-audio and viewer",
    ),
  ];

  const p4Checks = [
    check(
      "ai2.causal_tick_trace",
      "CausalTrace / TickTraceReport + world.trace protocol/CLI/MCP command",
      7.0,
      text.sim.includes("CausalTrace") &&
        text.sim.includes("TickTraceReport") &&
        text.proto.includes("world.trace"),
      "Implement CausalTrace, TickTraceReport, and world.trace across sim/protocol/cli",
    ),
    check(
      "ai2.spatial_nav_perception",
      "Tier-0 SpatialNavHint + compute_spatial_nav_hints in aetheria-perception",
      6.0,
      text.perc.includes("SpatialNavHint") && text.perc.includes("compute_spatial_nav_hints"),
      "Implement SpatialNavHint and compute_spatial_nav_hints in aetheria-perception",
    ),
    check(
      "ai2.invariant_bisector",
      "bisect_first_violation + BisectReport divergence bisector in aetheria-verify",
      6.0,
      text.verify.includes("bisect_first_violation") && text.verify.includes("BisectReport"),
      "Implement bisect_first_violation and BisectReport in aetheria-verify",
    ),
    check(
      "ai2.mcp_batch_atomic",
      "world.batch + BatchCommandResult atomic multi-command transaction & dry-run",
      6.0,
      text.proto.includes("world.batch") && text.proto.includes("BatchCommandResult"),
      "Implement world.batch and BatchCommandResult in aetheria-protocol",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget2.wit_queries_events",
      "WIT query_raycast / query_shapecast / read_bus_events parity in script & viewer",
      5.0,
      text.script.includes("query_raycast") &&
        text.script.includes("query_shapecast") &&
        text.script.includes("read_bus_events") &&
        text.viewer.includes("query_shapecast"),
      "Implement query_raycast, query_shapecast, and read_bus_events across aetheria-script and viewer",
    ),
    check(
      "xtarget2.net_telemetry",
      "NetTelemetry + frame_checksum_delta in aetheria-net",
      5.0,
      text.net.includes("NetTelemetry") && text.net.includes("frame_checksum_delta"),
      "Implement NetTelemetry and frame_checksum_delta in aetheria-net",
    ),
  ];

  const p6Checks = [
    check(
      "ci2.wasm_budget_gate",
      "Deterministic MAX_WASM_GZIP_BYTES budget gate + justfile wasm-budget recipe",
      5.0,
      text.verifyWasm.includes("MAX_WASM_GZIP_BYTES") && text.just.includes("wasm-budget"),
      "Add MAX_WASM_GZIP_BYTES check to scripts/verify_wasm_determinism.mjs and wasm-budget to justfile",
    ),
    check(
      "ci2.rubric_v2_docs",
      "Rubric v2 docs & protocol-and-cli.md synced with world.trace and world.batch",
      5.0,
      text.docsRubric.includes("Rubric v2") &&
        text.protoDocs.includes("world.trace") &&
        text.protoDocs.includes("world.batch"),
      "Update docs/hill-climb/rubric.md (Rubric v2) and docs/specs/protocol-and-cli.md (world.trace, world.batch)",
    ),
  ];

  return [
    { id: 1, name: "Strict <= 600 LOC Modularity & Doc Hygiene", max: 15.0, checks: p1Checks },
    { id: 2, name: "Modern 2D Engine Architecture", max: 20.0, checks: p2Checks },
    { id: 3, name: "Modern 2D Presentation, Lighting & Audio", max: 20.0, checks: p3Checks },
    { id: 4, name: "AI-Native Superpowers & Agent Ergonomics", max: 25.0, checks: p4Checks },
    { id: 5, name: "Cross-Target Determinism & Netcode", max: 10.0, checks: p5Checks },
    { id: 6, name: "Continuous Verification & Docs Sync", max: 10.0, checks: p6Checks },
  ];
}
