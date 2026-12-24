//! Single typed command registry covering all 11 namespaces (38 commands in
//! `docs/specs/protocol-and-cli.md` §1 and `horizons-4-to-7-execution-spec.md` §3)
//! with `schemars` 1.x JSON Schema 2020-12 output.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_sim::{InputFrame, InputScript, InvariantViolation, RunReport, SimEvent};
use aetheria_spec::Diagnostic;
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::Capability;
use crate::wire::{Page, PageParams};

/// Metadata descriptor for a single registered command.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CommandMeta {
    /// Namespace prefix (e.g., `"world"`, `"entity"`, `"perceive"`).
    pub namespace: &'static str,
    /// Full dotted JSON-RPC method name (e.g., `"world.load"`).
    pub name: &'static str,
    /// MCP tool name (`aetheria_<namespace>_<command>`).
    pub mcp_tool_name: &'static str,
    /// Required authorization scope.
    pub required_capability: Capability,
    /// Whether this command acquires the world writer lock and mutates state.
    pub mutates_world: bool,
    /// Concise summary shown in CLI help and MCP `tools/list`.
    pub summary: &'static str,
}

macro_rules! cmd_meta {
    ($ns:expr, $name:expr, $mcp:expr, $cap:expr, $mutates:expr, $summary:expr) => {
        CommandMeta {
            namespace: $ns,
            name: $name,
            mcp_tool_name: $mcp,
            required_capability: $cap,
            mutates_world: $mutates,
            summary: $summary,
        }
    };
}

