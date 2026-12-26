use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crate::error::VerifyError;

use super::oracles::evaluate_oracle;
use super::types::{AgentBenchReport, TaskManifest, TaskMetrics};

static ISOLATED_RUN_SEQ: AtomicU64 = AtomicU64::new(1);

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
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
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

fn collect_all_files(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), VerifyError> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to read {}: {e}", dir.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            VerifyError::InvalidArgs(format!("failed to iterate {}: {e}", dir.display()))
        })?;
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
            VerifyError::Json(format!("failed to parse {}: {e}", manifest_path.display()))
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
    serde_json::from_str(&raw)
        .map_err(|e| VerifyError::Json(format!("failed to parse baseline {}: {e}", path.display())))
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
