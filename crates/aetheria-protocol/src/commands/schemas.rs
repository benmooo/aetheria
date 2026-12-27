//! JSON Schema 2020-12 generator for all registered protocol commands.

use std::collections::BTreeMap;

use schemars::schema_for;
use serde_json::Value;

use super::{
    AudioInspectParams, EntityDespawnParams, EntityInspectParams, EntityPatchComponentParams,
    EntityQueryParams, EntitySpawnParams, PcgGenerateParams, PerceiveDiffParams,
    PerceiveDigestParams, PerceiveFrameParams, PerceiveGraphParams, QaAuditParams,
    ReplayInspectParams, ReplayRecordParams, ReplayVerifyParams, ScenePatchParams,
    ScriptInspectParams, ScriptReloadParams, SliceCompareParams, SliceExportParams, SpecDiffParams,
    SpecGuardrailsParams, SpecReloadParams, SpecSchemaParams, SpecValidateParams,
    StudioAuditWorktreeParams, UiInspectParams, UiValidateParams, VerifyAutoRepairParams,
    VerifyBisectParams, VerifyBranchCompareParams, VerifyFarmMergeParams, VerifyFarmShardParams,
    VerifyInvariantsParams, VerifyMinimizeParams, VerifyPlaytestParams, VerifyReachabilityParams,
    VerifySweepParams, WorldBatchParams, WorldDiffParams, WorldIdParams, WorldLoadParams,
    WorldQueryFilteredParams, WorldRewindParams, WorldRunParams, WorldSnapshotParams,
    WorldStepParams, WorldTraceParams,
};

/// Generates a deterministic map of dotted command name -> JSON Schema 2020-12 input schema.
#[must_use]
pub fn command_schemas() -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    macro_rules! insert_schema {
        ($name:expr, $ty:ty) => {
            if let Ok(val) = serde_json::to_value(schema_for!($ty)) {
                out.insert($name.to_string(), val);
            }
        };
    }

    insert_schema!("world.load", WorldLoadParams);
    insert_schema!("world.unload", WorldIdParams);
    insert_schema!("world.status", WorldIdParams);
    insert_schema!("world.step", WorldStepParams);
    insert_schema!("world.run", WorldRunParams);
    insert_schema!("world.rewind", WorldRewindParams);
    insert_schema!("world.diff", WorldDiffParams);
    insert_schema!("world.snapshot", WorldSnapshotParams);
    insert_schema!("world.trace", WorldTraceParams);
    insert_schema!("world.batch", WorldBatchParams);
    insert_schema!("world.query_filtered", WorldQueryFilteredParams);

    insert_schema!("entity.spawn", EntitySpawnParams);
    insert_schema!("entity.despawn", EntityDespawnParams);
    insert_schema!("entity.query", EntityQueryParams);
    insert_schema!("entity.inspect", EntityInspectParams);
    insert_schema!("entity.patch_component", EntityPatchComponentParams);

    insert_schema!("spec.validate", SpecValidateParams);
    insert_schema!("spec.reload", SpecReloadParams);
    insert_schema!("spec.schema", SpecSchemaParams);
    insert_schema!("spec.guardrails", SpecGuardrailsParams);
    insert_schema!("spec.diff", SpecDiffParams);

    insert_schema!("script.list", WorldIdParams);
    insert_schema!("script.reload", ScriptReloadParams);
    insert_schema!("script.inspect", ScriptInspectParams);

    insert_schema!("replay.record", ReplayRecordParams);
    insert_schema!("replay.verify", ReplayVerifyParams);
    insert_schema!("replay.inspect", ReplayInspectParams);

    insert_schema!("verify.invariants", VerifyInvariantsParams);
    insert_schema!("verify.reachability", VerifyReachabilityParams);
    insert_schema!("verify.playtest", VerifyPlaytestParams);
    insert_schema!("verify.minimize", VerifyMinimizeParams);
    insert_schema!("verify.sweep", VerifySweepParams);
    insert_schema!("verify.farm_shard", VerifyFarmShardParams);
    insert_schema!("verify.farm_merge", VerifyFarmMergeParams);
    insert_schema!("verify.bisect", VerifyBisectParams);
    insert_schema!("verify.branch_compare", VerifyBranchCompareParams);
    insert_schema!("verify.auto_repair", VerifyAutoRepairParams);

    insert_schema!("perceive.digest", PerceiveDigestParams);
    insert_schema!("perceive.frame", PerceiveFrameParams);
    insert_schema!("perceive.diff", PerceiveDiffParams);
    insert_schema!("perceive.graph", PerceiveGraphParams);

    insert_schema!("slice.export", SliceExportParams);
    insert_schema!("slice.compare", SliceCompareParams);

    insert_schema!("studio.audit_worktree", StudioAuditWorktreeParams);

    insert_schema!("audio.inspect", AudioInspectParams);
    insert_schema!("ui.validate", UiValidateParams);
    insert_schema!("ui.inspect", UiInspectParams);

    insert_schema!("asset.ingest", crate::h6_h7::AssetIngestParams);
    insert_schema!("bench.agent", crate::h6_h7::BenchAgentParams);
    insert_schema!("verify.feel", crate::h6_h7::VerifyFeelParams);
    insert_schema!("verify.net_fuzz", crate::h6_h7::VerifyNetFuzzParams);
    insert_schema!("net.session", crate::h6_h7::NetSessionParams);
    insert_schema!("build.package", crate::h6_h7::BuildPackageParams);
    insert_schema!("profile.capture", crate::h6_h7::ProfileCaptureParams);
    insert_schema!("pcg.generate", PcgGenerateParams);
    insert_schema!("scene.patch", ScenePatchParams);
    insert_schema!("qa.audit", QaAuditParams);

    out
}