/// Complete static catalog of all registered Aetheria commands (`protocol-and-cli.md` §1).
pub const COMMAND_CATALOG: &[CommandMeta] = &[
    // world (8)
    cmd_meta!(
        "world",
        "world.load",
        "aetheria_world_load",
        Capability::Mutate,
        true,
        "Load project, compile specs, initialize tick 0."
    ),
    cmd_meta!(
        "world",
        "world.unload",
        "aetheria_world_unload",
        Capability::Mutate,
        true,
        "Tear down session and release retained checkpoints."
    ),
    cmd_meta!(
        "world",
        "world.status",
        "aetheria_world_status",
        Capability::Read,
        false,
        "Return active session metadata, tick, hash, and checkpoint range."
    ),
    cmd_meta!(
        "world",
        "world.step",
        "aetheria_world_step",
        Capability::Mutate,
        true,
        "Advance simulation by n ticks with optional quantized InputFrames."
    ),
    cmd_meta!(
        "world",
        "world.run",
        "aetheria_world_run",
        Capability::Mutate,
        true,
        "Execute a bounded deterministic scenario run."
    ),
    cmd_meta!(
        "world",
        "world.rewind",
        "aetheria_world_rewind",
        Capability::Mutate,
        true,
        "Seek deterministically to target_tick via nearest checkpoint + replay."
    ),
    cmd_meta!(
        "world",
        "world.diff",
        "aetheria_world_diff",
        Capability::Read,
        false,
        "Compute structural ECS diff between tick_a and tick_b."
    ),
    cmd_meta!(
        "world",
        "world.snapshot",
        "aetheria_world_snapshot",
        Capability::Export,
        false,
        "Export canonical WorldSnapshot binary envelope metadata and bytes."
    ),
    // entity (5)
    cmd_meta!(
        "entity",
        "entity.spawn",
        "aetheria_entity_spawn",
        Capability::Mutate,
        true,
        "Spawn an entity from a prefab with optional component overrides."
    ),
    cmd_meta!(
        "entity",
        "entity.despawn",
        "aetheria_entity_despawn",
        Capability::Mutate,
        true,
        "Despawn an entity via the deferred command buffer."
    ),
    cmd_meta!(
        "entity",
        "entity.query",
        "aetheria_entity_query",
        Capability::Read,
        false,
        "Paginated EntityId-sorted query by components, tags, or spatial bounds."
    ),
    cmd_meta!(
        "entity",
        "entity.inspect",
        "aetheria_entity_inspect",
        Capability::Read,
        false,
        "Return canonical JSON for all components on one EntityId."
    ),
    cmd_meta!(
        "entity",
        "entity.patch_component",
        "aetheria_entity_patch_component",
        Capability::Mutate,
        true,
        "Apply schema-validated JSON patch to a component (float-normalized)."
    ),
    // spec (4)
    cmd_meta!(
        "spec",
        "spec.validate",
        "aetheria_spec_validate",
        Capability::Read,
        false,
        "Validate TOML project specs, references, budgets, and level reachability."
    ),
    cmd_meta!(
        "spec",
        "spec.reload",
        "aetheria_spec_reload",
        Capability::Mutate,
        true,
        "Recompile project specs atomically at tick boundary."
    ),
    cmd_meta!(
        "spec",
        "spec.schema",
        "aetheria_spec_schema",
        Capability::Read,
        false,
        "Export JSON Schema 2020-12 documents for commands and ECS components."
    ),
    cmd_meta!(
        "spec",
        "spec.guardrails",
        "aetheria_spec_guardrails",
        Capability::Read,
        false,
        "Run content pipeline guardrails (palette, auto-colliders, budgets, asset refs)."
    ),
    // script (3)
    cmd_meta!(
        "script",
        "script.list",
        "aetheria_script_list",
        Capability::Read,
        false,
        "List loaded script modules, BLAKE3 hashes, fuel caps, and capabilities."
    ),
    cmd_meta!(
        "script",
        "script.reload",
        "aetheria_script_reload",
        Capability::Admin,
        true,
        "Stage, validate, and atomically swap a script module."
    ),
    cmd_meta!(
        "script",
        "script.inspect",
        "aetheria_script_inspect",
        Capability::Read,
        false,
        "Inspect module capabilities, fuel cap, and last trap/fuel stats."
    ),
    // replay (3)
    cmd_meta!(
        "replay",
        "replay.record",
        "aetheria_replay_record",
        Capability::Export,
        false,
        "Export recorded sparse InputScript and checkpoint hashes as ReplayLog."
    ),
    cmd_meta!(
        "replay",
        "replay.verify",
        "aetheria_replay_verify",
        Capability::Verify,
        false,
        "Replay a ReplayLog and verify expected checkpoint hashes and invariants."
    ),
    cmd_meta!(
        "replay",
        "replay.inspect",
        "aetheria_replay_inspect",
        Capability::Read,
        false,
        "Summarize ReplayLog metadata, spec/script hashes, and input density."
    ),
    // verify (7)
    cmd_meta!(
        "verify",
        "verify.invariants",
        "aetheria_verify_invariants",
        Capability::Verify,
        false,
        "Evaluate invariant suite on current world state."
    ),
    cmd_meta!(
        "verify",
        "verify.reachability",
        "aetheria_verify_reachability",
        Capability::Verify,
        false,
        "Run static region-compressed BFS key-lock and clearance solver."
    ),
    cmd_meta!(
        "verify",
        "verify.playtest",
        "aetheria_verify_playtest",
        Capability::Verify,
        false,
        "Execute rayon-parallel deterministic synthetic playtest sweep."
    ),
    cmd_meta!(
        "verify",
        "verify.minimize",
        "aetheria_verify_minimize",
        Capability::Verify,
        false,
        "Run staged ddmin minimization over a failing input script."
    ),
    cmd_meta!(
        "verify",
        "verify.sweep",
        "aetheria_verify_sweep",
        Capability::Verify,
        false,
        "Run a rayon-parallel parameter sweep optimizer with Pareto ranking."
    ),
    cmd_meta!(
        "verify",
        "verify.farm_shard",
        "aetheria_verify_farm_shard",
        Capability::Verify,
        false,
        "Execute one deterministic shard of a distributed synthetic bot farm job."
    ),
    cmd_meta!(
        "verify",
        "verify.farm_merge",
        "aetheria_verify_farm_merge",
        Capability::Verify,
        false,
        "Validate and merge distributed bot farm shard results into a canonical PlaytestReport."
    ),
    // perceive (3)
    cmd_meta!(
        "perceive",
        "perceive.digest",
        "aetheria_perceive_digest",
        Capability::Read,
        false,
        "Emit Tier-0 semantic JSON digest targeting ~200-800 tokens."
    ),
    cmd_meta!(
        "perceive",
        "perceive.frame",
        "aetheria_perceive_frame",
        Capability::Read,
        false,
        "Render Tier-1 CPU annotated frame or contact sheet PNG."
    ),
    cmd_meta!(
        "perceive",
        "perceive.diff",
        "aetheria_perceive_diff",
        Capability::Read,
        false,
        "Compare baseline vs candidate RGBA/PNG buffers for golden visual diff."
    ),
    // slice (2)
    cmd_meta!(
        "slice",
        "slice.export",
        "aetheria_slice_export",
        Capability::Export,
        false,
        "Export a standalone playable slice manifest and replay bundle."
    ),
    cmd_meta!(
        "slice",
        "slice.compare",
        "aetheria_slice_compare",
        Capability::Export,
        false,
        "Generate side-by-side A/B comparison metric deltas and contact sheets."
    ),
    // studio (1)
    cmd_meta!(
        "studio",
        "studio.audit_worktree",
        "aetheria_studio_audit_worktree",
        Capability::Read,
        false,
        "Audit changed files against multi-agent Git worktree role contracts."
    ),
    // audio (1) — Horizon 4
    cmd_meta!(
        "audio",
        "audio.inspect",
        "aetheria_audio_inspect",
        Capability::Read,
        false,
        "Validate tables/audio.toml, asset refs, buses, voice caps, and playback dry-run log."
    ),
    // ui (1) — Horizon 4
    cmd_meta!(
        "ui",
        "ui.validate",
        "aetheria_ui_validate",
        Capability::Read,
        false,
        "Validate ui/*.toml layout bounds, i18n keys, focus graph, and gameplay safe-zone occlusion."
    ),
    // asset (1) — Horizon 6
    cmd_meta!(
        "asset",
        "asset.ingest",
        "aetheria_asset_ingest",
        Capability::Mutate,
        true,
        "Deterministic PNG/WAV ingestion: alpha-trim, slice, palette quantize, Sobel normal map, auto-colliders, manifest update."
    ),
    // bench (1) — Horizon 6
    cmd_meta!(
        "bench",
        "bench.agent",
        "aetheria_bench_agent",
        Capability::Verify,
        false,
        "Run or list the 12-task E2E agent iteration benchmark against isolated grading oracles."
    ),
    // verify (2) — Horizon 6 & 7
    cmd_meta!(
        "verify",
        "verify.feel",
        "aetheria_verify_feel",
        Capability::Verify,
        false,
        "Compute quantitative game-feel, pacing, stuck-time, and WCAG contrast telemetry."
    ),
    cmd_meta!(
        "verify",
        "verify.net_fuzz",
        "aetheria_verify_net_fuzz",
        Capability::Verify,
        false,
        "Run multi-peer SimFaultMesh rollback fuzz check emitting .netrepro.json on mismatch."
    ),
    // net (1) — Horizon 7
    cmd_meta!(
        "net",
        "net.session",
        "aetheria_net_session",
        Capability::Mutate,
        true,
        "Start, step, inspect, or tear down a local multi-peer RollbackSession over SimFaultMesh."
    ),
    // build (1) — Horizon 7
    cmd_meta!(
        "build",
        "build.package",
        "aetheria_build_package",
        Capability::Export,
        true,
        "Build clean release bundle (web/macos/linux/windows) with release_manifest.json and WASM size budget check."
    ),
    // profile (1) — Horizon 7
    cmd_meta!(
        "profile",
        "profile.capture",
        "aetheria_profile_capture",
        Capability::Verify,
        false,
        "Capture opt-in sim/render spans to Perfetto/speedscope *.trace.json and percentile summary."
    ),
];

/// Returns the static command catalog slice.
#[must_use]
pub const fn command_catalog() -> &'static [CommandMeta] {
    COMMAND_CATALOG
}

