//! Single typed command registry covering all 11 namespaces (38 commands in
//! `docs/specs/protocol-and-cli.md` §1 and `horizons-4-to-7-execution-spec.md` §3)
//! with `schemars` 1.x JSON Schema 2020-12 output.

mod audio_ui_params;
mod batch_trace_params;
mod graph_repair_params;
mod pcg_params;
mod perceive_params;
mod qa_spec_query_params;
mod registry;
mod scene_patch_params;
mod schemas;
mod sim_params;
mod spec_params;
mod ui_inspect_params;
mod verify_params;

pub use audio_ui_params::{
    AudioCueSummary, AudioInspectParams, AudioInspectResult, BgmTrackSummary, UiScreenDiagnostic,
    UiScreenValidationSummary, UiValidateParams, UiValidateResult,
};
pub use batch_trace_params::{
    BatchCommandItem, BatchCommandResult, BatchItemOutcome, WorldBatchParams, WorldTraceParams,
    WorldTraceResult,
};
pub use graph_repair_params::{
    PerceiveGraphParams, PerceiveGraphResult, VerifyAutoRepairParams, VerifyAutoRepairResult,
};
pub use pcg_params::{
    PcgGenerateParams, PcgGenerateResult, PcgGenerationMetadata, PcgReachability,
};
pub use perceive_params::{
    PerceiveDiffParams, PerceiveDiffResult, PerceiveDigestParams, PerceiveDigestResult,
    PerceiveFrameParams, PerceiveFrameResult, SliceCompareParams, SliceCompareResult,
    SliceExportParams, SliceExportResult,
};
pub use qa_spec_query_params::{
    DEFAULT_QA_MAX_LOC, DEFAULT_WORLD_QUERY_LIMIT, FilteredEntityView, MAX_WORLD_QUERY_LIMIT,
    QaAuditParams, QaAuditResult, QaBoundaryViolation, QaFileViolation, SpecDiffParams,
    WorldQueryFilter, WorldQueryFilteredParams, WorldQueryFilteredResult,
};
pub use registry::{COMMAND_CATALOG, CommandMeta, command_catalog, lookup_command};
pub use scene_patch_params::{
    SceneEntityDiff, ScenePatchDiff, ScenePatchOp, ScenePatchParams, ScenePatchPreflight,
    ScenePatchResult, SceneReparentRecord,
};
pub use schemas::command_schemas;
pub use sim_params::{
    DiffModeWire, EntityDespawnParams, EntityDespawnResult, EntityInspectParams,
    EntityInspectResult, EntityPatchComponentParams, EntityPatchComponentResult, EntityQueryParams,
    EntityQueryResult, EntitySpawnParams, EntitySpawnResult, EntitySummary, WorldDiffParams,
    WorldDiffResult, WorldIdParams, WorldLoadParams, WorldLoadResult, WorldRewindParams,
    WorldRewindResult, WorldRunParams, WorldRunResult, WorldSnapshotParams, WorldSnapshotResult,
    WorldStatusResult, WorldStepParams, WorldStepResult, WorldUnloadResult,
};
pub use spec_params::{
    ReplayInspectParams, ReplayInspectResult, ReplayRecordParams, ReplayRecordResult,
    ReplayVerifyParams, ReplayVerifyResult, ScriptInspectParams, ScriptInspectResult,
    ScriptListResult, ScriptModuleSummary, ScriptReloadParams, ScriptReloadResult,
    SpecGuardrailsParams, SpecGuardrailsResult, SpecReloadParams, SpecReloadResult,
    SpecSchemaParams, SpecSchemaResult, SpecValidateParams, SpecValidateResult,
    StudioAuditWorktreeParams, StudioAuditWorktreeResult,
};
pub use ui_inspect_params::{
    UiInspectParams, UiInspectResult, UiInspectScrollViewState, UiInspectSliderState,
    UiInspectTextInputState, UiInspectViewport, UiInspectWidgetBounds, UiInspectWidgetState,
    UiInteractiveWidgetKind, UiInteractiveWidgetSpec, UiScrollViewSpec, UiSliderSpec,
    UiTextInputSpec, UiWidgetAction,
};
pub use verify_params::{
    VerifyBisectParams, VerifyBisectResult, VerifyBranchCompareParams, VerifyBranchCompareResult,
    VerifyFarmMergeParams, VerifyFarmMergeResult, VerifyFarmShardParams, VerifyFarmShardResult,
    VerifyInvariantsParams, VerifyInvariantsResult, VerifyMinimizeParams, VerifyMinimizeResult,
    VerifyPlaytestParams, VerifyPlaytestResult, VerifyReachabilityParams, VerifyReachabilityResult,
    VerifySweepParams, VerifySweepResult,
};
