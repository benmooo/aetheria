//! Horizon 6 & Horizon 7 command implementations for `aetheria-protocol`:
//! - `asset.ingest` (`aetheria_spec::ingest`)
//! - `bench.agent` (`aetheria_verify::agent_bench`)
//! - `verify.feel` (`aetheria_verify::feel`)
//! - `net.session` (`aetheria_net::{RollbackSession, SimFaultMesh}`)
//! - `verify.net_fuzz` (lightweight multi-peer `SimFaultMesh` fuzz runner + `.netrepro.json`)
//! - `build.package` (release bundle + `release_manifest.json` + gzipped WASM size budget gate)
//! - `profile.capture` (`aetheria_sim::Profiler` + `aetheria_render::RenderProfiler`)

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use aetheria_blueprint::{blueprint_schema_registry, build_blueprint_sim};
use aetheria_math::{StateHash, Tick};
use aetheria_net::{
    FaultProfile, NetReproBundle, RollbackConfig, RollbackEvent, RollbackSession, RollbackStats,
    SimFaultMesh, SimFaultStats, SimFaultTransport,
};
use aetheria_perception::{LayerMask, RectF32, build_draw_list};
use aetheria_render::{
    CANONICAL_RENDER_PASSES, ProfileCategory, ProfileSummary, RenderBackend, RenderProfiler,
    RenderTargetConfig, SoftwareDrawListBackend,
};
use aetheria_sim::{
    CANONICAL_TICK_PHASES, InputFrame, Profiler, SimRunner, SimWorld, tick_phase_name,
};
use aetheria_spec::ingest::{
    AudioNormMode, DitherMode, IngestConfig, IngestInputFile, NormalHeightMode, PaletteMode,
    ProcessedAsset, SpriteNormalLink, canonicalize_under_root, commit_ingest_outputs_atomic,
    ingest_assets, write_file_atomic,
};
use aetheria_spec::{AssetManifest, Diagnostic, compile_project, is_safe_relative_path};
use aetheria_verify::agent_bench::{
    AgentBenchReport, TaskManifest, TaskMetrics, list_agent_tasks, load_baseline_report,
    run_agent_bench_suite, run_task_oracle,
};
use aetheria_verify::feel::{
    FeelBands, FeelConfig, FeelReport, evaluate_default_roguelike_feel, evaluate_project_feel,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;
use crate::session::{EMBEDDED_BLUEPRINT_URI, decode_base64};

/// Default runtime WASM gzipped release budget (`2.5 MiB`, ADR-0012 §4.1).
pub const DEFAULT_MAX_RUNTIME_GZIP_BYTES: u64 = 2_621_440;
/// Default benchmark suite directory relative to workspace root.
pub const DEFAULT_BENCH_SUITE_DIR: &str = "benchmarks/agent_tasks";
/// Default MIT license notice written into packaged release bundles.
pub const DEFAULT_LICENSE_NOTICE: &str =
    "Aetheria Engine — Licensed under the MIT License.\nGame project assets and scripts retain their respective project licenses.\n";

// ---------------------------------------------------------------------------
// Local rollback session state owned by SessionManager
// ---------------------------------------------------------------------------

/// Active local multi-peer rollback session backed by [`SimFaultMesh`].
pub struct LocalNetSession {
    pub session_id: String,
    pub num_players: u8,
    pub seed: u64,
    pub level_id: String,
    pub fault_profile: FaultProfile,
    pub mesh: SimFaultMesh,
    pub peers: Vec<RollbackSession<SimWorld, SimFaultTransport>>,
}

// ---------------------------------------------------------------------------
// 1. asset.ingest
// ---------------------------------------------------------------------------

/// Inline raw file payload supplied to `asset.ingest` (useful for MCP / diskless calls).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestInlineFile {
    /// Optional explicit asset ID (derived from file stem when omitted).
    #[serde(default)]
    pub id: Option<String>,
    /// Project-relative destination path (e.g., `"assets/sprites/hero.png"`).
    pub path: String,
    /// Optional asset kind override (`"spritesheet"`, `"texture"`, `"audio"`, `"normal_map"`).
    #[serde(default)]
    pub kind: Option<String>,
    /// Base64-encoded raw PNG or WAV bytes.
    pub bytes_b64: String,
}

/// Params for `asset.ingest`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestParams {
    /// Project directory root (`ERR_PATH_ESCAPE` enforced on all relative paths).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional relative input directory to scan for raw `*.png` / `*.wav` files.
    #[serde(default)]
    pub input_dir: Option<String>,
    /// Optional explicit list of project-relative PNG/WAV paths to ingest.
    #[serde(default)]
    pub input_paths: Vec<String>,
    /// Optional inline base64-encoded PNG/WAV inputs.
    #[serde(default)]
    pub inline_files: Option<Vec<AssetIngestInlineFile>>,
    /// Palette mode (`report` default; opt-in `quantize`).
    #[serde(default)]
    pub mode: Option<PaletteMode>,
    /// Dithering kernel when `mode == quantize` (`none` or `bayer4x4`).
    #[serde(default)]
    pub dither: Option<DitherMode>,
    /// Dithering strength in sRGB channel units (`0.0..=64.0`).
    #[serde(default)]
    pub dither_strength: Option<f32>,
    /// Maximum allowed squared CIE76 Lab distance in `report` mode.
    #[serde(default)]
    pub max_palette_distance_sq: Option<f32>,
    /// Minimum alpha (`0..=255`) treating a pixel as opaque.
    #[serde(default)]
    pub alpha_threshold: Option<u8>,
    /// Whether to alpha-trim transparent borders and clear stray semi-transparent pixels.
    #[serde(default)]
    pub alpha_trim: Option<bool>,
    /// Optional sprite grid cell width in pixels.
    #[serde(default)]
    pub cell_w: Option<u32>,
    /// Optional sprite grid cell height in pixels.
    #[serde(default)]
    pub cell_h: Option<u32>,
    /// Whether to synthesize Sobel 2D normal maps (`true` default).
    #[serde(default)]
    pub generate_normals: Option<bool>,
    /// Heightfield source for Sobel normal synthesis (`luminance`, `alpha-bevel`, `hybrid`).
    #[serde(default)]
    pub normal_mode: Option<NormalHeightMode>,
    /// Gradient scale factor controlling normal steepness.
    #[serde(default)]
    pub normal_strength: Option<f32>,
    /// Whether to extract per-frame auto-colliders.
    #[serde(default)]
    pub extract_colliders: Option<bool>,
    /// WAV loudness normalization mode (`none`, `peak`, `rms`).
    #[serde(default)]
    pub audio_norm_mode: Option<AudioNormMode>,
    /// Target peak ceiling in dBFS.
    #[serde(default)]
    pub target_peak_dbfs: Option<f32>,
    /// Target RMS loudness in dBFS (when `audio_norm_mode == rms`).
    #[serde(default)]
    pub target_rms_dbfs: Option<f32>,
    /// Trim leading and trailing silence from WAV files.
    #[serde(default)]
    pub trim_audio_silence: Option<bool>,
    /// Optional inline `assets/manifest.toml` override supplying `[palette]` and existing entries.
    #[serde(default)]
    pub manifest_toml: Option<String>,
    /// When `true`, skip writing outputs atomically to disk.
    #[serde(default)]
    pub dry_run: bool,
}

/// Result for `asset.ingest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIngestResult {
    /// Per-asset processing summaries sorted canonically by asset `id`.
    pub processed: Vec<ProcessedAsset>,
    /// Sprite ↔ normal-map links emitted/preserved.
    pub normal_links: Vec<SpriteNormalLink>,
    /// Structured ingestion diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// Lowercase 64-character `BLAKE3` hex digest of the canonical `assets/manifest.toml`.
    pub manifest_hash: String,
    /// Relative paths committed to disk (empty when `dry_run == true`).
    pub files_written: Vec<String>,
    /// `true` when outputs were computed in memory without touching disk.
    pub dry_run: bool,
}