/// Looks up command metadata by dotted method name (e.g., `"world.step"`).
#[must_use]
pub fn lookup_command(method: &str) -> Option<&'static CommandMeta> {
    COMMAND_CATALOG.iter().find(|c| c.name == method)
}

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

    insert_schema!("entity.spawn", EntitySpawnParams);
    insert_schema!("entity.despawn", EntityDespawnParams);
    insert_schema!("entity.query", EntityQueryParams);
    insert_schema!("entity.inspect", EntityInspectParams);
    insert_schema!("entity.patch_component", EntityPatchComponentParams);

    insert_schema!("spec.validate", SpecValidateParams);
    insert_schema!("spec.reload", SpecReloadParams);
    insert_schema!("spec.schema", SpecSchemaParams);
    insert_schema!("spec.guardrails", SpecGuardrailsParams);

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

    insert_schema!("perceive.digest", PerceiveDigestParams);
    insert_schema!("perceive.frame", PerceiveFrameParams);
    insert_schema!("perceive.diff", PerceiveDiffParams);

    insert_schema!("slice.export", SliceExportParams);
    insert_schema!("slice.compare", SliceCompareParams);

    insert_schema!("studio.audit_worktree", StudioAuditWorktreeParams);

    insert_schema!("audio.inspect", AudioInspectParams);
    insert_schema!("ui.validate", UiValidateParams);

    insert_schema!("asset.ingest", crate::h6_h7::AssetIngestParams);
    insert_schema!("bench.agent", crate::h6_h7::BenchAgentParams);
    insert_schema!("verify.feel", crate::h6_h7::VerifyFeelParams);
    insert_schema!("verify.net_fuzz", crate::h6_h7::VerifyNetFuzzParams);
    insert_schema!("net.session", crate::h6_h7::NetSessionParams);
    insert_schema!("build.package", crate::h6_h7::BuildPackageParams);
    insert_schema!("profile.capture", crate::h6_h7::ProfileCaptureParams);

    out
}

// ---------------------------------------------------------------------------
// Common / world.*
// ---------------------------------------------------------------------------

/// Params targeting a single loaded world session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldIdParams {
    /// Target session identifier.
    pub world_id: String,
}

/// Params for `world.load`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldLoadParams {
    /// Project path or `"embedded://blueprint"` for the built-in default game.
    #[serde(default = "default_embedded_project")]
    pub project_path: String,
    /// Optional explicit in-memory TOML files (overrides disk reading when provided).
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
    /// Level ID to instantiate (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Deterministic RNG seed.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Checkpoint stride in ticks.
    #[serde(default = "default_checkpoint_every")]
    pub checkpoint_every: u64,
    /// Maximum checkpoints retained in ring buffer.
    #[serde(default = "default_max_retained")]
    pub max_retained: usize,
}

fn default_embedded_project() -> String {
    "embedded://blueprint".to_string()
}

fn default_level_id() -> String {
    "floor_01_benchmark".to_string()
}

const fn default_seed() -> u64 {
    0xAE74_E21A_0000_0001
}

const fn default_checkpoint_every() -> u64 {
    60
}

const fn default_max_retained() -> usize {
    600
}

/// Result for `world.load`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldLoadResult {
    /// Opaque session identifier.
    pub world_id: String,
    /// Loaded level ID.
    pub level_id: String,
    /// Initial tick (`0`).
    pub tick: Tick,
    /// Initial `BLAKE3` state hash hex.
    pub hash: String,
    /// Compiled `spec_hash` hex.
    pub spec_hash: String,
    /// Alive entity count at tick `0`.
    pub entity_count: u32,
    /// Validation diagnostics/warnings.
    pub warnings: Vec<Diagnostic>,
}

/// Result for `world.unload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldUnloadResult {
    /// Session identifier unloaded.
    pub world_id: String,
    /// `true` when the session existed and was removed.
    pub unloaded: bool,
}

/// Result for `world.status`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStatusResult {
    /// Session identifier.
    pub world_id: String,
    /// Active level identifier.
    pub level_id: String,
    /// Current tick.
    pub tick: Tick,
    /// Current `BLAKE3` state hash hex.
    pub hash: String,
    /// Compiled `spec_hash` hex.
    pub spec_hash: String,
    /// Alive entity count.
    pub entity_count: u32,
    /// Oldest retained checkpoint tick (if any).
    pub oldest_checkpoint: Option<Tick>,
    /// Number of retained checkpoints.
    pub checkpoint_count: usize,
}

/// Params for `world.step`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStepParams {
    /// Target session identifier.
    pub world_id: String,
    /// Number of ticks to advance (default `1`).
    #[serde(default = "default_one_tick")]
    pub ticks: u64,
    /// Quantized input frames applied on every stepped tick.
    #[serde(default)]
    pub inputs: Vec<InputFrame>,
}

const fn default_one_tick() -> u64 {
    1
}

/// Result for `world.step`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStepResult {
    /// Final tick after stepping.
    pub tick: Tick,
    /// Final `BLAKE3` state hash hex.
    pub hash: String,
    /// Authoritative events emitted across stepped ticks.
    pub events: Vec<SimEvent>,
    /// Violations emitted across stepped ticks.
    pub violations: Vec<InvariantViolation>,
    /// Alive entity count.
    pub entity_count: u32,
}

/// Params for `world.run`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRunParams {
    /// Target session identifier.
    pub world_id: String,
    /// Deterministic RNG seed override.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Number of ticks to run.
    pub ticks: u64,
    /// Sparse input script driving the run.
    #[serde(default)]
    pub inputs: InputScript,
    /// Optional checkpoint stride override.
    #[serde(default)]
    pub checkpoint_every: Option<u64>,
}

/// Result for `world.run`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRunResult {
    /// Full simulation run report.
    pub report: RunReport,
}

/// Params for `world.rewind`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRewindParams {
    /// Target session identifier.
    pub world_id: String,
    /// Target tick (`<= current_tick`).
    pub target_tick: Tick,
}

