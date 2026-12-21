//! Project-root path sandbox sanitizer rejecting `..` traversal and escaping symlinks
//! with `ERR_PATH_ESCAPE` (`ADR-0004` §5).

use std::path::{Component, Path, PathBuf};

use crate::error::ProtocolError;

/// Resolves `candidate` against `root` and guarantees the resulting path stays strictly
/// inside the canonicalized `root` directory.
///
/// Rejects:
/// - Any `..` parent-directory traversal component
/// - Absolute paths escaping `root`
/// - Symlinks (existing file or ancestor directory) resolving outside `root`
pub fn validate_scoped_path(root: &Path, candidate: &Path) -> Result<PathBuf, ProtocolError> {
    // Reject explicit parent-dir components immediately before touching the filesystem.
    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(ProtocolError::path_escape(format!(
                "Path traversal (`..`) rejected: `{}`",
                candidate.display()
            )));
        }
    }

    let canon_root = std::fs::canonicalize(root).map_err(|err| {
        ProtocolError::path_escape(format!(
            "Failed to canonicalize project root `{}`: {err}",
            root.display()
        ))
    })?;

    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        canon_root.join(candidate)
    };

    // Walk up to the deepest existing ancestor so not-yet-created output files still
    // validate parent symlinks deterministically.
    let mut existing = joined.as_path();
    let mut suffix: Vec<&std::ffi::OsStr> = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(ProtocolError::path_escape(format!(
                "Path `{}` has no valid existing ancestor inside `{}`",
                candidate.display(),
                root.display()
            )));
        };
        suffix.push(name);
        let Some(parent) = existing.parent() else {
            return Err(ProtocolError::path_escape(format!(
                "Path `{}` escapes project root `{}`",
                candidate.display(),
                root.display()
            )));
        };
        existing = parent;
    }

    let mut resolved = std::fs::canonicalize(existing).map_err(|err| {
        ProtocolError::path_escape(format!(
            "Failed to canonicalize path `{}`: {err}",
            existing.display()
        ))
    })?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }

    if !resolved.starts_with(&canon_root) {
        return Err(ProtocolError::path_escape(format!(
            "Path `{}` resolves to `{}` outside project root `{}`",
            candidate.display(),
            resolved.display(),
            canon_root.display()
        )));
    }

    Ok(resolved)
}