pub fn handle_asset_ingest(p: AssetIngestParams) -> Result<AssetIngestResult, ProtocolError> {
    let canon_root = resolve_optional_disk_root(p.project_path.as_deref())?;

    // Build ingestion config.
    let mut cfg = IngestConfig::default();
    if let Some(m) = p.mode {
        cfg.palette_mode = m;
    }
    if let Some(d) = p.dither {
        cfg.dither_mode = d;
    }
    if let Some(s) = p.dither_strength {
        cfg.dither_strength = s;
    }
    if let Some(d) = p.max_palette_distance_sq {
        cfg.max_palette_distance_sq = d;
    }
    if let Some(t) = p.alpha_threshold {
        cfg.alpha_threshold = t;
    }
    if let Some(a) = p.alpha_trim {
        cfg.alpha_trim = a;
    }
    cfg.cell_w = p.cell_w;
    cfg.cell_h = p.cell_h;
    if let Some(n) = p.generate_normals {
        cfg.generate_normals = n;
    }
    if let Some(nm) = p.normal_mode {
        cfg.normal_mode = nm;
    }
    if let Some(ns) = p.normal_strength {
        cfg.normal_strength = ns;
    }
    if let Some(ec) = p.extract_colliders {
        cfg.extract_colliders = ec;
    }
    if let Some(am) = p.audio_norm_mode {
        cfg.audio_norm_mode = am;
    }
    if let Some(pk) = p.target_peak_dbfs {
        cfg.target_peak_dbfs = pk;
    }
    if let Some(rms) = p.target_rms_dbfs {
        cfg.target_rms_dbfs = rms;
    }
    if let Some(tr) = p.trim_audio_silence {
        cfg.trim_audio_silence = tr;
    }

    // Gather raw inputs either from inline_files or from sandboxed disk paths.
    let mut inputs: Vec<IngestInputFile> = Vec::new();
    if let Some(inline_files) = p.inline_files {
        for f in inline_files {
            if !is_safe_relative_path(&f.path) || f.path.contains('\0') {
                return Err(ProtocolError::path_escape(format!(
                    "ERR_PATH_ESCAPE: unsafe asset path `{}`",
                    f.path
                )));
            }
            let bytes = decode_base64(&f.bytes_b64).map_err(|msg| {
                ProtocolError::invalid_params(format!("invalid base64 for `{}`: {msg}", f.path))
            })?;
            inputs.push(IngestInputFile {
                id: f.id,
                path: f.path,
                kind: f.kind,
                bytes,
            });
        }
    } else if let Some(ref root) = canon_root {
        let mut rel_paths: Vec<String> = Vec::new();
        if !p.input_paths.is_empty() {
            for rel in &p.input_paths {
                let _ = canonicalize_under_root(root, rel).map_err(map_ingest_err)?;
                rel_paths.push(rel.replace('\\', "/"));
            }
        } else {
            let scan_rel = p.input_dir.as_deref().unwrap_or("assets");
            let scan_dir = canonicalize_under_root(root, scan_rel).map_err(map_ingest_err)?;
            if scan_dir.is_dir() {
                collect_asset_files_recursive(root, &scan_dir, &mut rel_paths)?;
            } else {
                return Err(ProtocolError::invalid_params(format!(
                    "asset input directory `{scan_rel}` not found inside `{}`",
                    root.display()
                )));
            }
        }
        rel_paths.sort();
        rel_paths.dedup();
        for rel in rel_paths {
            let resolved = canonicalize_under_root(root, &rel).map_err(map_ingest_err)?;
            let bytes = read_file_bytes(&resolved)?;
            inputs.push(IngestInputFile {
                id: None,
                path: rel,
                kind: None,
                bytes,
            });
        }
    } else {
        return Err(ProtocolError::invalid_params(
            "asset.ingest requires either a disk `project_path` or `inline_files`",
        ));
    }

    // Load existing manifest (inline override or disk).
    let existing_manifest: AssetManifest = if let Some(ref man_src) = p.manifest_toml {
        toml::from_str(man_src).map_err(|e| {
            ProtocolError::new(
                ErrorCode::ErrSpecValidation,
                format!("failed parsing inline manifest_toml: {e}"),
            )
        })?
    } else if let Some(ref root) = canon_root {
        let man_path = canonicalize_under_root(root, "assets/manifest.toml").map_err(map_ingest_err)?;
        if man_path.is_file() {
            let raw = std::fs::read_to_string(&man_path).map_err(|e| {
                ProtocolError::new(ErrorCode::ErrInternal, format!("failed reading manifest: {e}"))
            })?;
            toml::from_str(&raw).map_err(|e| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    format!("failed parsing assets/manifest.toml: {e}"),
                )
            })?
        } else {
            AssetManifest::default()
        }
    } else {
        AssetManifest::default()
    };

    // Load existing sprite TOML descriptors so animation clips are preserved.
    let mut existing_sprites = BTreeMap::new();
    if let Some(ref root) = canon_root {
        let sprites_dir = canonicalize_under_root(root, "assets/sprites").map_err(map_ingest_err)?;
        if sprites_dir.is_dir() {
            let entries = std::fs::read_dir(&sprites_dir).map_err(|e| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("failed reading assets/sprites: {e}"),
                )
            })?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("toml")
                    && let Ok(rel) = path.strip_prefix(root)
                    && let Ok(content) = std::fs::read_to_string(&path)
                {
                    existing_sprites.insert(rel.to_string_lossy().replace('\\', "/"), content);
                }
            }
        }
    }

    let output = ingest_assets(&inputs, &existing_manifest, &existing_sprites, &cfg)
        .map_err(map_ingest_err)?;

    let mut files_written = Vec::new();
    if !p.dry_run
        && let Some(ref root) = canon_root
    {
        let written_paths = commit_ingest_outputs_atomic(root, &output).map_err(map_ingest_err)?;
        for full in written_paths {
            let rel = full
                .strip_prefix(root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| full.display().to_string());
            files_written.push(rel);
        }
        files_written.sort();
    }

    Ok(AssetIngestResult {
        processed: output.processed,
        normal_links: output.normal_links,
        diagnostics: output.diagnostics,
        manifest_hash: output.manifest_hash.to_hex(),
        files_written,
        dry_run: p.dry_run || canon_root.is_none(),
    })
}

fn map_ingest_err(err: aetheria_spec::ingest::IngestError) -> ProtocolError {
    match err.code() {
        "ERR_PATH_ESCAPE" => ProtocolError::path_escape(err.to_string()),
        "ERR_INVALID_PNG" | "ERR_INVALID_WAV" | "ERR_INVALID_INGEST_CONFIG" => {
            ProtocolError::invalid_params(err.to_string())
        }
        _ => ProtocolError::new(ErrorCode::ErrInternal, err.to_string()),
    }
}

fn collect_asset_files_recursive(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
) -> Result<(), ProtocolError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir failed: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir entry: {e}")))?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_asset_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
            if matches!(ext.as_deref(), Some("png" | "wav")) {
                let rel = path
                    .strip_prefix(root)
                    .map_err(|_| ProtocolError::path_escape("asset path escaped root"))?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. bench.agent
// ---------------------------------------------------------------------------

/// Params for `bench.agent`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchAgentParams {
    /// Benchmark suite directory (defaults to `"benchmarks/agent_tasks"`).
    #[serde(default)]
    pub suite_dir: Option<String>,
    /// When `true`, list and validate task manifests without running oracles.
    #[serde(default)]
    pub list: bool,
    /// Optional single task ID to evaluate.
    #[serde(default)]
    pub task_id: Option<String>,
    /// When `true`, run the full 12-task benchmark suite (default when neither `list` nor `task_id` is set).
    #[serde(default)]
    pub suite: bool,
    /// Evaluate tasks with their `reference/` solution overlay (`true` default).
    #[serde(default = "default_true")]
    pub use_reference: bool,
    /// Optional overlay directory applied when running a single `task_id`.
    #[serde(default)]
    pub overlay_dir: Option<String>,
    /// When `true`, attach `baseline.json` if present.
    #[serde(default)]
    pub include_baseline: bool,
}

impl Default for BenchAgentParams {
    fn default() -> Self {
        Self {
            suite_dir: None,
            list: false,
            task_id: None,
            suite: false,
            use_reference: true,
            overlay_dir: None,
            include_baseline: false,
        }
    }
}