/// Result for `world.rewind`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldRewindResult {
    /// Resulting tick (equals `target_tick`).
    pub tick: Tick,
    /// Restored `BLAKE3` state hash hex.
    pub hash: String,
    /// Checkpoint tick restored prior to deterministic forward replay.
    pub restored_from_checkpoint: Tick,
    /// Number of ticks replayed forward from the checkpoint.
    pub replayed_ticks: u64,
}

/// Wire enum selecting `world.diff` formatting mode (`display` or `strict`).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DiffModeWire {
    /// Rounded 3-decimal display formatting for compact LLM reading.
    Display,
    /// Exact float formatting with IEEE-754 hex bit patterns.
    Strict,
}

/// Params for `world.diff`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldDiffParams {
    /// Target session identifier.
    pub world_id: String,
    /// Earlier tick.
    pub tick_a: Tick,
    /// Later tick.
    pub tick_b: Tick,
    /// Display (3-decimal rounded) vs strict (exact + IEEE-754 hex bits).
    #[serde(default = "default_diff_mode")]
    pub mode: DiffModeWire,
    /// Maximum modified entries emitted before truncating.
    #[serde(default = "default_diff_max_entries")]
    pub max_entries: usize,
}

const fn default_diff_mode() -> DiffModeWire {
    DiffModeWire::Display
}

const fn default_diff_max_entries() -> usize {
    128
}

/// Result for `world.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldDiffResult {
    /// Structural ECS diff payload.
    pub diff: Value,
}

/// Params for `world.snapshot`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldSnapshotParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional artifact path (validated inside project root when provided).
    #[serde(default)]
    pub artifact_path: Option<String>,
}

/// Result for `world.snapshot`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldSnapshotResult {
    /// Snapshot tick.
    pub tick: Tick,
    /// Canonical `BLAKE3` state hash hex.
    pub hash: String,
    /// ECS `schema_hash` hex.
    pub schema_hash: String,
    /// Serialized snapshot byte count.
    pub bytes: usize,
    /// Artifact path if written.
    pub artifact_path: Option<String>,
}

// ---------------------------------------------------------------------------
// entity.*
// ---------------------------------------------------------------------------

/// Params for `entity.spawn`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySpawnParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional prefab reference tag to attach.
    #[serde(default)]
    pub prefab: Option<String>,
    /// Map of canonical component name -> JSON value override.
    #[serde(default)]
    pub components: BTreeMap<String, Value>,
}

/// Result for `entity.spawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySpawnResult {
    /// Newly allocated entity ID.
    pub entity_id: EntityId,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}

/// Params for `entity.despawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityDespawnParams {
    /// Target session identifier.
    pub world_id: String,
    /// Entity to despawn.
    pub entity_id: EntityId,
}

/// Result for `entity.despawn`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityDespawnResult {
    /// Despawned entity ID.
    pub entity_id: EntityId,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}

/// Params for `entity.query`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityQueryParams {
    /// Target session identifier.
    pub world_id: String,
    /// Required canonical component names.
    #[serde(default)]
    pub components: Vec<String>,
    /// Required tag strings (`core.tags`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Pagination parameters.
    #[serde(default)]
    pub page: PageParams,
}

/// Summary row returned inside `entity.query`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntitySummary {
    /// Entity identifier.
    pub entity_id: EntityId,
    /// Optional prefab reference ID.
    pub prefab: Option<String>,
    /// Sorted component names present on the entity.
    pub component_names: Vec<String>,
}

/// Result for `entity.query`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityQueryResult {
    /// Paginated, ID-sorted entity summaries.
    pub page: Page<EntitySummary>,
}

/// Params for `entity.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityInspectParams {
    /// Target session identifier.
    pub world_id: String,
    /// Entity identifier to inspect.
    pub entity_id: EntityId,
}

/// Result for `entity.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityInspectResult {
    /// Entity identifier.
    pub entity_id: EntityId,
    /// Optional prefab ID.
    pub prefab: Option<String>,
    /// Canonical JSON representation of each component present on the entity.
    pub components: BTreeMap<String, Value>,
}

/// Params for `entity.patch_component`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityPatchComponentParams {
    /// Target session identifier.
    pub world_id: String,
    /// Target entity identifier.
    pub entity_id: EntityId,
    /// Canonical component name (e.g., `"combat.health"`).
    pub component: String,
    /// JSON merge patch validated against the component's JSON Schema 2020-12.
    pub patch: Value,
}

/// Result for `entity.patch_component`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityPatchComponentResult {
    /// Target entity identifier.
    pub entity_id: EntityId,
    /// Canonical component name.
    pub component: String,
    /// Previous component JSON value.
    pub previous: Value,
    /// New canonicalized component JSON value.
    pub current: Value,
    /// Updated world `BLAKE3` hash hex.
    pub hash: String,
}

// ---------------------------------------------------------------------------
// spec.*
// ---------------------------------------------------------------------------

/// Params for `spec.validate`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecValidateParams {
    /// Project path or `"embedded://blueprint"`.
    #[serde(default = "default_embedded_project")]
    pub project_path: String,
    /// Optional in-memory TOML files to validate directly.
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
    /// Pagination over diagnostics.
    #[serde(default)]
    pub page: PageParams,
}

/// Result for `spec.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecValidateResult {
    /// `true` iff no error/fatal diagnostics occurred.
    pub ok: bool,
    /// Deterministic `spec_hash` hex.
    pub spec_hash: String,
    /// Paginated diagnostics sorted by `(file, line, column, rule_id)`.
    pub diagnostics: Page<Diagnostic>,
}

/// Params for `spec.reload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecReloadParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional replacement in-memory TOML files (defaults to embedded project).
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
}

/// Result for `spec.reload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecReloadResult {
    /// `true` when reload succeeded atomically.
    pub ok: bool,
    /// Active `spec_hash` hex after reload attempt.
    pub spec_hash: String,
    /// Diagnostics emitted during validation.
    pub diagnostics: Vec<Diagnostic>,
}

/// Params for `spec.schema`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecSchemaParams {
    /// Optional filter: `"commands"`, `"components"`, or `"all"` (default).
    #[serde(default)]
    pub kind: Option<String>,
}

