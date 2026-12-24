//! 12-task E2E agent iteration benchmark suite & isolated oracle runner (`ADR-0011` §2).
//!
//! Tasks live under `benchmarks/agent_tasks/<task_id>/` with:
//! - `task.json` — self-contained manifest (category, budgets, allowed paths/tools, holdout seeds)
//! - `fixture/` — starting snapshot (expected to fail the deterministic grading oracle)
//! - `reference/` — reference solution overlay (expected to pass 12/12 deterministically)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use aetheria_blueprint::blueprint_schema_registry;
use aetheria_math::canonicalize_f64;
use aetheria_spec::{ALLOWED_SCRIPT_CAPABILITIES, CompiledProject, compile_project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::blueprint_bots::run_blueprint_session;
use crate::error::VerifyError;
use crate::feel::{
    FeelConfig, compute_palette_contrast_from_files, evaluate_roguelike_project_feel,
    parse_hex_rgb, wcag_contrast_ratio,
};
use crate::playtest::{BotClass, derive_worker_seed};
use crate::reachability::{
    PlatformerReachConfig, solve_level_reachability, solve_platformer_reachability,
};

/// Current benchmark suite schema version.
pub const AGENT_BENCH_SUITE_VERSION: u32 = 1;
/// Canonical number of tasks in the suite (4 categories × 3 tasks).
pub const EXPECTED_TASK_COUNT: usize = 12;

static ISOLATED_RUN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Benchmark task category (`ADR-0011` §2.1).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskCategory {
    /// Reconstruct & fix a bug from a failing replay/invariant fixture.
    BugfixFromReplay,
    /// Tune combat/economy tables so metrics land inside target bands.
    BalanceTuning,
    /// Author or repair level layouts passing reachability & clearance solvers.
    LevelAuthoring,
    /// Add a feature, audio cue, declarative UI screen, or deterministic script.
    FeatureUiAddition,
}

/// Self-contained task manifest stored in `benchmarks/agent_tasks/<task_id>/task.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskManifest {
    /// Stable task identifier matching directory name.
    pub task_id: String,
    /// Task category (4 categories × 3 tasks).
    pub category: TaskCategory,
    /// Human-readable short title.
    pub title: String,
    /// Concise task prompt given to the agent.
    pub description: String,
    /// Base game template (`"crypt_roguelike"` or `"skybound_platformer"`).
    pub game_template: String,
    /// Project-relative paths/prefixes writable by the agent.
    pub allowed_paths: Vec<String>,
    /// Allowed MCP tool capabilities for this task.
    pub allowed_mcp_tools: Vec<String>,
    /// Maximum estimated perception token budget.
    pub token_budget: u64,
    /// Maximum wall-clock time budget in milliseconds.
    pub time_budget_ms: u64,
    /// Holdout seeds executed by the oracle (not exposed in prompt).
    pub holdout_seeds: Vec<u64>,
    /// Deterministic oracle identifier resolved by [`evaluate_oracle`].
    pub oracle_id: String,
    /// Optional structured parameters consumed by the grading oracle.
    #[serde(default)]
    pub oracle_params: BTreeMap<String, Value>,
    /// Expected baseline MCP tool call count recorded for reference telemetry.
    #[serde(default)]
    pub reference_tool_calls: u32,
    /// Expected Tier-1 contact sheet / frame requests for reference telemetry.
    #[serde(default)]
    pub reference_tier1_frames: u32,
}

/// Per-task benchmark metrics (`ADR-0011` §2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskMetrics {
    /// Stable task identifier.
    pub task_id: String,
    /// Task category.
    pub category: TaskCategory,
    /// Whether the deterministic grading oracle passed.
    pub passed: bool,
    /// Wall-clock grading duration in milliseconds.
    pub wall_time_ms: u64,
    /// MCP tool calls executed by the agent/reference harness.
    pub mcp_tool_calls: u32,
    /// Estimated perception tokens (`bytes / 4` across manifests, fixtures, and oracle output).
    pub perception_tokens_est: u64,
    /// Number of Tier-1 frame / contact-sheet renders requested.
    pub tier1_frames_requested: u32,
    /// `true` when repeated oracle evaluations produced identical output digests.
    pub determinism_verified: bool,
    /// Structured oracle pass/fail diagnostics.
    pub oracle_diagnostics: Vec<String>,
}