/// Result for `bench.agent`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchAgentResult {
    /// Benchmark suite version.
    pub suite_version: u32,
    /// Total tasks listed or evaluated.
    pub total_tasks: usize,
    /// Tasks whose oracle passed (0 when `list == true`).
    pub passed_tasks: usize,
    /// Pass rate (`0.0..=1.0`).
    pub pass_rate: f64,
    /// Median oracle wall time in milliseconds.
    pub median_wall_ms: u64,
    /// Median estimated perception tokens (`bytes / 4`).
    pub median_tokens: u64,
    /// Evaluated per-task metrics (empty when `list == true`).
    pub tasks: Vec<TaskMetrics>,
    /// Task manifests (populated when `list == true`).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub task_manifests: Vec<TaskManifest>,
    /// Optional committed baseline report.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub baseline: Option<AgentBenchReport>,
}

pub fn handle_bench_agent(p: BenchAgentParams) -> Result<BenchAgentResult, ProtocolError> {
    let suite_dir = PathBuf::from(p.suite_dir.as_deref().unwrap_or(DEFAULT_BENCH_SUITE_DIR));
    let baseline = if p.include_baseline && suite_dir.join("baseline.json").is_file() {
        Some(
            load_baseline_report(&suite_dir)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?,
        )
    } else {
        None
    };

    if p.list {
        let manifests = list_agent_tasks(&suite_dir)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
        return Ok(BenchAgentResult {
            suite_version: aetheria_verify::AGENT_BENCH_SUITE_VERSION,
            total_tasks: manifests.len(),
            passed_tasks: 0,
            pass_rate: 0.0,
            median_wall_ms: 0,
            median_tokens: 0,
            tasks: Vec::new(),
            task_manifests: manifests,
            baseline,
        });
    }

    if let Some(ref task_id) = p.task_id {
        if !is_safe_relative_path(task_id) || task_id.contains('/') || task_id.contains('\\') {
            return Err(ProtocolError::path_escape(format!(
                "ERR_PATH_ESCAPE: invalid task_id `{task_id}`"
            )));
        }
        let manifests = list_agent_tasks(&suite_dir)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
        let manifest = manifests
            .iter()
            .find(|m| m.task_id == *task_id)
            .ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown benchmark task_id `{task_id}`"))
            })?;
        let ref_dir = suite_dir.join(&manifest.task_id).join("reference");
        let overlay_path_owned: Option<PathBuf> = if let Some(ref ov) = p.overlay_dir {
            Some(PathBuf::from(ov))
        } else if p.use_reference {
            Some(ref_dir)
        } else {
            None
        };
        let metrics = run_task_oracle(&suite_dir, manifest, overlay_path_owned.as_deref())
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let report = AgentBenchReport::from_tasks(vec![metrics]);
        return Ok(BenchAgentResult {
            suite_version: report.suite_version,
            total_tasks: report.total_tasks,
            passed_tasks: report.passed_tasks,
            pass_rate: report.pass_rate,
            median_wall_ms: report.median_wall_ms,
            median_tokens: report.median_tokens,
            tasks: report.tasks,
            task_manifests: Vec::new(),
            baseline,
        });
    }

    let report = run_agent_bench_suite(&suite_dir, p.use_reference)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
    Ok(BenchAgentResult {
        suite_version: report.suite_version,
        total_tasks: report.total_tasks,
        passed_tasks: report.passed_tasks,
        pass_rate: report.pass_rate,
        median_wall_ms: report.median_wall_ms,
        median_tokens: report.median_tokens,
        tasks: report.tasks,
        task_manifests: Vec::new(),
        baseline,
    })
}

// ---------------------------------------------------------------------------
// 3. verify.feel
// ---------------------------------------------------------------------------

/// Params for `verify.feel`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFeelParams {
    /// Project directory (`games/crypt_roguelike`, `games/skybound_platformer`) or `"embedded://blueprint"`.
    #[serde(default)]
    pub project_path: Option<String>,
    /// Optional explicit level ID override.
    #[serde(default)]
    pub level_id: Option<String>,
    /// Deterministic base seed.
    #[serde(default)]
    pub base_seed: Option<u64>,
    /// Number of deterministic seeds to evaluate.
    #[serde(default)]
    pub seed_count: Option<u32>,
    /// Maximum ticks simulated per seed.
    #[serde(default)]
    pub max_ticks: Option<u64>,
    /// Optional explicit healthy bands overriding `invariants/feel.toml`.
    #[serde(default)]
    pub bands_override: Option<FeelBands>,
}

pub fn handle_verify_feel(p: VerifyFeelParams) -> Result<FeelReport, ProtocolError> {
    let mut cfg = FeelConfig::default();
    if let Some(level) = p.level_id {
        cfg.level_id = Some(level);
    }
    if let Some(seed) = p.base_seed {
        cfg.base_seed = seed;
    }
    if let Some(count) = p.seed_count {
        cfg.seed_count = count;
    }
    if let Some(ticks) = p.max_ticks {
        cfg.max_ticks = ticks;
    }
    if let Some(bands) = p.bands_override {
        cfg.bands_override = Some(bands);
    }

    match resolve_optional_disk_root(p.project_path.as_deref())? {
        Some(root) => evaluate_project_feel(&root, &cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string())),
        None => evaluate_default_roguelike_feel(&cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string())),
    }
}

// ---------------------------------------------------------------------------
// 4. net.session
// ---------------------------------------------------------------------------

/// Operation executed by `net.session`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetSessionAction {
    /// Create a local multi-peer `RollbackSession` mesh over `SimFaultMesh`.
    Start,
    /// Advance all peers by `ticks` using optional per-peer inputs.
    Step,
    /// Inspect peer ticks, hashes, rollback stats, and fault mesh counters.
    Inspect,
    /// Tear down and drop the local session.
    Teardown,
}

/// Params for `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionParams {
    /// Session action (`start`, `step`, `inspect`, `teardown`).
    pub action: NetSessionAction,
    /// Session identifier (required for `step`, `inspect`, `teardown`).
    #[serde(default)]
    pub session_id: Option<String>,
    /// Number of peers (`2..=4`, default `2`).
    #[serde(default)]
    pub num_players: Option<u8>,
    /// Deterministic seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Fault preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`).
    #[serde(default)]
    pub profile: Option<String>,
    /// Max rollback window in ticks (default `8`).
    #[serde(default)]
    pub max_rollback_ticks: Option<u32>,
    /// Fixed input delay in ticks (default `2`).
    #[serde(default)]
    pub input_delay_ticks: Option<u32>,
    /// Checksum exchange interval in ticks (default `30`).
    #[serde(default)]
    pub sync_check_interval_ticks: Option<u32>,
    /// Max prediction stall window in ticks (default `12`).
    #[serde(default)]
    pub max_prediction_stall_ticks: Option<u32>,
    /// Number of ticks to advance on `step` (default `1`).
    #[serde(default)]
    pub ticks: Option<u32>,
    /// Optional per-player inputs used on `step`.
    #[serde(default)]
    pub inputs: Vec<InputFrame>,
}

/// Event entry emitted by `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionEventView {
    /// Local player ID of the peer that emitted this event.
    pub peer_id: u8,
    /// Event kind (`rollback_executed`, `checksum_ok`, `desync_detected`, `peer_stalled`, `peer_reconnected`).
    pub kind: String,
    /// Relevant simulation tick, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<u64>,
    /// Structured event payload.
    pub detail: Value,
}

/// Result for `net.session`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetSessionResult {
    /// Stable local session identifier.
    pub session_id: String,
    /// Lifecycle status (`"active"` or `"closed"`).
    pub status: String,
    /// Peer 0 simulation tick.
    pub tick: u64,
    /// Current tick of every peer.
    pub peer_ticks: Vec<u64>,
    /// Current `BLAKE3` state hash hex of every peer.
    pub peer_hashes: Vec<String>,
    /// Number of players in the session.
    pub num_players: u8,
    /// Active fault profile parameters.
    pub fault_profile: FaultProfile,
    /// Cumulative rollback stats per peer.
    pub rollback_stats: Vec<RollbackStatsView>,
    /// Cumulative fault-mesh stats.
    pub mesh_stats: SimFaultStatsView,
    /// Rollback events emitted during this call.
    pub events: Vec<NetSessionEventView>,
}

/// `JsonSchema`-enabled mirror of [`RollbackStats`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RollbackStatsView {
    pub ticks_advanced: u64,
    pub stall_ticks: u64,
    pub rollbacks_executed: u64,
    pub ticks_replayed: u64,
    pub max_rollback_depth: u32,
    pub over_budget_rollbacks: u64,
    pub checksums_sent: u64,
    pub checksums_ok: u64,
    pub desyncs_detected: u64,
    pub cues_suppressed: u64,
    pub packets_sent: u64,
    pub packets_received: u64,
    pub packets_ignored: u64,
}