/// Result for `spec.schema`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecSchemaResult {
    /// Command input schemas keyed by dotted method name.
    pub command_schemas: BTreeMap<String, Value>,
    /// Registered ECS component schemas keyed by canonical component name.
    pub component_schemas: BTreeMap<String, Value>,
}

// ---------------------------------------------------------------------------
// script.*
// ---------------------------------------------------------------------------

/// Summary of one script module returned by `script.list` / `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptModuleSummary {
    /// Module identifier.
    pub module_id: String,
    /// Content `BLAKE3` hash hex.
    pub blake3_hash: String,
    /// Fuel budget per simulation tick.
    pub fuel_per_tick: u64,
    /// Granted script capabilities.
    pub capabilities: Vec<String>,
}

/// Result for `script.list`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptListResult {
    /// Registered modules sorted by `module_id`.
    pub modules: Vec<ScriptModuleSummary>,
}

/// Params for `script.reload`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptReloadParams {
    /// Target session identifier.
    pub world_id: String,
    /// Module identifier to validate and stage.
    pub module_id: String,
    /// Optional module source path (validated within project root if supplied).
    #[serde(default)]
    pub path: Option<String>,
}

/// Result for `script.reload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptReloadResult {
    /// Module identifier.
    pub module_id: String,
    /// Previous hash hex (if module was loaded).
    pub old_hash: Option<String>,
    /// New hash hex (if swapped).
    pub new_hash: Option<String>,
    /// Diagnostics explaining any failure.
    pub diagnostics: Vec<Diagnostic>,
}

/// Params for `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptInspectParams {
    /// Target session identifier.
    pub world_id: String,
    /// Module identifier.
    pub module_id: String,
}

/// Result for `script.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptInspectResult {
    /// Module metadata summary.
    pub module: ScriptModuleSummary,
    /// Last recorded fuel consumption (if any).
    pub last_fuel_used: u64,
    /// Last recorded trap reason (if any).
    pub last_trap: Option<String>,
}

// ---------------------------------------------------------------------------
// replay.*
// ---------------------------------------------------------------------------

/// Params for `replay.record`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayRecordParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional checkpoint stride override.
    #[serde(default = "default_checkpoint_every")]
    pub checkpoint_every: u64,
}

/// Result for `replay.record`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayRecordResult {
    /// Canonical JSON string representing the recorded `.replay.json`.
    pub replay_json: String,
    /// Total ticks captured.
    pub total_ticks: u64,
    /// Final state hash hex.
    pub final_hash: String,
}

/// Params for `replay.verify`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayVerifyParams {
    /// Canonical JSON string of the `.replay.json` to verify.
    pub replay_json: String,
    /// When `true`, also fail on `spec_hash` or `script_hashes` mismatch.
    #[serde(default)]
    pub strict: bool,
}

/// Result for `replay.verify`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayVerifyResult {
    /// `true` iff replay verification succeeded.
    pub passed: bool,
    /// Earliest mismatch tick (if any).
    pub first_mismatch_tick: Option<Tick>,
    /// Expected hex hash at mismatch tick.
    pub expected_hash: Option<String>,
    /// Actual hex hash at mismatch tick.
    pub actual_hash: Option<String>,
    /// True when `spec_hash` differed from loaded project.
    pub spec_hash_mismatch: bool,
    /// True when `script_hashes` differed from active scripts.
    pub script_hash_mismatch: bool,
    /// Violations observed during replay.
    pub violations: Vec<InvariantViolation>,
}

/// Params for `replay.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInspectParams {
    /// Canonical JSON string of the `.replay.json` to inspect.
    pub replay_json: String,
}

/// Result for `replay.inspect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayInspectResult {
    /// Replay format version.
    pub format_version: u16,
    /// Blueprint identifier.
    pub blueprint: String,
    /// Level ID referenced by replay.
    pub level_id: String,
    /// RNG seed.
    pub seed: u64,
    /// Fixed tick rate.
    pub tick_hz: u32,
    /// Total duration in ticks.
    pub total_ticks: u64,
    /// Recorded `spec_hash`.
    pub spec_hash: String,
    /// Number of sparse input entries.
    pub input_count: usize,
    /// Number of expected checkpoints.
    pub checkpoint_count: usize,
}

// ---------------------------------------------------------------------------
// verify.*
// ---------------------------------------------------------------------------

/// Params for `verify.invariants`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyInvariantsParams {
    /// Target session identifier.
    pub world_id: String,
    /// Stop at first error/fatal violation when `true`.
    #[serde(default)]
    pub fail_fast: bool,
}

/// Result for `verify.invariants`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyInvariantsResult {
    /// `true` iff no error/fatal violations occurred.
    pub passed: bool,
    /// All observed violations.
    pub violations: Vec<InvariantViolation>,
    /// Number of rules checked.
    pub rules_checked: usize,
}

/// Params for `verify.reachability`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyReachabilityParams {
    /// Optional loaded session identifier (defaults to embedded project when omitted).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Level ID to check (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Player collider diameter in world units (`12.0` default).
    #[serde(default = "default_player_diameter")]
    pub player_diameter: f32,
}

const fn default_player_diameter() -> f32 {
    12.0
}

/// Result for `verify.reachability`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyReachabilityResult {
    /// Serialized `aetheria_verify::ReachabilityReport` JSON.
    pub report: Value,
}

/// Params for `verify.playtest`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyPlaytestParams {
    /// Level ID to run synthetic bots on.
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Base RNG seed partitioned deterministically per worker.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Number of bot sessions to run in parallel via `rayon`.
    #[serde(default = "default_bot_sessions")]
    pub sessions: usize,
    /// Ticks per bot session.
    #[serde(default = "default_bot_ticks")]
    pub ticks_per_session: u64,
}

const fn default_bot_sessions() -> usize {
    4
}

const fn default_bot_ticks() -> u64 {
    120
}

/// Result for `verify.playtest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyPlaytestResult {
    /// Serialized deterministic `PlaytestReport` JSON.
    pub report: Value,
}