/// Aggregate report produced by [`run_agent_bench_suite`] (`ADR-0011` §2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentBenchReport {
    /// Benchmark suite format version.
    pub suite_version: u32,
    /// Total tasks evaluated.
    pub total_tasks: usize,
    /// Number of tasks whose oracle passed.
    pub passed_tasks: usize,
    /// Fraction of passed tasks (`0.0..=1.0`).
    pub pass_rate: f64,
    /// Median wall-clock duration across tasks in milliseconds.
    pub median_wall_ms: u64,
    /// Median estimated perception tokens across tasks.
    pub median_tokens: u64,
    /// Per-task metrics sorted strictly by `task_id`.
    pub tasks: Vec<TaskMetrics>,
}

impl AgentBenchReport {
    /// Computes an [`AgentBenchReport`] from individual [`TaskMetrics`].
    #[must_use]
    pub fn from_tasks(mut tasks: Vec<TaskMetrics>) -> Self {
        tasks.sort_by(|a, b| a.task_id.cmp(&b.task_id));
        let total_tasks = tasks.len();
        let passed_tasks = tasks.iter().filter(|t| t.passed).count();
        let pass_rate = if total_tasks > 0 {
            canonicalize_f64(passed_tasks as f64 / total_tasks as f64)
        } else {
            0.0
        };

        let mut walls: Vec<u64> = tasks.iter().map(|t| t.wall_time_ms).collect();
        walls.sort_unstable();
        let median_wall_ms = median_u64(&walls);

        let mut tokens: Vec<u64> = tasks.iter().map(|t| t.perception_tokens_est).collect();
        tokens.sort_unstable();
        let median_tokens = median_u64(&tokens);

        Self {
            suite_version: AGENT_BENCH_SUITE_VERSION,
            total_tasks,
            passed_tasks,
            pass_rate,
            median_wall_ms,
            median_tokens,
            tasks,
        }
    }
}

fn median_u64(sorted: &[u64]) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        sorted[mid - 1] / 2 + sorted[mid] / 2
    } else {
        sorted[mid]
    }
}

/// RAII temp directory removed automatically when an isolated oracle run finishes.
struct IsolatedWorktree {
    path: PathBuf,
}

impl IsolatedWorktree {
    fn create(task_id: &str) -> Result<Self, VerifyError> {
        let seq = ISOLATED_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let safe_id: String = task_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        let path = std::env::temp_dir().join(format!("aetheria_bench_{pid}_{seq}_{safe_id}"));
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path).map_err(|e| {
            VerifyError::PlaytestFailed(format!(
                "failed to create isolated worktree {}: {e}",
                path.display()
            ))
        })?;
        Ok(Self { path })
    }
}

impl Drop for IsolatedWorktree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Normalizes a relative path and rejects traversal (`..`) or absolute components.
fn normalize_rel_path(raw: &str) -> Result<String, VerifyError> {
    let slashed = raw.replace('\\', "/");
    if slashed.starts_with('/') || slashed.contains('\0') {
        return Err(VerifyError::InvalidArgs(format!(
            "ERR_PATH_ESCAPE: absolute or invalid path `{raw}`"
        )));
    }
    let trimmed = slashed.strip_prefix("./").unwrap_or(&slashed);
    for seg in trimmed.split('/') {
        if seg == ".." {
            return Err(VerifyError::InvalidArgs(format!(
                "ERR_PATH_ESCAPE: parent traversal rejected in `{raw}`"
            )));
        }
    }
    Ok(trimmed.to_string())
}

fn is_path_allowed(rel_path: &str, allowed_paths: &[String]) -> bool {
    allowed_paths.iter().any(|rule| {
        let norm_rule = rule.replace('\\', "/");
        let norm_rule = norm_rule.strip_prefix("./").unwrap_or(&norm_rule);
        if norm_rule.ends_with('/') {
            rel_path.starts_with(norm_rule)
        } else if norm_rule.ends_with('*') {
            rel_path.starts_with(norm_rule.trim_end_matches('*'))
        } else {
            rel_path == norm_rule
        }
    })
}

fn collect_all_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<(), VerifyError> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to read {}: {e}", dir.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to iterate {}: {e}", dir.display())))?;
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_all_files(root, &path, out)?;
        } else {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let norm = normalize_rel_path(&rel)?;
            let bytes = std::fs::read(&path).map_err(|e| {
                VerifyError::InvalidArgs(format!("failed to read {}: {e}", path.display()))
            })?;
            out.insert(norm, bytes);
        }
    }
    Ok(())
}