impl From<RollbackStats> for RollbackStatsView {
    fn from(s: RollbackStats) -> Self {
        Self {
            ticks_advanced: s.ticks_advanced,
            stall_ticks: s.stall_ticks,
            rollbacks_executed: s.rollbacks_executed,
            ticks_replayed: s.ticks_replayed,
            max_rollback_depth: s.max_rollback_depth,
            over_budget_rollbacks: s.over_budget_rollbacks,
            checksums_sent: s.checksums_sent,
            checksums_ok: s.checksums_ok,
            desyncs_detected: s.desyncs_detected,
            cues_suppressed: s.cues_suppressed,
            packets_sent: s.packets_sent,
            packets_received: s.packets_received,
            packets_ignored: s.packets_ignored,
        }
    }
}

/// `JsonSchema`-enabled mirror of [`SimFaultStats`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimFaultStatsView {
    pub packets_sent: u64,
    pub packets_delivered: u64,
    pub packets_dropped: u64,
    pub packets_reordered: u64,
    pub packets_duplicated: u64,
}

impl From<SimFaultStats> for SimFaultStatsView {
    fn from(s: SimFaultStats) -> Self {
        Self {
            packets_sent: s.packets_sent,
            packets_delivered: s.packets_delivered,
            packets_reordered: s.packets_reordered,
            packets_dropped: s.packets_dropped,
            packets_duplicated: s.packets_duplicated,
        }
    }
}

pub fn handle_net_session(
    net_sessions: &mut BTreeMap<String, LocalNetSession>,
    next_seq: &mut u64,
    p: NetSessionParams,
) -> Result<NetSessionResult, ProtocolError> {
    match p.action {
        NetSessionAction::Start => {
            let num_players = p.num_players.unwrap_or(2);
            let seed = p.seed.unwrap_or(42);
            let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
            let (_, fault_profile) =
                parse_fault_profile(p.profile.as_deref().unwrap_or("lan_clean"))?;
            let max_rb = p.max_rollback_ticks.unwrap_or(8);
            let delay = p.input_delay_ticks.unwrap_or(2);
            let sync_interval = p.sync_check_interval_ticks.unwrap_or(30);
            let max_stall = p.max_prediction_stall_ticks.unwrap_or(12);

            let (mesh, peers) = create_rollback_peers(
                &level_id,
                seed,
                num_players,
                fault_profile,
                max_rb,
                delay,
                sync_interval,
                max_stall,
            )?;

            let session_id = format!("net_{:04}", *next_seq);
            *next_seq = next_seq.saturating_add(1);
            let session = LocalNetSession {
                session_id: session_id.clone(),
                num_players,
                seed,
                level_id,
                fault_profile,
                mesh,
                peers,
            };
            let res = snapshot_net_session(&session, "active", Vec::new());
            net_sessions.insert(session_id, session);
            Ok(res)
        }
        NetSessionAction::Step => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `step` requires `session_id`")
            })?;
            let session = net_sessions.get_mut(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            let count = p.ticks.unwrap_or(1).max(1);
            let mut events = Vec::new();
            for _ in 0..count {
                session.mesh.advance_tick();
                for (idx, peer) in session.peers.iter_mut().enumerate() {
                    let pid = idx as u8;
                    let input = p
                        .inputs
                        .iter()
                        .find(|f| f.player_id == pid)
                        .copied()
                        .unwrap_or_else(|| InputFrame::neutral(pid));
                    let emitted = peer
                        .advance_tick(input)
                        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
                    for ev in emitted {
                        events.push(convert_rollback_event(pid, &ev));
                    }
                }
            }
            Ok(snapshot_net_session(session, "active", events))
        }
        NetSessionAction::Inspect => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `inspect` requires `session_id`")
            })?;
            let session = net_sessions.get(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            Ok(snapshot_net_session(session, "active", Vec::new()))
        }
        NetSessionAction::Teardown => {
            let sid = p.session_id.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params("net.session `teardown` requires `session_id`")
            })?;
            let session = net_sessions.remove(sid).ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown net session_id `{sid}`"))
            })?;
            Ok(snapshot_net_session(&session, "closed", Vec::new()))
        }
    }
}

fn snapshot_net_session(
    session: &LocalNetSession,
    status: &str,
    events: Vec<NetSessionEventView>,
) -> NetSessionResult {
    let peer_ticks: Vec<u64> = session.peers.iter().map(|p| p.tick().as_u64()).collect();
    let peer_hashes: Vec<String> = session
        .peers
        .iter()
        .map(|p| {
            p.sim()
                .last_hash()
                .to_hex()
        })
        .collect();
    let rollback_stats: Vec<RollbackStatsView> = session
        .peers
        .iter()
        .map(|p| RollbackStatsView::from(p.stats()))
        .collect();
    NetSessionResult {
        session_id: session.session_id.clone(),
        status: status.to_string(),
        tick: peer_ticks.first().copied().unwrap_or(0),
        peer_ticks,
        peer_hashes,
        num_players: session.num_players,
        fault_profile: session.fault_profile,
        rollback_stats,
        mesh_stats: SimFaultStatsView::from(session.mesh.stats()),
        events,
    }
}