/// Params for `verify.minimize`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyMinimizeParams {
    /// Input script to minimize.
    pub inputs: InputScript,
    /// Target rule ID to preserve during shrinking.
    pub rule_id: String,
    /// Maximum minimization attempts.
    #[serde(default = "default_min_attempts")]
    pub max_attempts: usize,
}

const fn default_min_attempts() -> usize {
    64
}

/// Result for `verify.minimize`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyMinimizeResult {
    /// Original script span in ticks.
    pub original_ticks: u64,
    /// Minimized script span in ticks.
    pub minimized_ticks: u64,
    /// Minimization attempts executed.
    pub attempts: usize,
    /// Resulting minimized input script.
    pub minimized_inputs: InputScript,
}

// ---------------------------------------------------------------------------
// perceive.*
// ---------------------------------------------------------------------------

/// Params for `perceive.digest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDigestParams {
    /// Target session identifier.
    pub world_id: String,
    /// Soft token budget target (default `600`).
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
    /// Spatial focus radius in world units (default `192.0`).
    #[serde(default = "default_focus_radius")]
    pub focus_radius: f32,
    /// Include static wall tiles when `true`.
    #[serde(default)]
    pub include_static: bool,
}

const fn default_max_tokens() -> usize {
    600
}

const fn default_focus_radius() -> f32 {
    192.0
}

/// Result for `perceive.digest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDigestResult {
    /// Serialized Tier-0 `SemanticDigest` JSON.
    pub digest: Value,
}

/// Params for `perceive.frame`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveFrameParams {
    /// Target session identifier.
    pub world_id: String,
    /// Output image width in pixels.
    #[serde(default = "default_frame_width")]
    pub width: u32,
    /// Output image height in pixels.
    #[serde(default = "default_frame_height")]
    pub height: u32,
    /// Optional `LayerMask` bitflags override (defaults to `LayerMask::DEFAULT_DEBUG`).
    #[serde(default)]
    pub layer_mask: Option<u32>,
    /// When `true`, embeds the encoded PNG bytes as standard base64 in `png_base64`.
    #[serde(default)]
    pub include_png_base64: bool,
    /// Render backend selector: `"cpu"` (default) or `"wgpu"`.
    #[serde(default)]
    pub backend: Option<String>,
    /// Optional `PostFxConfig` preset when using `"wgpu"`:
    /// `"crisp_debug"`, `"studio_default"`, or `"cinematic_dungeon"`.
    #[serde(default)]
    pub postfx_preset: Option<String>,
}

const fn default_frame_width() -> u32 {
    320
}

const fn default_frame_height() -> u32 {
    240
}

/// Result for `perceive.frame`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveFrameResult {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Encoded PNG byte length.
    pub png_bytes: usize,
    /// Canonical `BLAKE3` digest of rendered PNG bytes.
    pub png_blake3: String,
    /// Number of `DrawList` commands rendered.
    pub draw_command_count: usize,
    /// Identifier of the backend that produced this frame (e.g., `"cpu_tiny_skia"` or `"wgpu:<adapter>"`).
    pub backend_used: String,
    /// Standard base64-encoded PNG bytes (present when `include_png_base64 == true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_base64: Option<String>,
}

/// Params for `perceive.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDiffParams {
    /// Baseline RGBA8 pixels.
    pub baseline_rgba: Vec<u8>,
    /// Candidate RGBA8 pixels.
    pub candidate_rgba: Vec<u8>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Per-channel delta tolerance (`2` default).
    #[serde(default = "default_channel_tolerance")]
    pub channel_tolerance: u8,
    /// Maximum allowed diff percentage (`0.0` default for Tier 1).
    #[serde(default)]
    pub max_diff_pct: f64,
}

const fn default_channel_tolerance() -> u8 {
    2
}

/// Result for `perceive.diff`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PerceiveDiffResult {
    /// Serialized `VisualDiffReport` JSON (without raw diff pixels).
    pub report: Value,
}

// ---------------------------------------------------------------------------
// slice.*
// ---------------------------------------------------------------------------

/// Params for `slice.export`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceExportParams {
    /// Target session identifier.
    pub world_id: String,
    /// Optional output directory inside project root.
    #[serde(default)]
    pub output_dir: Option<String>,
}

/// Result for `slice.export`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceExportResult {
    /// Bundle manifest describing level, hashes, and wasm32 target metadata.
    pub manifest: Value,
    /// Resolved bundle path when written.
    pub bundle_path: Option<String>,
    /// Canonical replay log bundled with the slice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<aetheria_sim::ReplayLog>,
    /// Entry-point viewer filename inside the bundle (`"index.html"`).
    pub viewer_url: String,
    /// Expected files belonging to the standalone slice bundle.
    pub files: Vec<String>,
}

/// Params for `slice.compare`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceCompareParams {
    /// First loaded session identifier.
    pub world_id_a: String,
    /// Second loaded session identifier.
    pub world_id_b: String,
}

/// Result for `slice.compare`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SliceCompareResult {
    /// Deterministic metric deltas between variant A and variant B.
    pub metric_deltas: Value,
    /// PNG BLAKE3 digest for variant A.
    pub png_hash_a: String,
    /// PNG BLAKE3 digest for variant B.
    pub png_hash_b: String,
}

// ---------------------------------------------------------------------------
// Horizon 2: spec.guardrails, verify.{sweep,farm_shard,farm_merge}, studio.*
// ---------------------------------------------------------------------------

/// Params for `spec.guardrails`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecGuardrailsParams {
    /// Optional loaded session identifier (defaults to embedded project when omitted).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Optional map of relative asset path -> base64-encoded PNG bytes.
    #[serde(default)]
    pub asset_bytes_b64: BTreeMap<String, String>,
    /// Minimum alpha value treating a pixel as opaque (`16` default).
    #[serde(default = "default_alpha_threshold")]
    pub alpha_threshold: u8,
    /// Maximum allowed squared Euclidean RGB distance to nearest swatch (`0` default).
    #[serde(default)]
    pub max_palette_distance_sq: u32,
    /// Flag undeclared files in `asset_bytes_b64` as orphan warnings (`true` default).
    #[serde(default = "default_true")]
    pub check_orphans: bool,
}

