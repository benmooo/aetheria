//! Static command catalog and lookup functions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capability::Capability;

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
    // world (11)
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
    cmd_meta!(
        "world",
        "world.trace",
        "aetheria_world_trace",
        Capability::Read,
        false,
        "Produce a causal tick trace correlating ECS deltas, sim events, physics events, and violations."
    ),
    cmd_meta!(
        "world",
        "world.batch",
        "aetheria_world_batch",
        Capability::Mutate,
        true,
        "Execute a command sequence with optional atomic rollback and dry-run simulation."
    ),
    cmd_meta!(
        "world",
        "world.query_filtered",
        "aetheria_world_query_filtered",
        Capability::Read,
        false,
        "Execute a composable read-only entity query sorted strictly by EntityId."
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
    // spec (5)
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
    cmd_meta!(
        "spec",
        "spec.diff",
        "aetheria_spec_diff",
        Capability::Read,
        false,
        "Compute deterministic field-level TOML hot-reload diff between baseline and candidate specs."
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
    cmd_meta!(
        "verify",
        "verify.bisect",
        "aetheria_verify_bisect",
        Capability::Verify,
        false,
        "Logarithmic bisection locating the first invariant violation or hash divergence tick."
    ),
    cmd_meta!(
        "verify",
        "verify.branch_compare",
        "aetheria_verify_branch_compare",
        Capability::Verify,
        false,
        "Fork two replay branches at a tick and compare hashes, events, and metric deltas."
    ),
    cmd_meta!(
        "verify",
        "verify.auto_repair",
        "aetheria_verify_auto_repair",
        Capability::Mutate,
        true,
        "Generate, preflight-verify, rank, and optionally apply deterministic minimal world repairs."
    ),
    // perceive (4)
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
    cmd_meta!(
        "perceive",
        "perceive.graph",
        "aetheria_perceive_graph",
        Capability::Read,
        false,
        "Build deterministic token-budgeted semantic world graph with spatial and reachability edges."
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
    // ui (2) — Horizon 4 + stateful interactive inspection
    cmd_meta!(
        "ui",
        "ui.validate",
        "aetheria_ui_validate",
        Capability::Read,
        false,
        "Validate ui/*.toml layout bounds, i18n keys, focus graph, and gameplay safe-zone occlusion."
    ),
    cmd_meta!(
        "ui",
        "ui.inspect",
        "aetheria_ui_inspect",
        Capability::Read,
        false,
        "Solve UI layout and inspect stateful ScrollView, TextInput, and Slider interactions."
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
    // pcg (1) — Deterministic procedural content generation
    cmd_meta!(
        "pcg",
        "pcg.generate",
        "aetheria_pcg_generate",
        Capability::Read,
        false,
        "Generate deterministic WFC or BSP dungeon layouts with BFS reachability verification."
    ),
    // scene (1) — Atomic multi-entity scene patching
    cmd_meta!(
        "scene",
        "scene.patch",
        "aetheria_scene_patch",
        Capability::Mutate,
        true,
        "Apply atomic prefab spawn, reparent, transform, and component patches with dry-run diff and invariant preflight."
    ),
    // qa (1) — Protocol QA Audit
    cmd_meta!(
        "qa",
        "qa.audit",
        "aetheria_qa_audit",
        Capability::Read,
        false,
        "Audit production file LOC limits, sim crate dependency boundaries, and unused workspace deps."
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
