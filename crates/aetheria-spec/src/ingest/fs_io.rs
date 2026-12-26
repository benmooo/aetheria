//! Native filesystem path sandboxing and atomic commit helpers for asset ingestion.

use super::config::{IngestError, IngestOutput, validate_path_safe};

/// Canonicalizes `rel_path` strictly underneath `project_root`, rejecting any traversal or
/// symlink escape with [`IngestError::PathEscape`] (`ERR_PATH_ESCAPE`).
pub fn canonicalize_under_root(
    project_root: &std::path::Path,
    rel_path: &str,
) -> Result<std::path::PathBuf, IngestError> {
    validate_path_safe(rel_path)?;
    let canon_root = std::fs::canonicalize(project_root)
        .map_err(|e| IngestError::Io(format!("canonicalize root failed: {e}")))?;

    let candidate = canon_root.join(rel_path);
    // Walk up to the deepest existing ancestor so we can canonicalize symlinked directories
    // even when the target file does not yet exist.
    let mut existing = candidate.as_path();
    let mut missing_parts: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(IngestError::PathEscape(rel_path.to_string()));
        };
        missing_parts.push(name.to_os_string());
        existing = existing
            .parent()
            .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    }

    let mut resolved = std::fs::canonicalize(existing)
        .map_err(|e| IngestError::Io(format!("canonicalize `{rel_path}` failed: {e}")))?;
    for part in missing_parts.into_iter().rev() {
        resolved.push(part);
    }

    if !resolved.starts_with(&canon_root) {
        return Err(IngestError::PathEscape(rel_path.to_string()));
    }
    Ok(resolved)
}

/// Atomically writes `bytes` to `rel_path` inside `project_root` via sibling temp file,
/// `sync_all`, and `rename`, enforcing [`canonicalize_under_root`] (`ERR_PATH_ESCAPE`).
pub fn write_file_atomic(
    project_root: &std::path::Path,
    rel_path: &str,
    bytes: &[u8],
) -> Result<std::path::PathBuf, IngestError> {
    use std::io::Write;

    let target = canonicalize_under_root(project_root, rel_path)?;
    let parent = target
        .parent()
        .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| IngestError::Io(format!("create_dir_all failed: {e}")))?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| IngestError::PathEscape(rel_path.to_string()))?;
    let tmp_path = parent.join(format!(".{file_name}.aetheria.tmp"));

    let mut file = std::fs::File::create(&tmp_path)
        .map_err(|e| IngestError::Io(format!("create temp file failed: {e}")))?;
    file.write_all(bytes)
        .map_err(|e| IngestError::Io(format!("write temp file failed: {e}")))?;
    file.sync_all()
        .map_err(|e| IngestError::Io(format!("sync temp file failed: {e}")))?;
    drop(file);

    std::fs::rename(&tmp_path, &target)
        .map_err(|e| IngestError::Io(format!("atomic rename failed: {e}")))?;
    Ok(target)
}

/// Atomically writes all emitted files in [`IngestOutput`] beneath `project_root`,
/// committing `assets/manifest.toml` last so readers never observe half-written manifests.
pub fn commit_ingest_outputs_atomic(
    project_root: &std::path::Path,
    output: &IngestOutput,
) -> Result<Vec<std::path::PathBuf>, IngestError> {
    let mut written = Vec::with_capacity(output.files.len());
    for (rel_path, bytes) in &output.files {
        if rel_path == "assets/manifest.toml" {
            continue;
        }
        written.push(write_file_atomic(project_root, rel_path, bytes)?);
    }
    if let Some(manifest_bytes) = output.files.get("assets/manifest.toml") {
        written.push(write_file_atomic(
            project_root,
            "assets/manifest.toml",
            manifest_bytes,
        )?);
    }
    Ok(written)
}