const fn default_alpha_threshold() -> u8 {
    16
}

const fn default_true() -> bool {
    true
}

/// Result for `spec.guardrails`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecGuardrailsResult {
    /// `true` iff no error/fatal diagnostics occurred.
    pub passed: bool,
    /// Deterministically sorted guardrail diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Extracted deterministic auto-colliders keyed by asset ID.
    pub auto_colliders: Value,
    /// Total decoded asset byte count audited.
    pub total_asset_bytes: u64,
}

/// Params for `verify.sweep`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifySweepParams {
    /// Level ID evaluated across all variants (defaults to `"floor_01_hub"`).
    #[serde(default = "default_hub_level_id")]
    pub level_id: String,
    /// Base RNG seed partitioned deterministically across sessions.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Number of independent seeds evaluated per variant (`2` default).
    #[serde(default = "default_seeds_per_variant")]
    pub seeds_per_variant: u32,
    /// Maximum ticks per bot session (`120` default).
    #[serde(default = "default_bot_ticks")]
    pub max_ticks: u64,
    /// Bot policy class (`"Search"`, `"Fuzz"`, or `"Scripted"`).
    #[serde(default = "default_search_bot_class")]
    pub bot_class: aetheria_verify::BotClass,
    /// Lower bound of target win rate (`0.0..=1.0`).
    #[serde(default = "default_win_rate_min")]
    pub target_win_rate_min: f64,
    /// Upper bound of target win rate (`0.0..=1.0`).
    #[serde(default = "default_win_rate_max")]
    pub target_win_rate_max: f64,
    /// Optional explicit `rayon` thread count.
    #[serde(default)]
    pub thread_count: Option<usize>,
    /// Parameter axes forming the Cartesian sweep grid.
    #[serde(default)]
    pub axes: Vec<aetheria_verify::KnobAxis>,
}

fn default_hub_level_id() -> String {
    "floor_01_hub".to_string()
}

const fn default_seeds_per_variant() -> u32 {
    2
}

const fn default_search_bot_class() -> aetheria_verify::BotClass {
    aetheria_verify::BotClass::Search
}

const fn default_win_rate_min() -> f64 {
    0.4
}

const fn default_win_rate_max() -> f64 {
    0.8
}

/// Result for `verify.sweep`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifySweepResult {
    /// Serialized `aetheria_verify::SweepReport` JSON.
    pub report: Value,
}

/// Params for `verify.farm_shard`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmShardParams {
    /// Optional job identifier echoed in metadata.
    #[serde(default)]
    pub job_id: Option<String>,
    /// Zero-based shard index (`0..total_shards`).
    pub shard_id: u32,
    /// Total number of shards in this job (`>= 1`).
    pub total_shards: u32,
    /// Level ID evaluated by this shard (defaults to `"floor_01_hub"`).
    #[serde(default = "default_hub_level_id")]
    pub level_id: String,
    /// Base RNG seed shared across all shards.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Total sessions across all shards (`4` default).
    #[serde(default = "default_farm_total_sessions")]
    pub total_sessions: u32,
    /// Maximum ticks per worker session (`120` default).
    #[serde(default = "default_bot_ticks")]
    pub max_ticks: u64,
    /// Bot policy class (`"Fuzz"`, `"Search"`, or `"Scripted"`).
    #[serde(default = "default_fuzz_bot_class")]
    pub bot_class: aetheria_verify::BotClass,
    /// Optional explicit `rayon` thread count.
    #[serde(default)]
    pub thread_count: Option<usize>,
}

const fn default_farm_total_sessions() -> u32 {
    4
}

const fn default_fuzz_bot_class() -> aetheria_verify::BotClass {
    aetheria_verify::BotClass::Fuzz
}

/// Result for `verify.farm_shard`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmShardResult {
    /// Serialized `aetheria_verify::FarmShardResult` JSON (with `shard_hash`).
    pub shard: Value,
}

/// Params for `verify.farm_merge`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmMergeParams {
    /// Shards returned by `verify.farm_shard` covering `0..total_shards`.
    pub shards: Vec<Value>,
}

/// Result for `verify.farm_merge`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmMergeResult {
    /// Merged canonical `aetheria_verify::PlaytestReport` JSON.
    pub report: Value,
}

/// Params for `studio.audit_worktree`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StudioAuditWorktreeParams {
    /// Agent role: `"systems"`, `"level_design"`, `"balance"`, or `"qa"`.
    pub role: String,
    /// Relative paths of files changed in the worktree.
    pub changed_files: Vec<String>,
}

/// Result for `studio.audit_worktree`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StudioAuditWorktreeResult {
    /// Serialized `aetheria_verify::WorktreeAuditReport` JSON.
    pub report: Value,
}

// ---------------------------------------------------------------------------
// Horizon 4: audio.inspect, ui.validate
// ---------------------------------------------------------------------------

/// Params for `audio.inspect`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInspectParams {
    /// Optional project directory path containing `tables/audio.toml` (and optional `assets/manifest.toml`).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative path to the audio table TOML inside `project_path` (defaults to `"tables/audio.toml"`).
    #[serde(default)]
    pub table_path: Option<String>,
    /// Optional inline `tables/audio.toml` TOML content (overrides disk reading when provided).
    #[serde(default)]
    pub table_toml: Option<String>,
    /// Optional inline `assets/manifest.toml` TOML content for cross-checking asset references.
    #[serde(default)]
    pub manifest_toml: Option<String>,
    /// When `true`, runs a deterministic dry-run cue dispatch through `NullAudioBackend`.
    #[serde(default)]
    pub dry_run: bool,
    /// Optional cue IDs to trigger during `dry_run` (defaults to all declared cues in sorted order).
    #[serde(default)]
    pub dry_run_cues: Option<Vec<String>>,
    /// Optional presentation seed for `AudioPlanner` during `dry_run`.
    #[serde(default)]
    pub dry_run_seed: Option<u64>,
    /// Optional listener world position `[x, y]` during `dry_run` (defaults to `[0.0, 0.0]`).
    #[serde(default)]
    pub listener: Option<[f32; 2]>,
}