fn copy_dir_contents(src: &Path, dst: &Path) -> Result<Vec<String>, VerifyError> {
    let mut files = BTreeMap::new();
    collect_all_files(src, src, &mut files)?;
    let mut copied = Vec::with_capacity(files.len());
    for (rel, bytes) in files {
        let target = dst.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                VerifyError::PlaytestFailed(format!(
                    "failed to create dir {}: {e}",
                    parent.display()
                ))
            })?;
        }
        std::fs::write(&target, bytes).map_err(|e| {
            VerifyError::PlaytestFailed(format!("failed to write {}: {e}", target.display()))
        })?;
        copied.push(rel);
    }
    Ok(copied)
}

/// Loads and validates all task manifests under `suite_dir` (sorted by `task_id`).
pub fn list_agent_tasks(suite_dir: &Path) -> Result<Vec<TaskManifest>, VerifyError> {
    let mut entries: Vec<_> = std::fs::read_dir(suite_dir)
        .map_err(|e| {
            VerifyError::InvalidArgs(format!(
                "failed to read benchmark suite dir {}: {e}",
                suite_dir.display()
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            VerifyError::InvalidArgs(format!(
                "failed to iterate benchmark suite dir {}: {e}",
                suite_dir.display()
            ))
        })?;
    entries.sort_by_key(|e| e.path());

    let mut manifests = Vec::new();
    for entry in entries {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let manifest_path = path.join("task.json");
        if !manifest_path.exists() {
            continue;
        }
        let raw = std::fs::read_to_string(&manifest_path).map_err(|e| {
            VerifyError::InvalidArgs(format!("failed to read {}: {e}", manifest_path.display()))
        })?;
        let manifest: TaskManifest = serde_json::from_str(&raw).map_err(|e| {
            VerifyError::Json(format!(
                "failed to parse {}: {e}",
                manifest_path.display()
            ))
        })?;

        let fixture_dir = path.join("fixture");
        let reference_dir = path.join("reference");
        if !fixture_dir.is_dir() {
            return Err(VerifyError::InvalidArgs(format!(
                "task `{}` missing fixture/ directory",
                manifest.task_id
            )));
        }
        if !reference_dir.is_dir() {
            return Err(VerifyError::InvalidArgs(format!(
                "task `{}` missing reference/ directory",
                manifest.task_id
            )));
        }

        // Verify reference overlay strictly respects allowed_paths and has no path escape.
        let mut ref_files = BTreeMap::new();
        collect_all_files(&reference_dir, &reference_dir, &mut ref_files)?;
        for rel in ref_files.keys() {
            if !is_path_allowed(rel, &manifest.allowed_paths) {
                return Err(VerifyError::InvalidArgs(format!(
                    "task `{}` reference file `{rel}` violates allowed_paths {:?}",
                    manifest.task_id, manifest.allowed_paths
                )));
            }
        }

        manifests.push(manifest);
    }

    manifests.sort_by(|a, b| a.task_id.cmp(&b.task_id));
    Ok(manifests)
}

/// Loads the committed `baseline.json` report from `suite_dir`.
pub fn load_baseline_report(suite_dir: &Path) -> Result<AgentBenchReport, VerifyError> {
    let path = suite_dir.join("baseline.json");
    let raw = std::fs::read_to_string(&path).map_err(|e| {
        VerifyError::InvalidArgs(format!("failed to read baseline {}: {e}", path.display()))
    })?;
    serde_json::from_str(&raw).map_err(|e| {
        VerifyError::Json(format!("failed to parse baseline {}: {e}", path.display()))
    })
}

/// Executes a single task's deterministic grading oracle inside an isolated worktree.
///
/// When `overlay_dir` is `Some`, its files are validated against `manifest.allowed_paths`
/// and copied on top of the task's `fixture/` snapshot before grading.
pub fn run_task_oracle(
    suite_dir: &Path,
    manifest: &TaskManifest,
    overlay_dir: Option<&Path>,
) -> Result<TaskMetrics, VerifyError> {
    let started = Instant::now();
    let task_dir = suite_dir.join(&manifest.task_id);
    let fixture_dir = task_dir.join("fixture");
    let iso = IsolatedWorktree::create(&manifest.task_id)?;

    let mut total_bytes: u64 = serde_json::to_vec(manifest)
        .map(|b| b.len() as u64)
        .unwrap_or(0);

    let _ = copy_dir_contents(&fixture_dir, &iso.path)?;
    if let Some(overlay) = overlay_dir {
        let mut overlay_files = BTreeMap::new();
        collect_all_files(overlay, overlay, &mut overlay_files)?;
        for (rel, bytes) in overlay_files {
            if !is_path_allowed(&rel, &manifest.allowed_paths) {
                let diag = format!(
                    "forbidden edit outside allowed_paths: `{rel}` not in {:?}",
                    manifest.allowed_paths
                );
                return Ok(TaskMetrics {
                    task_id: manifest.task_id.clone(),
                    category: manifest.category,
                    passed: false,
                    wall_time_ms: started.elapsed().as_millis() as u64,
                    mcp_tool_calls: manifest.reference_tool_calls,
                    perception_tokens_est: total_bytes / 4,
                    tier1_frames_requested: manifest.reference_tier1_frames,
                    determinism_verified: true,
                    oracle_diagnostics: vec![diag],
                });
            }
            let target = iso.path.join(&rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    VerifyError::PlaytestFailed(format!(
                        "failed to create dir {}: {e}",
                        parent.display()
                    ))
                })?;
            }
            std::fs::write(&target, &bytes).map_err(|e| {
                VerifyError::PlaytestFailed(format!("failed to write {}: {e}", target.display()))
            })?;
        }
    }

    let mut raw_bytes_map = BTreeMap::new();
    collect_all_files(&iso.path, &iso.path, &mut raw_bytes_map)?;
    for bytes in raw_bytes_map.values() {
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
    }

    let mut text_files = BTreeMap::new();
    for (rel, bytes) in &raw_bytes_map {
        if let Ok(s) = std::str::from_utf8(bytes) {
            text_files.insert(rel.clone(), s.to_string());
        }
    }

    // Run deterministic oracle twice to assert identical pass flag, diagnostics, and digest.
    let (passed_1, diags_1, digest_1) = evaluate_oracle(manifest, &text_files);
    let (passed_2, diags_2, digest_2) = evaluate_oracle(manifest, &text_files);
    let determinism_verified = passed_1 == passed_2 && diags_1 == diags_2 && digest_1 == digest_2;

    for d in &diags_1 {
        total_bytes = total_bytes.saturating_add(d.len() as u64);
    }

    Ok(TaskMetrics {
        task_id: manifest.task_id.clone(),
        category: manifest.category,
        passed: passed_1 && determinism_verified,
        wall_time_ms: started.elapsed().as_millis() as u64,
        mcp_tool_calls: manifest.reference_tool_calls,
        perception_tokens_est: total_bytes / 4,
        tier1_frames_requested: manifest.reference_tier1_frames,
        determinism_verified,
        oracle_diagnostics: diags_1,
    })
}