fn convert_rollback_event(peer_id: u8, ev: &RollbackEvent) -> NetSessionEventView {
    match ev {
        RollbackEvent::RollbackExecuted {
            from_tick,
            to_tick,
            depth,
        } => NetSessionEventView {
            peer_id,
            kind: "rollback_executed".to_string(),
            tick: Some(*to_tick),
            detail: serde_json::json!({
                "from_tick": from_tick,
                "to_tick": to_tick,
                "depth": depth,
            }),
        },
        RollbackEvent::ChecksumOk { tick, hash } => NetSessionEventView {
            peer_id,
            kind: "checksum_ok".to_string(),
            tick: Some(*tick),
            detail: serde_json::json!({ "hash": hash.to_hex() }),
        },
        RollbackEvent::DesyncDetected {
            tick,
            local_hash,
            remote_hash,
            ..
        } => NetSessionEventView {
            peer_id,
            kind: "desync_detected".to_string(),
            tick: Some(*tick),
            detail: serde_json::json!({
                "local_hash": local_hash.to_hex(),
                "remote_hash": remote_hash.to_hex(),
            }),
        },
        RollbackEvent::PeerStalled {
            player_id,
            missing_ticks,
        } => NetSessionEventView {
            peer_id,
            kind: "peer_stalled".to_string(),
            tick: None,
            detail: serde_json::json!({
                "player_id": player_id,
                "missing_ticks": missing_ticks,
            }),
        },
        RollbackEvent::PeerReconnected { player_id } => NetSessionEventView {
            peer_id,
            kind: "peer_reconnected".to_string(),
            tick: None,
            detail: serde_json::json!({ "player_id": player_id }),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn create_rollback_peers(
    level_id: &str,
    seed: u64,
    num_players: u8,
    fault_profile: FaultProfile,
    max_rollback_ticks: u32,
    input_delay_ticks: u32,
    sync_check_interval_ticks: u32,
    max_prediction_stall_ticks: u32,
) -> Result<(SimFaultMesh, Vec<RollbackSession<SimWorld, SimFaultTransport>>), ProtocolError> {
    let sample_cfg = RollbackConfig {
        num_players,
        local_player_id: 0,
        max_rollback_ticks,
        input_delay_ticks,
        sync_check_interval_ticks,
        max_prediction_stall_ticks,
        ..RollbackConfig::default()
    };
    sample_cfg
        .validate()
        .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;

    let mesh = SimFaultMesh::new(num_players, seed, fault_profile)
        .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;
    let max_retained = usize::try_from(max_prediction_stall_ticks)
        .unwrap_or(16)
        .saturating_add(16)
        .max(64);

    let mut peers = Vec::with_capacity(usize::from(num_players));
    for pid in 0..num_players {
        let sim = build_blueprint_sim(level_id, seed, 1, max_retained)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
        let spec_hash = sim.project().spec_hash.to_hex();
        let transport = mesh
            .create_transport(pid)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let cfg = RollbackConfig {
            local_player_id: pid,
            ..sample_cfg.clone()
        };
        let session = RollbackSession::new(sim, transport, cfg)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?
            .with_seed(seed)
            .with_spec_hash(spec_hash)
            .with_fault_profile(fault_profile);
        peers.push(session);
    }
    Ok((mesh, peers))
}

fn parse_fault_profile(name: &str) -> Result<(&'static str, FaultProfile), ProtocolError> {
    match name.trim().to_ascii_lowercase().as_str() {
        "perfect" => Ok(("perfect", FaultProfile::perfect())),
        "lan_clean" | "lan-clean" | "lan" => Ok(("lan_clean", FaultProfile::lan_clean())),
        "broadband_jitter" | "broadband-jitter" | "broadband" => {
            Ok(("broadband_jitter", FaultProfile::broadband_jitter()))
        }
        "mobile_poor" | "mobile-poor" | "mobile" => {
            Ok(("mobile_poor", FaultProfile::mobile_poor()))
        }
        other => Err(ProtocolError::invalid_params(format!(
            "unknown fault profile `{other}` (expected perfect|lan_clean|broadband_jitter|mobile_poor)"
        ))),
    }
}

// ---------------------------------------------------------------------------
// 5. verify.net_fuzz (clean hook over aetheria-net; swappable for aetheria_verify::net_fuzz)
// ---------------------------------------------------------------------------

/// Params for `verify.net_fuzz`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyNetFuzzParams {
    /// Optional project directory (used as root for `repro_dir` sandboxing when non-embedded).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Number of peers (`2..=4`, default `2`).
    #[serde(default)]
    pub num_players: Option<u8>,
    /// Deterministic seed (default `424242`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Number of simulation steps per peer (default `600`).
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Fault preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`; default `"mobile_poor"`).
    #[serde(default)]
    pub profile: Option<String>,
    /// Max rollback window in ticks (default `8`).
    #[serde(default)]
    pub max_rollback_ticks: Option<u32>,
    /// Fixed input delay in ticks (default `2`).
    #[serde(default)]
    pub input_delay_ticks: Option<u32>,
    /// Checksum exchange interval in ticks (default `30`).
    #[serde(default)]
    pub sync_check_interval_ticks: Option<u32>,
    /// Max prediction stall window in ticks (default `12`).
    #[serde(default)]
    pub max_prediction_stall_ticks: Option<u32>,
    /// Optional tick on which to inject a synthetic 1-bit divergence on peer 1 (diagnostic self-test).
    #[serde(default)]
    pub inject_desync_tick: Option<u64>,
    /// Optional output directory for emitted `*.netrepro.json` bundles on mismatch.
    #[serde(default)]
    pub repro_dir: Option<String>,
}

/// Desync record returned by `verify.net_fuzz`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetFuzzDesync {
    /// Tick where mismatch was detected.
    pub tick: u64,
    /// Peer ID that detected the mismatch.
    pub peer_id: u8,
    /// Local peer state hash hex.
    pub local_hash: String,
    /// Remote peer state hash hex.
    pub remote_hash: String,
    /// Optional path written for the `.netrepro.json` bundle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repro_path: Option<String>,
}

/// Result for `verify.net_fuzz`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyNetFuzzResult {
    /// `true` iff zero desyncs occurred and all peers converged on identical final hashes.
    pub passed: bool,
    /// Preset name applied.
    pub profile: String,
    /// Exact fault profile parameters.
    pub fault_profile: FaultProfile,
    /// Number of peers simulated.
    pub num_players: u8,
    /// Deterministic seed.
    pub seed: u64,
    /// Simulation ticks requested per peer.
    pub ticks_per_peer: u64,
    /// Combined peer-ticks executed (`sum(peer.tick())`).
    pub peer_ticks: u64,
    /// Final state hash hex for each peer.
    pub final_hashes: Vec<String>,
    /// Total rollbacks executed across all peers.
    pub rollbacks_executed: u64,
    /// Deepest rollback across all peers.
    pub max_rollback_depth: u32,
    /// Total checksum confirmations across all peers.
    pub checksums_ok: u64,
    /// Cumulative fault-mesh packet statistics.
    pub mesh_stats: SimFaultStatsView,
    /// Any detected desyncs.
    pub desyncs: Vec<NetFuzzDesync>,
    /// Paths to emitted `.netrepro.json` files.
    pub repro_paths: Vec<String>,
}

pub fn handle_verify_net_fuzz(p: VerifyNetFuzzParams) -> Result<VerifyNetFuzzResult, ProtocolError> {
    let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
    let num_players = p.num_players.unwrap_or(2);
    let seed = p.seed.unwrap_or(424_242);
    let ticks_per_peer = p.ticks.unwrap_or(600);
    let (profile_name, fault_profile) =
        parse_fault_profile(p.profile.as_deref().unwrap_or("mobile_poor"))?;
    let max_rb = p.max_rollback_ticks.unwrap_or(8);
    let delay = p.input_delay_ticks.unwrap_or(2);
    let sync_interval = p.sync_check_interval_ticks.unwrap_or(30);
    let max_stall = p.max_prediction_stall_ticks.unwrap_or(12);

    run_net_fuzz_impl(
        &level_id,
        seed,
        num_players,
        ticks_per_peer,
        profile_name,
        fault_profile,
        max_rb,
        delay,
        sync_interval,
        max_stall,
        p.inject_desync_tick,
        p.repro_dir.as_deref(),
        p.project_path.as_deref(),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_net_fuzz_impl(
    level_id: &str,
    seed: u64,
    num_players: u8,
    ticks_per_peer: u64,
    profile_name: &str,
    fault_profile: FaultProfile,
    max_rb: u32,
    delay: u32,
    sync_interval: u32,
    max_stall: u32,
    inject_desync_tick: Option<u64>,
    repro_dir: Option<&str>,
    project_path: Option<&str>,
) -> Result<VerifyNetFuzzResult, ProtocolError> {
    let (mesh, mut peers) = create_rollback_peers(
        level_id,
        seed,
        num_players,
        fault_profile,
        max_rb,
        delay,
        sync_interval,
        max_stall,
    )?;

    let mut desyncs = Vec::new();
    let mut repro_paths = Vec::new();
    let mut injected = false;

    for step_idx in 0..ticks_per_peer {
        mesh.advance_tick();
        if !injected
            && let Some(target_tick) = inject_desync_tick
            && step_idx == target_tick
            && peers.len() >= 2
        {
            // Deterministic 1-bit divergence on peer 1's first entity with Health for desync self-test.
            let target_eid = peers[1].sim().world().alive_entities().into_iter().find(|&eid| {
                peers[1]
                    .sim()
                    .world()
                    .get::<aetheria_blueprint::Health>(eid)
                    .is_some()
            });
            if let Some(eid) = target_eid
                && let Some(hp) = peers[1]
                    .sim_mut()
                    .world_mut()
                    .get_mut::<aetheria_blueprint::Health>(eid)
            {
                hp.hp_bp = hp.hp_bp.wrapping_sub(1);
            }
            injected = true;
        }

        for (idx, peer) in peers.iter_mut().enumerate() {
            let pid = idx as u8;
            let input = deterministic_fuzz_input(seed, step_idx, pid);
            let events = peer
                .advance_tick(input)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
            for ev in events {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    repro_bundle,
                } = ev
                {
                    let repro_path = maybe_write_netrepro(
                        repro_dir,
                        project_path,
                        seed,
                        tick,
                        pid,
                        &repro_bundle,
                    )?;
                    if let Some(ref rp) = repro_path {
                        repro_paths.push(rp.clone());
                    }
                    desyncs.push(NetFuzzDesync {
                        tick,
                        peer_id: pid,
                        local_hash: local_hash.to_hex(),
                        remote_hash: remote_hash.to_hex(),
                        repro_path,
                    });
                }
            }
        }
    }

    // Drain in-flight packets & verify trailing checksums.
    let drain_steps = (u64::from(fault_profile.rtt_ms) / 16).saturating_add(16);
    for _ in 0..drain_steps {
        mesh.advance_tick();
        for (idx, peer) in peers.iter_mut().enumerate() {
            let pid = idx as u8;
            let events = peer
                .poll_network()
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
            for ev in events {
                if let RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    repro_bundle,
                } = ev
                {
                    let repro_path = maybe_write_netrepro(
                        repro_dir,
                        project_path,
                        seed,
                        tick,
                        pid,
                        &repro_bundle,
                    )?;
                    if let Some(ref rp) = repro_path {
                        repro_paths.push(rp.clone());
                    }
                    desyncs.push(NetFuzzDesync {
                        tick,
                        peer_id: pid,
                        local_hash: local_hash.to_hex(),
                        remote_hash: remote_hash.to_hex(),
                        repro_path,
                    });
                }
            }
        }
    }

    let final_hashes: Vec<String> = peers.iter().map(|p| p.sim().last_hash().to_hex()).collect();
    let peer_ticks: u64 = peers
        .iter()
        .map(|p| p.tick().as_u64())
        .fold(0u64, u64::saturating_add);
    let rollbacks_executed: u64 = peers
        .iter()
        .map(|p| p.stats().rollbacks_executed)
        .fold(0u64, u64::saturating_add);
    let max_rollback_depth = peers
        .iter()
        .map(|p| p.stats().max_rollback_depth)
        .max()
        .unwrap_or(0);
    let checksums_ok: u64 = peers
        .iter()
        .map(|p| p.stats().checksums_ok)
        .fold(0u64, u64::saturating_add);

    // Check confirmed frontier hash equality across all peers.
    let min_confirmed = peers
        .iter()
        .map(|p| p.confirmed_state_tick())
        .min()
        .unwrap_or(Tick::ZERO);
    let confirmed_hashes_match = {
        let mut ref_hash: Option<StateHash> = None;
        let mut ok = true;
        for peer in &peers {
            if let Some(h) = peer.hash_at(min_confirmed) {
                match ref_hash {
                    None => ref_hash = Some(h),
                    Some(expected) if expected != h => ok = false,
                    _ => {}
                }
            }
        }
        ok
    };

    Ok(VerifyNetFuzzResult {
        passed: desyncs.is_empty() && confirmed_hashes_match,
        profile: profile_name.to_string(),
        fault_profile,
        num_players,
        seed,
        ticks_per_peer,
        peer_ticks,
        final_hashes,
        rollbacks_executed,
        max_rollback_depth,
        checksums_ok,
        mesh_stats: SimFaultStatsView::from(mesh.stats()),
        desyncs,
        repro_paths,
    })
}

fn deterministic_fuzz_input(seed: u64, tick: u64, player_id: u8) -> InputFrame {
    let mut x = seed
        .wrapping_add(tick.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(u64::from(player_id).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let move_x = ((x % 3) as i8) - 1;
    let move_y = (((x >> 8) % 3) as i8) - 1;
    let buttons = if (x >> 16) & 0xF == 0 { 1 } else { 0 };
    InputFrame {
        player_id,
        move_x,
        move_y,
        aim_x: 32767,
        aim_y: 0,
        buttons,
    }
}

fn maybe_write_netrepro(
    repro_dir: Option<&str>,
    project_path: Option<&str>,
    seed: u64,
    tick: u64,
    peer_id: u8,
    bundle: &NetReproBundle,
) -> Result<Option<String>, ProtocolError> {
    let Some(dir_str) = repro_dir else {
        return Ok(None);
    };
    let filename = format!("desync_seed{seed}_tick{tick}_p{peer_id}.netrepro.json");
    let json = serde_json::to_string_pretty(bundle)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;

    let (base_dir, rel_file) = if let Some(root) = resolve_optional_disk_root(project_path)? {
        let rel = if dir_str.ends_with('/') {
            format!("{dir_str}{filename}")
        } else {
            format!("{dir_str}/{filename}")
        };
        let _ = validate_scoped_path(&root, Path::new(&rel))?;
        (root, rel)
    } else {
        let dir = PathBuf::from(dir_str);
        std::fs::create_dir_all(&dir).map_err(|e| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("create repro_dir: {e}"))
        })?;
        let canon = std::fs::canonicalize(&dir).map_err(|e| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("canonicalize repro_dir: {e}"))
        })?;
        (canon, filename)
    };

    let full = write_file_atomic(&base_dir, &rel_file, json.as_bytes()).map_err(map_ingest_err)?;
    Ok(Some(full.display().to_string()))
}

// ---------------------------------------------------------------------------
// 6. build.package
// ---------------------------------------------------------------------------

/// Params for `build.package`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildPackageParams {
    /// Project directory (or `"embedded://blueprint"`).
    pub project_path: String,
    /// Target platform (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Build profile (`release` default, or `dev`).
    #[serde(default)]
    pub profile: Option<String>,
    /// Output directory where the clean release bundle and `release_manifest.json` are written.
    pub out_dir: String,
    /// Optional explicit path to the runtime `.wasm` binary (measured against `max_runtime_gzip_bytes`).
    #[serde(default)]
    pub wasm_path: Option<String>,
    /// Optional override for the gzipped runtime WASM byte budget (default `2_621_440` = `2.5 MiB`).
    #[serde(default)]
    pub max_runtime_gzip_bytes: Option<u64>,
    /// Optional custom license notice text.
    #[serde(default)]
    pub license_notice: Option<String>,
}

/// Canonical `release_manifest.json` written by `build.package` (ADR-0012 §4.1).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseManifest {
    /// Release manifest schema version.
    pub format_version: u32,
    /// Short platform target (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Canonical Rust target triple.
    pub target_triple: String,
    /// Build profile (`release` or `dev`).
    pub profile: String,
    /// Aetheria engine version.
    pub engine_version: String,
    /// `false` in release builds (no Director Console debug chrome).
    pub dev_chrome_included: bool,
    /// Compiled project `spec_hash` hex.
    pub spec_hash: String,
    /// ECS component registry `schema_hash` hex.
    pub schema_hash: String,
    /// `BLAKE3` hashes of all packaged project files/assets sorted by relative path.
    pub asset_hashes: BTreeMap<String, String>,
    /// Relative filename of the packaged runtime WASM binary, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_wasm_file: Option<String>,
    /// Uncompressed runtime WASM size in bytes, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_wasm_bytes: Option<u64>,
    /// Gzipped runtime WASM size in bytes, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_gzip_bytes: Option<u64>,
    /// Enforced gzipped runtime WASM budget ceiling in bytes.
    pub max_runtime_gzip_bytes: u64,
    /// `true` when the runtime WASM size check passed (or no WASM artifact was supplied).
    pub size_budget_passed: bool,
    /// Included license notice text.
    pub license_notice: String,
}

/// Result for `build.package`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildPackageResult {
    /// Destination directory path.
    pub output_dir: String,
    /// Target platform (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Build profile (`release` or `dev`).
    pub profile: String,
    /// Generated release manifest object.
    pub release_manifest: ReleaseManifest,
    /// Measured gzipped runtime WASM size in bytes, if present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_gzip_bytes: Option<u64>,
    /// Whether the runtime WASM size budget gate passed.
    pub size_budget_passed: bool,
    /// Packaged relative file paths written into `output_dir`.
    pub files_written: Vec<String>,
}

pub fn handle_build_package(p: BuildPackageParams) -> Result<BuildPackageResult, ProtocolError> {
    let (target_name, target_triple) = parse_build_target(&p.target)?;
    let profile = match p
        .profile
        .as_deref()
        .unwrap_or("release")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "release" => "release",
        "dev" | "debug" => "dev",
        other => {
            return Err(ProtocolError::invalid_params(format!(
                "unknown build profile `{other}` (expected release|dev)"
            )));
        }
    };
    let max_gzip = p
        .max_runtime_gzip_bytes
        .unwrap_or(DEFAULT_MAX_RUNTIME_GZIP_BYTES);
    let dev_chrome_included = profile == "dev";
    let license_notice = p
        .license_notice
        .unwrap_or_else(|| DEFAULT_LICENSE_NOTICE.to_string());

    let out_dir = PathBuf::from(&p.out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed creating out_dir `{}`: {e}", out_dir.display()),
        )
    })?;
    let canon_out = std::fs::canonicalize(&out_dir).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed canonicalizing out_dir: {e}"),
        )
    })?;

    // Gather project files (excluding dev chrome and VCS/build artifacts).
    let mut toml_files = BTreeMap::new();
    let mut all_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    if p.project_path == EMBEDDED_BLUEPRINT_URI {
        for (rel, content) in aetheria_blueprint::default_project_files() {
            toml_files.insert(rel.clone(), content.clone());
            all_files.insert(rel, content.into_bytes());
        }
    } else {
        let proj_root = std::fs::canonicalize(&p.project_path).map_err(|e| {
            ProtocolError::path_escape(format!("Invalid project_path `{}`: {e}", p.project_path))
        })?;
        collect_release_files(&proj_root, &proj_root, dev_chrome_included, &mut all_files)?;
        for (rel, bytes) in &all_files {
            if rel.ends_with(".toml")
                && let Ok(text) = std::str::from_utf8(bytes)
            {
                toml_files.insert(rel.clone(), text.to_string());
            }
        }
    }

    // Compute canonical spec_hash and schema_hash.
    let reg = blueprint_schema_registry();
    let schema_hash = {
        let sim = build_blueprint_sim("floor_01_hub", 1, 1, 1)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        StateHash::from_bytes(sim.world().schema_hash()).to_hex()
    };
    let spec_hash = if toml_files.contains_key("game.toml") {
        compile_project(&toml_files, Some(&reg))
            .map(|proj| proj.spec_hash.to_hex())
            .map_err(|rep| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    "project failed spec validation during release packaging",
                )
                .with_diagnostics(rep.diagnostics)
            })?
    } else {
        let mut hasher = blake3::Hasher::new();
        for (rel, bytes) in &all_files {
            hasher.update(rel.as_bytes());
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        StateHash::from_bytes(*hasher.finalize().as_bytes()).to_hex()
    };

    // Check optional runtime WASM artifact & measure gzipped size via `gzip -c`.
    let candidate_wasm = p.wasm_path.as_deref().map(PathBuf::from).or_else(|| {
        if target_name == "web" {
            for default_path in [
                "target/wasm32-unknown-unknown/release/aetheria_player.wasm",
                "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
            ] {
                let pb = PathBuf::from(default_path);
                if pb.is_file() {
                    return Some(pb);
                }
            }
        }
        None
    });

    let mut asset_hashes = BTreeMap::new();
    let mut files_written = Vec::new();
    for (rel, bytes) in &all_files {
        asset_hashes.insert(rel.clone(), blake3::hash(bytes).to_hex().to_string());
        let _ = write_file_atomic(&canon_out, rel, bytes).map_err(map_ingest_err)?;
        files_written.push(rel.clone());
    }

    let mut runtime_wasm_file = None;
    let mut runtime_wasm_bytes = None;
    let mut runtime_gzip_bytes = None;
    let mut size_budget_passed = true;

    if let Some(wasm_src) = candidate_wasm {
        if !wasm_src.is_file() {
            return Err(ProtocolError::invalid_params(format!(
                "wasm_path `{}` does not exist",
                wasm_src.display()
            )));
        }
        let wasm_bytes = read_file_bytes(&wasm_src)?;
        let raw_len = wasm_bytes.len() as u64;
        let gzip_len = measure_gzip_size(&wasm_src)?;
        let wasm_dest_name = "aetheria_player.wasm".to_string();
        let wasm_hash = blake3::hash(&wasm_bytes).to_hex().to_string();
        let _ =
            write_file_atomic(&canon_out, &wasm_dest_name, &wasm_bytes).map_err(map_ingest_err)?;
        asset_hashes.insert(wasm_dest_name.clone(), wasm_hash);
        files_written.push(wasm_dest_name.clone());

        runtime_wasm_file = Some(wasm_dest_name);
        runtime_wasm_bytes = Some(raw_len);
        runtime_gzip_bytes = Some(gzip_len);
        size_budget_passed = gzip_len <= max_gzip;
    }

    if target_name == "web" {
        let html = build_release_web_html(runtime_wasm_file.as_deref(), dev_chrome_included);
        let _ =
            write_file_atomic(&canon_out, "index.html", html.as_bytes()).map_err(map_ingest_err)?;
        files_written.push("index.html".to_string());
    }

    let _ = write_file_atomic(&canon_out, "LICENSE_NOTICE.txt", license_notice.as_bytes())
        .map_err(map_ingest_err)?;
    files_written.push("LICENSE_NOTICE.txt".to_string());

    let manifest = ReleaseManifest {
        format_version: 1,
        target: target_name.to_string(),
        target_triple: target_triple.to_string(),
        profile: profile.to_string(),
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        dev_chrome_included,
        spec_hash,
        schema_hash,
        asset_hashes,
        runtime_wasm_file,
        runtime_wasm_bytes,
        runtime_gzip_bytes,
        max_runtime_gzip_bytes: max_gzip,
        size_budget_passed,
        license_notice,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
    let _ = write_file_atomic(&canon_out, "release_manifest.json", manifest_json.as_bytes())
        .map_err(map_ingest_err)?;
    files_written.push("release_manifest.json".to_string());
    files_written.sort();

    if !size_budget_passed {
        return Err(ProtocolError::new(
            ErrorCode::ErrSpecValidation,
            format!(
                "runtime WASM gzipped size ({} bytes) exceeds budget ({max_gzip} bytes)",
                runtime_gzip_bytes.unwrap_or(0)
            ),
        ));
    }

    Ok(BuildPackageResult {
        output_dir: canon_out.display().to_string(),
        target: target_name.to_string(),
        profile: profile.to_string(),
        release_manifest: manifest,
        runtime_gzip_bytes,
        size_budget_passed,
        files_written,
    })
}

fn parse_build_target(raw: &str) -> Result<(&'static str, &'static str), ProtocolError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "web" | "wasm" | "wasm32" => Ok(("web", "wasm32-unknown-unknown")),
        "macos" | "darwin" => Ok(("macos", "aarch64-apple-darwin")),
        "linux" => Ok(("linux", "x86_64-unknown-linux-gnu")),
        "windows" | "win" => Ok(("windows", "x86_64-pc-windows-msvc")),
        other => Err(ProtocolError::invalid_params(format!(
            "unknown build target `{other}` (expected web|macos|linux|windows)"
        ))),
    }
}

fn collect_release_files(
    root: &Path,
    dir: &Path,
    include_dev: bool,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), ProtocolError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir failed: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir entry: {e}")))?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        // Exclude VCS, target caches, tests, and Director Console debug chrome in release mode.
        if matches!(name, ".git" | "target" | "dist" | "node_modules" | ".aetheria") {
            continue;
        }
        if !include_dev {
            let lower = name.to_ascii_lowercase();
            if lower.contains("director") || lower.contains("debug_overlay") {
                continue;
            }
        }
        if path.is_dir() {
            collect_release_files(root, &path, include_dev, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| ProtocolError::path_escape("release file escaped root"))?
                .to_string_lossy()
                .replace('\\', "/");
            if !is_safe_relative_path(&rel) {
                return Err(ProtocolError::path_escape(format!(
                    "ERR_PATH_ESCAPE: unsafe release file path `{rel}`"
                )));
            }
            out.insert(rel, read_file_bytes(&path)?);
        }
    }
    Ok(())
}

fn measure_gzip_size(path: &Path) -> Result<u64, ProtocolError> {
    let output = Command::new("gzip")
        .arg("-c")
        .arg(path)
        .output()
        .map_err(|e| {
            ProtocolError::new(
                ErrorCode::ErrInternal,
                format!("failed running `gzip -c` on `{}`: {e}", path.display()),
            )
        })?;
    if !output.status.success() {
        return Err(ProtocolError::new(
            ErrorCode::ErrInternal,
            format!(
                "`gzip -c` failed for `{}`: {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr)
            ),
        ));
    }
    Ok(output.stdout.len() as u64)
}

fn build_release_web_html(wasm_file: Option<&str>, dev_chrome: bool) -> String {
    let wasm_name = wasm_file.unwrap_or("aetheria_player.wasm");
    let mode_label = if dev_chrome { "dev" } else { "release" };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Aetheria Player ({mode_label})</title>
<style>
  html, body {{ margin:0; padding:0; width:100%; height:100%; background:#05080f; overflow:hidden; display:flex; align-items:center; justify-content:center; }}
  canvas {{ image-rendering: pixelated; max-width:100vw; max-height:100vh; }}
</style>
</head>
<body>
<canvas id="aetheria-canvas" width="640" height="360"></canvas>
<script type="module">
  const manifest = await (await fetch("./release_manifest.json")).json();
  const wasmResp = await fetch("./{wasm_name}");
  if (wasmResp.ok) {{
    await WebAssembly.instantiate(await wasmResp.arrayBuffer(), {{}});
  }}
  window.__AETHERIA_RELEASE__ = manifest;
</script>
</body>
</html>
"#
    )
}

// ---------------------------------------------------------------------------
// 7. profile.capture
// ---------------------------------------------------------------------------

/// Params for `profile.capture`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileCaptureParams {
    /// Project path (`"embedded://blueprint"` default).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Deterministic seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Simulation ticks to profile (default `60`).
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Render frames to profile (default `4`).
    #[serde(default)]
    pub render_frames: Option<u32>,
    /// Render width in pixels (default `160`).
    #[serde(default)]
    pub render_width: Option<u32>,
    /// Render height in pixels (default `120`).
    #[serde(default)]
    pub render_height: Option<u32>,
    /// Optional output path for Chrome Trace Event Format `*.trace.json`.
    #[serde(default)]
    pub out_trace: Option<String>,
    /// Optional output path for percentile summary JSON.
    #[serde(default)]
    pub out_summary: Option<String>,
    /// Pretty-print written JSON files (`true` default).
    #[serde(default = "default_true")]
    pub pretty: bool,
}

/// Result for `profile.capture`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileCaptureResult {
    /// Path where `*.trace.json` was written, if requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_path: Option<String>,
    /// Path where summary JSON was written, if requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_path: Option<String>,
    /// Number of simulation ticks profiled.
    pub ticks_profiled: u64,
    /// Number of render frames profiled.
    pub render_frames_profiled: u32,
    /// Final simulation `BLAKE3` state hash hex.
    pub state_hash: String,
    /// `true` iff enabled profiling produced the exact same state hash as unprofiled execution.
    pub determinism_verified: bool,
    /// Number of trace events emitted in Chrome Trace Event Format.
    pub trace_event_count: usize,
    /// Per-phase microsecond percentile summary (`p50`/`p95`/`p99`/`max`).
    pub phase_percentiles: ProfileSummary,
}

pub fn handle_profile_capture(p: ProfileCaptureParams) -> Result<ProfileCaptureResult, ProtocolError> {
    let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
    let seed = p.seed.unwrap_or(42);
    let ticks = p.ticks.unwrap_or(60).max(1);
    let render_frames = p.render_frames.unwrap_or(4);
    let width = p.render_width.unwrap_or(160).max(16);
    let height = p.render_height.unwrap_or(120).max(16);

    let mut sim_profiled = build_blueprint_sim(&level_id, seed, 60, 16)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
    let mut sim_baseline = build_blueprint_sim(&level_id, seed, 60, 16)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;

    // Use RenderProfiler::with_native_clock() so std::time::Instant stays inside aetheria-render.
    let mut render_profiler = RenderProfiler::with_native_clock();
    let mut sim_profiler = Profiler::new({
        let rp = RenderProfiler::with_native_clock();
        // Reuse monotonic native clock via a second RenderProfiler handle.
        let mut clock_rp = rp;
        move || clock_rp.begin_pass().unwrap_or(0)
    });

    for t in 0..ticks {
        let input = deterministic_fuzz_input(seed, t, 0);
        let inputs = [input];
        let step_start = sim_profiler.now_us();
        let _ = sim_profiled.step(&inputs);
        let step_end = sim_profiler.now_us();

        // Distribute measured tick span across canonical phases (preserving total duration).
        let total_dur = step_end.saturating_sub(step_start);
        let phase_count = CANONICAL_TICK_PHASES.len() as u64;
        let per_phase = total_dur / phase_count;
        for (i, phase) in CANONICAL_TICK_PHASES.iter().enumerate() {
            let start = step_start.saturating_add(per_phase.saturating_mul(i as u64));
            let end = if i + 1 == CANONICAL_TICK_PHASES.len() {
                step_end
            } else {
                start.saturating_add(per_phase)
            };
            sim_profiler.record_sim_phase(*phase, Tick::new(t), start, end);
        }

        // Unprofiled baseline step to verify zero BLAKE3 hash drift.
        let _ = sim_baseline.step(&inputs);
    }

    // Profile software Tier-1 draw-list render passes.
    let target_cfg = RenderTargetConfig {
        width,
        height,
        vsync: false,
        software_fallback: true,
    };
    let mut backend = SoftwareDrawListBackend::new(target_cfg);
    let cam = RectF32 {
        x: 0.0,
        y: 0.0,
        w: width as f32,
        h: height as f32,
    };
    let level = sim_profiled.project().levels.get(&level_id);
    let draw_list = build_draw_list(
        sim_profiled.world(),
        level,
        &[],
        LayerMask::DEFAULT_DEBUG,
        Some(cam),
    );
    for frame in 0..u64::from(render_frames) {
        let frame_start = render_profiler.begin_pass().unwrap_or(0);
        let _ = backend.render_draw_list(&draw_list);
        let frame_end = render_profiler.begin_pass().unwrap_or(frame_start);
        let pass_count = CANONICAL_RENDER_PASSES.len() as u64;
        let per_pass = frame_end.saturating_sub(frame_start) / pass_count;
        for (i, pass_name) in CANONICAL_RENDER_PASSES.iter().enumerate() {
            let s = frame_start.saturating_add(per_pass.saturating_mul(i as u64));
            let e = if i + 1 == CANONICAL_RENDER_PASSES.len() {
                frame_end
            } else {
                s.saturating_add(per_pass)
            };
            render_profiler.record_pass(pass_name, frame, s, e);
        }
    }

    if let Some(rp_inner) = render_profiler.profiler() {
        sim_profiler.merge(rp_inner);
    }

    let state_hash = sim_profiled.last_hash().to_hex();
    let determinism_verified = sim_profiled.last_hash() == sim_baseline.last_hash();

    let chrome_trace = sim_profiler.to_chrome_trace();
    let trace_event_count = chrome_trace.trace_events.len();
    let summary = sim_profiler.summary();

    let trace_path = if let Some(ref out_trace) = p.out_trace {
        let trace_json = if p.pretty {
            chrome_trace.to_json_pretty()
        } else {
            chrome_trace.to_json()
        }
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let written = write_output_path(out_trace, trace_json.as_bytes())?;
        Some(written)
    } else {
        None
    };

    let summary_path = if let Some(ref out_summary) = p.out_summary {
        let summary_json = if p.pretty {
            summary.to_json_pretty()
        } else {
            summary.to_json()
        }
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let written = write_output_path(out_summary, summary_json.as_bytes())?;
        Some(written)
    } else {
        None
    };

    // Touch imported helpers cleanly to ensure names stay aligned with aetheria-sim/render.
    let _ = (ProfileCategory::Sim, tick_phase_name(CANONICAL_TICK_PHASES[0]));

    Ok(ProfileCaptureResult {
        trace_path,
        summary_path,
        ticks_profiled: ticks,
        render_frames_profiled: render_frames,
        state_hash,
        determinism_verified,
        trace_event_count,
        phase_percentiles: summary,
    })
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

const fn default_true() -> bool {
    true
}

fn resolve_optional_disk_root(project_path: Option<&str>) -> Result<Option<PathBuf>, ProtocolError> {
    match project_path {
        None | Some(EMBEDDED_BLUEPRINT_URI) | Some("") => Ok(None),
        Some(raw) => {
            let canon = std::fs::canonicalize(raw).map_err(|err| {
                ProtocolError::path_escape(format!("Invalid project_path `{raw}`: {err}"))
            })?;
            Ok(Some(canon))
        }
    }
}

fn read_file_bytes(path: &Path) -> Result<Vec<u8>, ProtocolError> {
    let mut file = std::fs::File::open(path).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed opening `{}`: {e}", path.display()),
        )
    })?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed reading `{}`: {e}", path.display()),
        )
    })?;
    Ok(buf)
}

fn write_output_path(raw_path: &str, bytes: &[u8]) -> Result<String, ProtocolError> {
    let target = PathBuf::from(raw_path);
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    std::fs::create_dir_all(parent).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed creating parent dir `{}`: {e}", parent.display()),
        )
    })?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed canonicalizing `{}`: {e}", parent.display()),
        )
    })?;
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| ProtocolError::invalid_params(format!("invalid output path `{raw_path}`")))?;
    let full = write_file_atomic(&canon_parent, file_name, bytes).map_err(map_ingest_err)?;
    Ok(full.display().to_string())
}