/// Summary row for a single `[cue.<id>]` entry returned by `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioCueSummary {
    /// Cue identifier.
    pub id: String,
    /// Manifest asset ID.
    pub asset: String,
    /// Target mixer bus.
    pub bus: aetheria_audio::AudioBus,
    /// Linear gain multiplier.
    pub gain: f32,
    /// Presentation-only pitch jitter range.
    pub pitch_jitter: f32,
    /// Minimum retrigger debounce interval in milliseconds.
    pub min_interval_ms: u32,
    /// Maximum concurrent active voices.
    pub max_voices: u32,
    /// Spatial attenuation falloff radius (`0.0` = non-spatial).
    pub spatial_falloff_radius: f32,
}

/// Summary row for a single `[bgm.<id>]` entry returned by `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BgmTrackSummary {
    /// Track identifier.
    pub id: String,
    /// Manifest asset ID.
    pub asset: String,
    /// Target mixer bus.
    pub bus: aetheria_audio::AudioBus,
    /// Linear gain multiplier.
    pub gain: f32,
    /// Whether the track loops continuously.
    pub looping: bool,
    /// Default crossfade duration in milliseconds.
    pub crossfade_ms: u32,
}

/// Result for `audio.inspect`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioInspectResult {
    /// `true` iff no blocking (`error`/`fatal`) diagnostics occurred.
    pub ok: bool,
    /// Mixer bus gains parsed from `[buses]` (or defaults on parse error).
    pub buses: aetheria_audio::AudioBusesSpec,
    /// Declared SFX cues sorted deterministically by ID.
    pub cues: Vec<AudioCueSummary>,
    /// Declared BGM tracks sorted deterministically by ID.
    pub bgm: Vec<BgmTrackSummary>,
    /// Structured validation diagnostics sorted deterministically.
    pub diagnostics: Vec<Diagnostic>,
    /// Recorded dry-run audio events from `NullAudioBackend` (present when `dry_run == true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run_events: Option<Vec<aetheria_audio::RecordedAudioEvent>>,
}

/// Params for `ui.validate`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidateParams {
    /// Optional project directory path containing `ui/*.toml` (and optional `i18n/en.toml`).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative path to a single UI screen TOML inside `project_path`.
    #[serde(default)]
    pub screen_path: Option<String>,
    /// Optional relative directory inside `project_path` to scan for `*.toml` screens (defaults to `"ui"`).
    #[serde(default)]
    pub ui_dir: Option<String>,
    /// Optional inline `ui/*.toml` screen TOML content (overrides disk screen scanning).
    #[serde(default)]
    pub screen_toml: Option<String>,
    /// Optional inline primary locale TOML content.
    #[serde(default)]
    pub locale_toml: Option<String>,
    /// Optional inline fallback locale TOML content.
    #[serde(default)]
    pub fallback_locale_toml: Option<String>,
    /// Optional relative path to a primary locale TOML inside `project_path`.
    #[serde(default)]
    pub locale_path: Option<String>,
    /// Optional target viewport width in pixels (default `640`).
    #[serde(default)]
    pub viewport_w: Option<u32>,
    /// Optional target viewport height in pixels (default `360`).
    #[serde(default)]
    pub viewport_h: Option<u32>,
    /// Optional center gameplay safe-zone percentage (default `50`).
    #[serde(default)]
    pub center_zone_pct: Option<u8>,
    /// Optional maximum allowed center safe-zone occlusion percentage (default `15.0`).
    #[serde(default)]
    pub max_center_occlusion_pct: Option<f32>,
    /// Optional JSON data context string evaluated for dynamic binding layout/clipping checks.
    #[serde(default)]
    pub context_json: Option<String>,
}

/// Structured diagnostic entry returned by `ui.validate`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiScreenDiagnostic {
    /// Source file path or `"<inline>"`.
    pub file: String,
    /// Optional parsed screen ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_id: Option<String>,
    /// Diagnostic severity (`warning` or `error`).
    pub severity: aetheria_ui::UiDiagnosticSeverity,
    /// Machine-readable diagnostic code (`snake_case`).
    pub code: String,
    /// Optional primary widget ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_id: Option<String>,
    /// Human-readable message.
    pub message: String,
}

/// Per-screen summary returned inside `ui.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiScreenValidationSummary {
    /// Source file path or `"<inline>"`.
    pub file: String,
    /// Screen identifier.
    pub screen_id: String,
    /// `true` iff zero error diagnostics occurred for this screen.
    pub ok: bool,
    /// Percentage (`0.0..=100.0`) of the center gameplay safe zone occluded by visible widgets.
    pub center_occlusion_pct: f32,
    /// Missing i18n keys (sorted, deduplicated).
    pub missing_i18n_keys: Vec<String>,
    /// Out-of-bounds widget IDs (sorted, deduplicated).
    pub out_of_bounds_widgets: Vec<String>,
    /// Widget IDs with clipped text (sorted, deduplicated).
    pub clipped_text_widgets: Vec<String>,
    /// Overlapping interactive button pairs.
    pub overlapping_button_pairs: Vec<(String, String)>,
    /// Number of emitted `UiDrawCmd` commands from layout solving.
    pub draw_command_count: usize,
    /// Diagnostics scoped to this screen.
    pub diagnostics: Vec<UiScreenDiagnostic>,
}

/// Result for `ui.validate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiValidateResult {
    /// `true` iff every validated screen had zero error diagnostics.
    pub ok: bool,
    /// Per-screen validation summaries in deterministic order.
    pub screens: Vec<UiScreenValidationSummary>,
    /// Maximum `center_occlusion_pct` observed across validated screens.
    pub center_occlusion_pct: f32,
    /// Aggregated diagnostics across all validated screens and input files.
    pub diagnostics: Vec<UiScreenDiagnostic>,
}