/// Runs every task in `suite_dir` either against its starting `fixture/` (`use_reference = false`)
/// or with its `reference/` solution overlay applied (`use_reference = true`).
pub fn run_agent_bench_suite(
    suite_dir: &Path,
    use_reference: bool,
) -> Result<AgentBenchReport, VerifyError> {
    let manifests = list_agent_tasks(suite_dir)?;
    let mut results = Vec::with_capacity(manifests.len());
    for manifest in &manifests {
        let ref_dir = suite_dir.join(&manifest.task_id).join("reference");
        let overlay = if use_reference {
            Some(ref_dir.as_path())
        } else {
            None
        };
        results.push(run_task_oracle(suite_dir, manifest, overlay)?);
    }
    Ok(AgentBenchReport::from_tasks(results))
}

fn compile_toml_subset(files: &BTreeMap<String, String>) -> Result<CompiledProject, Vec<String>> {
    let toml_files: BTreeMap<String, String> = files
        .iter()
        .filter(|(k, _)| k.ends_with(".toml"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let registry = blueprint_schema_registry();
    compile_project(&toml_files, Some(&registry)).map_err(|report| {
        report
            .diagnostics
            .into_iter()
            .map(|d| format!("[{}] {}:{} {}", d.rule_id, d.file, d.line, d.message))
            .collect()
    })
}

fn primary_level_id(proj: &CompiledProject) -> Option<String> {
    for preferred in ["floor_01_hub", "stage_01_ascent"] {
        if proj.levels.contains_key(preferred) {
            return Some(preferred.to_string());
        }
    }
    proj.levels.keys().next().cloned()
}

fn hash_diags_and_state(passed: bool, diags: &[String], extra: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"aetheria:agent_oracle:v1:");
    h.update(&[u8::from(passed)]);
    for d in diags {
        h.update(&(d.len() as u32).to_le_bytes());
        h.update(d.as_bytes());
    }
    h.update(extra.as_bytes());
    h.finalize().to_hex().to_string()
}

fn evaluate_oracle(
    manifest: &TaskManifest,
    files: &BTreeMap<String, String>,
) -> (bool, Vec<String>, String) {
    let mut diags = Vec::new();
    let mut extra = String::new();

    let passed = match manifest.oracle_id.as_str() {
        "bugfix_wall_clip_replay" => {
            let max_allowed = manifest
                .oracle_params
                .get("max_penetration_depth")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let mut ok = true;
            match compile_toml_subset(files) {
                Ok(proj) => {
                    extra.push_str(&proj.spec_hash.to_hex());
                    let inv = proj.invariants.iter().find(|i| i.id == "no_wall_tunneling");
                    match inv.and_then(|i| i.max_depth) {
                        Some(d) if f64::from(d) <= max_allowed && d.is_finite() && d >= 0.0 => {
                            diags.push(format!("ok: no_wall_tunneling.max_depth={d}"));
                        }
                        other => {
                            ok = false;
                            diags.push(format!(
                                "fail: expected no_wall_tunneling.max_depth <= {max_allowed}, got {other:?}"
                            ));
                        }
                    }
                    // Verify committed regression replay fixture parses cleanly and reports no clip.
                    match files.get("replays/wall_clip.replay.json") {
                        Some(replay_src) => match serde_json::from_str::<Value>(replay_src) {
                            Ok(val) => {
                                let pen = val
                                    .get("observed_max_penetration")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(f64::INFINITY);
                                if pen <= max_allowed {
                                    diags.push(format!("ok: replay penetration {pen} <= {max_allowed}"));
                                } else {
                                    ok = false;
                                    diags.push(format!(
                                        "fail: replay penetration {pen} exceeds {max_allowed}"
                                    ));
                                }
                            }
                            Err(e) => {
                                ok = false;
                                diags.push(format!("fail: invalid replay json: {e}"));
                            }
                        },
                        None => {
                            ok = false;
                            diags.push("fail: missing replays/wall_clip.replay.json".to_string());
                        }
                    }
                    // Also run a short live sim step to confirm zero violations on holdout seed.
                    let seed = manifest.holdout_seeds.first().copied().unwrap_or(42);
                    if let Some(level_id) = primary_level_id(&proj) {
                        match run_blueprint_session(
                            Some(&proj),
                            &level_id,
                            seed,
                            0,
                            90,
                            BotClass::Search,
                            None,
                        ) {
                            Ok((session, _)) => {
                                if session.violations.is_empty() {
                                    diags.push(format!("ok: 0 violations on seed {seed}"));
                                } else {
                                    ok = false;
                                    diags.push(format!(
                                        "fail: {} violations on seed {seed}",
                                        session.violations.len()
                                    ));
                                }
                                extra.push_str(&session.final_hash.to_hex());
                            }
                            Err(e) => {
                                ok = false;
                                diags.push(format!("fail: sim error: {e}"));
                            }
                        }
                    }
                }
                Err(errs) => {
                    ok = false;
                    diags.extend(errs);
                }
            }
            ok
        }

        "bugfix_stuck_door_softlock" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = proj.levels.get("floor_01_hub").or_else(|| proj.levels.values().next()) else {
                    diags.push("fail: no level found".to_string());
                    return (false, diags.clone(), hash_diags_and_state(false, &diags, &extra));
                };
                match solve_level_reachability(level, 12.0) {
                    Ok(report) => {
                        let ok = report.reachable && report.softlocks.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: level `{}` reachable with 0 softlocks (path len {})",
                                level.id,
                                report.solution_path.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: reachable={} unreached={:?} softlocks={:?}",
                                report.reachable, report.unreached_targets, report.softlocks
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "bugfix_cooldown_monotonicity" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_cd = manifest
                    .oracle_params
                    .get("min_cooldown_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u32;
                let mut ok = !proj.weapons.is_empty();
                for (id, w) in &proj.weapons {
                    if w.cooldown_ticks < min_cd {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` cooldown_ticks={} < {min_cd}",
                            w.cooldown_ticks
                        ));
                    }
                    if w.burst_count > 1 && w.burst_spacing_ticks == 0 {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` burst_count={} with burst_spacing_ticks=0",
                            w.burst_count
                        ));
                    }
                    if w.damage_bp <= 0 {
                        ok = false;
                        diags.push(format!(
                            "fail: weapon `{id}` damage_bp={} must be > 0",
                            w.damage_bp
                        ));
                    }
                }
                if ok {
                    diags.push(format!(
                        "ok: all {} weapons satisfy cooldown monotonicity >= {min_cd}",
                        proj.weapons.len()
                    ));
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_win_rate_band" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_wr = manifest
                    .oracle_params
                    .get("min_win_rate")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5);
                let max_wr = manifest
                    .oracle_params
                    .get("max_win_rate")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                let max_ticks = manifest
                    .oracle_params
                    .get("max_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(360);
                let level_id = primary_level_id(&proj)
                    .unwrap_or_else(|| "floor_01_hub".to_string());
                let seeds = if manifest.holdout_seeds.is_empty() {
                    vec![101u64, 202, 303, 404]
                } else {
                    manifest.holdout_seeds.clone()
                };
                let mut wins = 0usize;
                let mut violations = 0usize;
                for (i, &base_seed) in seeds.iter().enumerate() {
                    let seed = derive_worker_seed(base_seed, BotClass::Search, i as u32);
                    match run_blueprint_session(
                        Some(&proj),
                        &level_id,
                        seed,
                        i as u32,
                        max_ticks,
                        BotClass::Search,
                        None,
                    ) {
                        Ok((session, _)) => {
                            if session.won {
                                wins += 1;
                            }
                            violations += session.violations.len();
                            extra.push_str(&session.final_hash.to_hex());
                        }
                        Err(e) => {
                            diags.push(format!("fail: sim error on seed {seed}: {e}"));
                            return (false, diags.clone(), hash_diags_and_state(false, &diags, &extra));
                        }
                    }
                }
                let wr = wins as f64 / seeds.len().max(1) as f64;
                let ok = wr >= min_wr && wr <= max_wr && violations == 0;
                diags.push(format!(
                    "{}: win_rate={wr:.2} ({wins}/{}), target=[{min_wr:.2}, {max_wr:.2}], violations={violations}",
                    if ok { "ok" } else { "fail" },
                    seeds.len()
                ));
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_ttk_window" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_ttk = manifest
                    .oracle_params
                    .get("min_ttk_p50")
                    .and_then(Value::as_f64)
                    .unwrap_or(10.0);
                let max_ttk = manifest
                    .oracle_params
                    .get("max_ttk_p50")
                    .and_then(Value::as_f64)
                    .unwrap_or(240.0);
                let max_ticks = manifest
                    .oracle_params
                    .get("max_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(480);
                let contrast = compute_palette_contrast_from_files(files);
                let feel_cfg = FeelConfig {
                    level_id: primary_level_id(&proj),
                    base_seed: manifest.holdout_seeds.first().copied().unwrap_or(777),
                    seed_count: 2,
                    max_ticks,
                    bands_override: None,
                };
                match evaluate_roguelike_project_feel(
                    &proj,
                    &feel_cfg,
                    contrast,
                    &Default::default(),
                ) {
                    Ok(report) => {
                        let ttk = &report.ttk_distribution_ticks;
                        let ok = ttk.sample_count > 0 && ttk.p50 >= min_ttk && ttk.p50 <= max_ttk;
                        diags.push(format!(
                            "{}: ttk_p50={:.1} (samples={}), target=[{min_ttk:.1}, {max_ttk:.1}]",
                            if ok { "ok" } else { "fail" },
                            ttk.p50,
                            ttk.sample_count
                        ));
                        extra.push_str(&format!("{:.2}:{:.2}", ttk.p50, ttk.p90));
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: feel evaluation error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "balance_loot_table_sum" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let mut ok = !proj.loot_tables.is_empty();
                for (id, table) in &proj.loot_tables {
                    let sum: i64 = table.entries.iter().map(|e| e.weight_bp).sum();
                    if sum != 10_000 {
                        ok = false;
                        diags.push(format!("fail: loot table `{id}` sum={sum} != 10000"));
                    }
                }
                if ok {
                    diags.push(format!(
                        "ok: all {} loot tables sum to exactly 10000 bp",
                        proj.loot_tables.len()
                    ));
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "level_two_key_dungeon" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id)) else {
                    diags.push("fail: no level found".to_string());
                    return (false, diags.clone(), hash_diags_and_state(false, &diags, &extra));
                };
                let mut keys = BTreeSet::new();
                let mut locked_doors = BTreeSet::new();
                for t in &level.tiles {
                    if let Some(k) = t.strip_prefix("spawn:key_") {
                        keys.insert(k.to_string());
                    }
                    if let Some(d) = t.strip_prefix("door_locked:") {
                        locked_doors.insert(d.to_string());
                    }
                }
                match solve_level_reachability(level, 12.0) {
                    Ok(rep) => {
                        let ok = keys.len() >= 2
                            && locked_doors.len() >= 2
                            && rep.reachable
                            && rep.softlocks.is_empty()
                            && rep.clearance_issues.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: 2-key dungeon reachable (keys={keys:?}, doors={locked_doors:?}, path={})",
                                rep.solution_path.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: keys={keys:?} doors={locked_doors:?} reachable={} softlocks={:?} clearance={:?}",
                                rep.reachable, rep.softlocks, rep.clearance_issues
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "level_platformer_secret_shard" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id)) else {
                    diags.push("fail: no level found".to_string());
                    return (false, diags.clone(), hash_diags_and_state(false, &diags, &extra));
                };
                let has_shard = level.tiles.iter().any(|t| t.starts_with("shard:"));
                let strict_cfg = PlatformerReachConfig {
                    require_all_shards: true,
                    allow_wall_jump: true,
                    max_jump_height_tiles: 3.5,
                    max_jump_distance_tiles: 5.5,
                    ..Default::default()
                };
                let opt_cfg = PlatformerReachConfig {
                    require_all_shards: false,
                    ..strict_cfg.clone()
                };
                match (
                    solve_platformer_reachability(level, &strict_cfg),
                    solve_platformer_reachability(level, &opt_cfg),
                ) {
                    (Ok(strict), Ok(opt)) => {
                        let ok = has_shard
                            && strict.reachable
                            && opt.reachable
                            && strict.softlocks.is_empty()
                            && strict.unreached_targets.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: platformer stage `{}` with secret shard reachable (edges={})",
                                level.id,
                                strict.solution_edges.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: has_shard={has_shard} strict_reachable={} unreached={:?} softlocks={:?}",
                                strict.reachable, strict.unreached_targets, strict.softlocks
                            ));
                        }
                        ok
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        diags.push(format!("fail: platformer solver error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "level_widen_choke_corridor" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id)) else {
                    diags.push("fail: no level found".to_string());
                    return (false, diags.clone(), hash_diags_and_state(false, &diags, &extra));
                };
                let player_diam = manifest
                    .oracle_params
                    .get("player_diameter")
                    .and_then(Value::as_f64)
                    .unwrap_or(14.0) as f32;
                match solve_level_reachability(level, player_diam) {
                    Ok(rep) => {
                        let ok = rep.reachable
                            && rep.softlocks.is_empty()
                            && rep.clearance_issues.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: corridor widened; 0 clearance issues at diameter {player_diam}"
                            ));
                        } else {
                            diags.push(format!(
                                "fail: reachable={} clearance_issues={}",
                                rep.reachable,
                                rep.clearance_issues.len()
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "feature_enemy_telegraph_audio" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_telegraph = manifest
                    .oracle_params
                    .get("min_telegraph_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(12) as u32;
                let mut ok = true;
                for (id, e) in &proj.enemies {
                    if e.telegraph_ticks < min_telegraph {
                        ok = false;
                        diags.push(format!(
                            "fail: enemy `{id}` telegraph_ticks={} < {min_telegraph}",
                            e.telegraph_ticks
                        ));
                    }
                }
                let audio_src = files.get("tables/audio.toml").map(String::as_str).unwrap_or("");
                let manifest_src = files
                    .get("assets/manifest.toml")
                    .map(String::as_str)
                    .unwrap_or("");
                let has_telegraph_cue = audio_src.contains("[cue.sfx_enemy_telegraph]");
                let has_asset_ref = audio_src.contains("audio_enemy_telegraph")
                    && manifest_src.contains("id = \"audio_enemy_telegraph\"");
                if !has_telegraph_cue {
                    ok = false;
                    diags.push("fail: missing `[cue.sfx_enemy_telegraph]` in tables/audio.toml".to_string());
                }
                if !has_asset_ref {
                    ok = false;
                    diags.push("fail: missing `audio_enemy_telegraph` link between tables/audio.toml and assets/manifest.toml".to_string());
                }
                if ok {
                    diags.push("ok: enemy telegraph ticks and audio cue/manifest entry verified".to_string());
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "feature_declarative_pause_hud" => {
            let mut ok = true;
            let pause_src = files.get("ui/pause.toml").map(String::as_str).unwrap_or("");
            if pause_src.is_empty() {
                ok = false;
                diags.push("fail: missing ui/pause.toml".to_string());
            } else {
                for req in [
                    "blocks_gameplay_input = true",
                    "[[widget]]",
                    "resume",
                    "text_key",
                    "fg_hex",
                    "bg_hex",
                ] {
                    if !pause_src.contains(req) {
                        ok = false;
                        diags.push(format!("fail: ui/pause.toml missing `{req}`"));
                    }
                }
                // Check WCAG contrast for every fg_hex/bg_hex pair defined in pause.toml.
                let mut fg: Option<(u8, u8, u8)> = None;
                let mut bg: Option<(u8, u8, u8)> = None;
                for line in pause_src.lines() {
                    let t = line.trim();
                    if let Some((k, v)) = t.split_once('=') {
                        let k = k.trim();
                        let v = v.trim().trim_matches('"');
                        if k == "fg_hex" {
                            fg = parse_hex_rgb(v);
                        } else if k == "bg_hex" {
                            bg = parse_hex_rgb(v);
                        }
                    }
                    if let (Some(f), Some(b)) = (fg, bg) {
                        let ratio = wcag_contrast_ratio(f, b);
                        if ratio < 4.5 {
                            ok = false;
                            diags.push(format!("fail: pause widget contrast {ratio:.2} < 4.5"));
                        }
                        fg = None;
                        bg = None;
                    }
                }
            }
            let en_keys = collect_toml_i18n_keys(
                files.get("i18n/en.toml").map(String::as_str).unwrap_or(""),
            );
            let zh_keys = collect_toml_i18n_keys(
                files
                    .get("i18n/zh-CN.toml")
                    .map(String::as_str)
                    .unwrap_or(""),
            );
            for key in ["pause.title", "pause.resume"] {
                if !en_keys.contains(key) {
                    ok = false;
                    diags.push(format!("fail: i18n/en.toml missing `{key}`"));
                }
                if !zh_keys.contains(key) {
                    ok = false;
                    diags.push(format!("fail: i18n/zh-CN.toml missing `{key}`"));
                }
            }
            if ok {
                diags.push("ok: ui/pause.toml valid, blocking input, i18n parity & WCAG >= 4.5".to_string());
            }
            ok
        }

        "feature_wit_on_tick_status" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let mut ok = true;
                let script_entry = proj.manifest.scripts.get("status_regen");
                match script_entry {
                    Some(entry) => {
                        for cap in &entry.capabilities {
                            if !ALLOWED_SCRIPT_CAPABILITIES.contains(&cap.as_str()) {
                                ok = false;
                                diags.push(format!("fail: disallowed script capability `{cap}`"));
                            }
                        }
                    }
                    None => {
                        ok = false;
                        diags.push(
                            "fail: missing `[scripts.status_regen]` entry in game.toml"
                                .to_string(),
                        );
                    }
                }
                match files.get("scripts/status_regen.wat") {
                    Some(wat) => {
                        if !wat_parens_balanced(wat) {
                            ok = false;
                            diags.push("fail: scripts/status_regen.wat has unbalanced parentheses".to_string());
                        }
                        if !wat.contains("(export \"on_tick\")") {
                            ok = false;
                            diags.push("fail: scripts/status_regen.wat missing `on_tick` export".to_string());
                        }
                        if !wat.contains("\"aetheria_host\"") {
                            ok = false;
                            diags.push("fail: scripts/status_regen.wat missing `aetheria_host` import ABI".to_string());
                        }
                        if wat.contains("wasi_snapshot_preview1") || wat.contains("fd_write") {
                            ok = false;
                            diags.push("fail: scripts/status_regen.wat references forbidden WASI ambient import".to_string());
                        }
                    }
                    None => {
                        ok = false;
                        diags.push("fail: missing scripts/status_regen.wat".to_string());
                    }
                }
                if ok {
                    diags.push("ok: WIT/WAT status_regen on_tick script and capabilities verified".to_string());
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        other => {
            diags.push(format!("fail: unknown oracle_id `{other}`"));
            false
        }
    };

    let digest = hash_diags_and_state(passed, &diags, &extra);
    (passed, diags, digest)
}

fn collect_toml_i18n_keys(src: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut section = String::new();
    for line in src.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }
        if let Some((raw_key, _)) = trimmed.split_once('=') {
            let k = raw_key.trim().trim_matches('"');
            if section.is_empty() {
                keys.insert(k.to_string());
            } else {
                keys.insert(format!("{section}.{k}"));
            }
        }
    }
    keys
}

fn wat_parens_balanced(src: &str) -> bool {
    let mut depth = 0i64;
    let mut in_string = false;
    let mut escaped = false;
    for line in src.lines() {
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            if ch == ';' && chars.peek() == Some(&';') {
                break;
            }
            match ch {
                '"' => in_string = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    depth == 0 && !in_string
}
