import { TARGET_LOC } from "./constants.mjs";
import { check } from "./scanner.mjs";

export function evaluateRubricV3(ctx) {
  const {
    overTargetFiles,
    scriptsOverTarget,
    boundaryViolations,
    unusedWsDeps,
    cratesMissingDocs,
    text,
  } = ctx;

  const allModular = overTargetFiles.length === 0 && scriptsOverTarget.length === 0;
  const v2Clean =
    overTargetFiles.length === 0 &&
    boundaryViolations.length === 0 &&
    unusedWsDeps.length === 0 &&
    cratesMissingDocs.length === 0;

  const p1Checks = [
    check(
      "qa3.scripts_modular",
      `All Rust prod, TS prod & scripts/**/*.mjs <= ${TARGET_LOC} LOC [${scriptsOverTarget.length} script(s) over, ${overTargetFiles.length} prod over]`,
      5.0,
      allModular,
      scriptsOverTarget.length
        ? `Split ${scriptsOverTarget[0].path} (${scriptsOverTarget[0].loc} LOC) into <= ${TARGET_LOC} LOC modules`
        : "Keep all production and script files <= 600 LOC",
    ),
    check(
      "qa3.v2_clean",
      "Zero boundary violations, 0 unused ws deps, crate-level //! docs on all 18 crates, 0 prod >600 LOC",
      5.0,
      v2Clean,
      "Preserve Rubric v2 modularity, doc, boundary, and manifest invariants",
    ),
    check(
      "qa3.protocol_qa_audit",
      "qa.audit native Project QA command exposed across aetheria-protocol & aetheria-cli",
      5.0,
      text.proto.includes("qa.audit") && text.cli.includes("qa"),
      "Implement QaAuditParams/handle_qa_audit (`qa.audit`) in aetheria-protocol and wire in aetheria-cli",
    ),
  ];

  const p2Checks = [
    check(
      "core3.ecs_query3_and_schedule",
      "World::query3 / Query3 + deterministic SystemSchedule / SystemStage DAG in aetheria-ecs",
      5.0,
      text.ecs.includes("fn query3") &&
        text.ecs.includes("Query3") &&
        text.ecs.includes("SystemSchedule") &&
        text.ecs.includes("SystemStage"),
      "Implement World::query3 / Query3 and SystemSchedule / SystemStage in aetheria-ecs",
    ),
    check(
      "core3.prefab_inheritance",
      "Prefab inheritance (`extends` + resolve_prefab_inheritance with cycle detection) in aetheria-spec",
      5.0,
      text.spec.includes("extends") && text.spec.includes("resolve_prefab_inheritance"),
      "Add extends + resolve_prefab_inheritance with cycle rejection in aetheria-spec/src/prefabs.rs",
    ),
    check(
      "core3.trigger_volumes_and_layers",
      "CollisionLayerMatrix + SensorZone enter/stay/exit trigger tracking in aetheria-physics",
      5.0,
      text.phys.includes("CollisionLayerMatrix") && text.phys.includes("SensorZone"),
      "Add CollisionLayerMatrix and SensorZone trigger tracker in aetheria-physics",
    ),
    check(
      "core3.fixed_timer_and_hsm",
      "Deterministic SimTimer / CooldownBank + Hsm / HsmState in aetheria-gameplay",
      5.0,
      text.gameplay.includes("SimTimer") &&
        text.gameplay.includes("CooldownBank") &&
        text.gameplay.includes("HsmState") &&
        /\bstruct Hsm\b/.test(text.gameplay),
      "Implement SimTimer, CooldownBank, Hsm, and HsmState in aetheria-gameplay",
    ),
  ];

  const p3Checks = [
    check(
      "pres3.sprite_batch_sort",
      "RenderSortKey + sort_and_batch_draws deterministic Z/Y-sort batcher in aetheria-render",
      5.0,
      text.render.includes("RenderSortKey") && text.render.includes("sort_and_batch_draws"),
      "Implement RenderSortKey and sort_and_batch_draws in aetheria-render",
    ),
    check(
      "pres3.postfx_pipeline_parity",
      "ColorGradingConfig + ScreenTransition parity across aetheria-render & viewer",
      5.0,
      text.render.includes("ColorGradingConfig") &&
        text.render.includes("ScreenTransition") &&
        text.viewer.includes("ColorGradingConfig") &&
        text.viewer.includes("ScreenTransition"),
      "Implement ColorGradingConfig and ScreenTransition parity in aetheria-render and viewer/src/engine/webgpuPresenter",
    ),
    check(
      "pres3.animation_tracks",
      "AnimationTrack + Keyframe + TimelinePlayer deterministic curve tracks in aetheria-render",
      5.0,
      text.render.includes("AnimationTrack") &&
        text.render.includes("Keyframe") &&
        text.render.includes("TimelinePlayer"),
      "Implement AnimationTrack, Keyframe, and TimelinePlayer in aetheria-render",
    ),
    check(
      "pres3.audio_snapshots",
      "MixerSnapshot + AudioBusSnapshotBlend real-time bus transitions in aetheria-audio",
      5.0,
      text.audio.includes("MixerSnapshot") && text.audio.includes("AudioBusSnapshotBlend"),
      "Implement MixerSnapshot and AudioBusSnapshotBlend in aetheria-audio",
    ),
  ];

  const p4Checks = [
    check(
      "ai3.hot_reload_diff",
      "SpecHotReloader + SpecDiffReport in aetheria-spec and spec.diff in aetheria-protocol",
      7.0,
      text.spec.includes("SpecHotReloader") &&
        text.spec.includes("SpecDiffReport") &&
        text.proto.includes("spec.diff"),
      "Implement SpecHotReloader/SpecDiffReport in aetheria-spec and expose spec.diff in aetheria-protocol",
    ),
    check(
      "ai3.state_query_dsl",
      "WorldQueryFilter + world.query_filtered token-efficient query DSL in aetheria-protocol",
      6.0,
      text.proto.includes("WorldQueryFilter") && text.proto.includes("world.query_filtered"),
      "Implement WorldQueryFilter and world.query_filtered in aetheria-protocol",
    ),
    check(
      "ai3.visual_diff_annotated",
      "VisualDiffReport + diff_frames_with_regions tight bounding-box diffs in aetheria-perception",
      6.0,
      text.perc.includes("VisualDiffReport") && text.perc.includes("diff_frames_with_regions"),
      "Implement VisualDiffReport and diff_frames_with_regions in aetheria-perception",
    ),
    check(
      "ai3.replay_branch_compare",
      "ReplayBranchReport + compare_replay_branches counterfactual fork analysis in aetheria-verify",
      6.0,
      text.verify.includes("ReplayBranchReport") && text.verify.includes("compare_replay_branches"),
      "Implement ReplayBranchReport and compare_replay_branches in aetheria-verify",
    ),
  ];

  const p5Checks = [
    check(
      "xtarget3.script_kv_store",
      "Deterministic bounded ScriptKvStore (script_kv_get / script_kv_set) across script & viewer",
      5.0,
      text.script.includes("ScriptKvStore") &&
        text.script.includes("script_kv_get") &&
        text.script.includes("script_kv_set") &&
        text.viewer.includes("script_kv_get"),
      "Implement ScriptKvStore with script_kv_get/script_kv_set across aetheria-script and viewer/src/engine/scriptBridge",
    ),
    check(
      "xtarget3.net_spectator_catchup",
      "SpectatorSession + SnapshotCatchupFrame late-join catch-up sync in aetheria-net",
      5.0,
      text.net.includes("SpectatorSession") && text.net.includes("SnapshotCatchupFrame"),
      "Implement SpectatorSession and SnapshotCatchupFrame in aetheria-net",
    ),
  ];

  const p6Checks = [
    check(
      "ci3.rubric_v3_docs_and_ci",
      "Rubric v3 docs, protocol-and-cli.md (qa.audit/spec.diff/world.query_filtered) & CI --rubric 3",
      5.0,
      text.docsRubric.includes("Rubric v3") &&
        text.protoDocs.includes("qa.audit") &&
        text.protoDocs.includes("spec.diff") &&
        text.protoDocs.includes("world.query_filtered") &&
        text.ci.includes("--rubric 3 --strict-boundaries"),
      "Update rubric.md (Rubric v3), protocol-and-cli.md (qa.audit/spec.diff/world.query_filtered), and ci.yml (--rubric 3 --strict-boundaries)",
    ),
    check(
      "ci3.perf_budget_gate",
      "SNAPSHOT_MAX_BYTES perf_budget test in aetheria-blueprint + perf-budget justfile recipe",
      5.0,
      text.blueprintTests.includes("SNAPSHOT_MAX_BYTES") && text.just.includes("perf-budget:"),
      "Add crates/aetheria-blueprint/tests/perf_budget.rs (SNAPSHOT_MAX_BYTES) and perf-budget recipe in justfile",
    ),
  ];

  return [
    { id: 1, name: "Strict Craft Across Rust, TS & Scripts", max: 15.0, checks: p1Checks },
    { id: 2, name: "Modern 2D Engine Core Systems", max: 20.0, checks: p2Checks },
    { id: 3, name: "Modern 2D Presentation, Animation & Audio Craft", max: 20.0, checks: p3Checks },
    { id: 4, name: "AI-Native Superpowers & Autonomous Debugging", max: 25.0, checks: p4Checks },
    { id: 5, name: "Cross-Target Scripting & Rollback Robustness", max: 10.0, checks: p5Checks },
    { id: 6, name: "Release Hygiene, Perf Budgets & CI Gates", max: 10.0, checks: p6Checks },
  ];
}
