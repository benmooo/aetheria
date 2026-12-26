//! Deterministic field-level TOML hot-reload diffing and atomic commit state machine.
//!
//! Pure and `wasm32-unknown-unknown` portable: operates exclusively on in-memory
//! `BTreeMap<String, String>` file maps with zero filesystem I/O.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use toml::Value;

use crate::compiler::compute_spec_hash;

/// Kind of structural change observed at a dotted TOML key path.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum SpecDiffKind {
    /// Key or file was added in the candidate spec set.
    Added,
    /// Key or file was removed from the committed spec set.
    Removed,
    /// Key or file value changed between committed and candidate spec sets.
    Modified,
}

/// Single deterministic field-level TOML diff record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecDiffEntry {
    /// Normalized project-relative TOML file path.
    pub file: String,
    /// Dotted TOML key path (e.g. `player.max_hp` or `items[0].damage`).
    pub path: String,
    /// Change classification.
    pub kind: SpecDiffKind,
    /// Previous canonical TOML value representation, if present.
    pub before: Option<String>,
    /// Candidate canonical TOML value representation, if present.
    pub after: Option<String>,
}

/// Summary of a deterministic spec diff and validation check.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpecDiffReport {
    /// Sorted list of relative file paths with at least one diff entry or error.
    pub changed_files: Vec<String>,
    /// All field-level diff entries sorted by `(file, path)`.
    pub entries: Vec<SpecDiffEntry>,
    /// Equal to `entries.len()`.
    pub total_changes: usize,
    /// `true` iff TOML parsing and any caller validator succeeded with zero diagnostics.
    pub valid: bool,
    /// Human-readable parse or validation error messages.
    pub diagnostics: Vec<String>,
    /// Canonical `BLAKE3` hex digest of the `before` file set.
    pub before_hash: String,
    /// Canonical `BLAKE3` hex digest of the `after` file set.
    pub after_hash: String,
}

/// Stateful atomic hot-reload controller holding the committed TOML spec map.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpecHotReloader {
    files: BTreeMap<String, String>,
    hash: String,
}

impl SpecHotReloader {
    /// Creates a new reloader initialized with the given committed TOML file set.
    #[must_use]
    pub fn new(files: BTreeMap<String, String>) -> Self {
        let hash = compute_spec_hash(&files).to_hex();
        Self { files, hash }
    }

    /// Returns the currently committed file map.
    #[must_use]
    pub fn current_files(&self) -> &BTreeMap<String, String> {
        &self.files
    }

    /// Returns the canonical `BLAKE3` hex digest of the currently committed file map.
    #[must_use]
    pub fn current_hash(&self) -> &str {
        &self.hash
    }

    /// Computes a deterministic recursive field-level TOML diff against `candidate`
    /// without mutating committed state.
    #[must_use]
    pub fn diff_candidate(&self, candidate: &BTreeMap<String, String>) -> SpecDiffReport {
        let before_norm = normalize_file_map(&self.files);
        let after_norm = normalize_file_map(candidate);
        let before_hash = self.hash.clone();
        let after_hash = compute_spec_hash(candidate).to_hex();

        let all_files: BTreeSet<&str> = before_norm
            .keys()
            .chain(after_norm.keys())
            .map(String::as_str)
            .collect();

        let mut changed_files = Vec::new();
        let mut entries = Vec::new();
        let mut diagnostics = Vec::new();

        for file in all_files {
            let before_src = before_norm.get(file).copied();
            let after_src = after_norm.get(file).copied();
            let start_entries = entries.len();
            let start_diags = diagnostics.len();

            match (before_src, after_src) {
                (None, Some(after_text)) => {
                    diff_added_file(file, after_text, &mut entries, &mut diagnostics);
                }
                (Some(before_text), None) => {
                    diff_removed_file(file, before_text, &mut entries);
                }
                (Some(before_text), Some(after_text)) => {
                    if before_text != after_text {
                        diff_modified_file(
                            file,
                            before_text,
                            after_text,
                            &mut entries,
                            &mut diagnostics,
                        );
                    }
                }
                (None, None) => {}
            }

            if entries.len() > start_entries || diagnostics.len() > start_diags {
                changed_files.push(file.to_string());
            }
        }

        entries.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.path.cmp(&b.path)));
        let total_changes = entries.len();
        let valid = diagnostics.is_empty();

        SpecDiffReport {
            changed_files,
            entries,
            total_changes,
            valid,
            diagnostics,
            before_hash,
            after_hash,
        }
    }

    /// Diffs `candidate`, runs `validator`, and atomically commits `candidate` ONLY when
    /// both TOML parsing and `validator` succeed with zero diagnostics.
    pub fn apply_if_valid(
        &mut self,
        candidate: BTreeMap<String, String>,
        validator: impl FnOnce(&BTreeMap<String, String>) -> Result<(), Vec<String>>,
    ) -> SpecDiffReport {
        let mut report = self.diff_candidate(&candidate);
        if let Err(errs) = validator(&candidate) {
            report.diagnostics.extend(errs);
        }
        report.valid = report.diagnostics.is_empty();
        if report.valid {
            self.hash = report.after_hash.clone();
            self.files = candidate;
        }
        report
    }
}

fn normalize_path(path: &str) -> String {
    let slashed = path.replace('\\', "/");
    slashed.strip_prefix("./").unwrap_or(&slashed).to_string()
}

fn normalize_file_map(files: &BTreeMap<String, String>) -> BTreeMap<String, &str> {
    files
        .iter()
        .map(|(k, v)| (normalize_path(k), v.as_str()))
        .collect()
}

fn join_path(prefix: &str, segment: &str) -> String {
    if prefix.is_empty() {
        segment.to_string()
    } else {
        format!("{prefix}.{segment}")
    }
}

fn join_index(prefix: &str, idx: usize) -> String {
    if prefix.is_empty() {
        format!("[{idx}]")
    } else {
        format!("{prefix}[{idx}]")
    }
}

fn flatten_value(
    file: &str,
    prefix: &str,
    val: &Value,
    kind: SpecDiffKind,
    entries: &mut Vec<SpecDiffEntry>,
) {
    match val {
        Value::Table(map) => {
            if map.is_empty() {
                let path = if prefix.is_empty() {
                    "<file>".to_string()
                } else {
                    prefix.to_string()
                };
                push_single(file, path, kind, "{}", entries);
            } else {
                let keys: BTreeSet<&str> = map.keys().map(String::as_str).collect();
                for key in keys {
                    let child_path = join_path(prefix, key);
                    if let Some(child) = map.get(key) {
                        flatten_value(file, &child_path, child, kind, entries);
                    }
                }
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                let path = if prefix.is_empty() {
                    "<file>".to_string()
                } else {
                    prefix.to_string()
                };
                push_single(file, path, kind, "[]", entries);
            } else {
                for (idx, item) in arr.iter().enumerate() {
                    let child_path = join_index(prefix, idx);
                    flatten_value(file, &child_path, item, kind, entries);
                }
            }
        }
        leaf => {
            let path = if prefix.is_empty() {
                "<file>".to_string()
            } else {
                prefix.to_string()
            };
            push_single(file, path, kind, leaf.to_string(), entries);
        }
    }
}

fn push_single(
    file: &str,
    path: String,
    kind: SpecDiffKind,
    repr: impl Into<String>,
    entries: &mut Vec<SpecDiffEntry>,
) {
    let text = repr.into();
    let (before, after) = match kind {
        SpecDiffKind::Added => (None, Some(text)),
        SpecDiffKind::Removed => (Some(text), None),
        SpecDiffKind::Modified => (Some(text.clone()), Some(text)),
    };
    entries.push(SpecDiffEntry {
        file: file.to_string(),
        path,
        kind,
        before,
        after,
    });
}

fn diff_added_file(
    file: &str,
    after_text: &str,
    entries: &mut Vec<SpecDiffEntry>,
    diagnostics: &mut Vec<String>,
) {
    match toml::from_str::<Value>(after_text) {
        Ok(val) => flatten_value(file, "", &val, SpecDiffKind::Added, entries),
        Err(err) => {
            diagnostics.push(format!("{file}: TOML parse error in added file: {err}"));
            entries.push(SpecDiffEntry {
                file: file.to_string(),
                path: "<file>".to_string(),
                kind: SpecDiffKind::Added,
                before: None,
                after: Some(after_text.to_string()),
            });
        }
    }
}

fn diff_removed_file(file: &str, before_text: &str, entries: &mut Vec<SpecDiffEntry>) {
    match toml::from_str::<Value>(before_text) {
        Ok(val) => flatten_value(file, "", &val, SpecDiffKind::Removed, entries),
        Err(_) => {
            entries.push(SpecDiffEntry {
                file: file.to_string(),
                path: "<file>".to_string(),
                kind: SpecDiffKind::Removed,
                before: Some(before_text.to_string()),
                after: None,
            });
        }
    }
}

fn diff_modified_file(
    file: &str,
    before_text: &str,
    after_text: &str,
    entries: &mut Vec<SpecDiffEntry>,
    diagnostics: &mut Vec<String>,
) {
    let before_res = toml::from_str::<Value>(before_text);
    let after_res = toml::from_str::<Value>(after_text);

    match (before_res, after_res) {
        (Ok(before_val), Ok(after_val)) => {
            diff_values(file, "", &before_val, &after_val, entries);
        }
        (_, Err(after_err)) => {
            diagnostics.push(format!(
                "{file}: TOML parse error in candidate file: {after_err}"
            ));
            entries.push(SpecDiffEntry {
                file: file.to_string(),
                path: "<file>".to_string(),
                kind: SpecDiffKind::Modified,
                before: Some(before_text.to_string()),
                after: Some(after_text.to_string()),
            });
        }
        (Err(before_err), Ok(_)) => {
            diagnostics.push(format!(
                "{file}: TOML parse error in baseline file: {before_err}"
            ));
            entries.push(SpecDiffEntry {
                file: file.to_string(),
                path: "<file>".to_string(),
                kind: SpecDiffKind::Modified,
                before: Some(before_text.to_string()),
                after: Some(after_text.to_string()),
            });
        }
    }
}

fn diff_values(
    file: &str,
    prefix: &str,
    before: &Value,
    after: &Value,
    entries: &mut Vec<SpecDiffEntry>,
) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::Table(b_map), Value::Table(a_map)) => {
            let keys: BTreeSet<&str> = b_map
                .keys()
                .chain(a_map.keys())
                .map(String::as_str)
                .collect();
            for key in keys {
                let child_path = join_path(prefix, key);
                match (b_map.get(key), a_map.get(key)) {
                    (Some(bv), Some(av)) => diff_values(file, &child_path, bv, av, entries),
                    (None, Some(av)) => {
                        flatten_value(file, &child_path, av, SpecDiffKind::Added, entries);
                    }
                    (Some(bv), None) => {
                        flatten_value(file, &child_path, bv, SpecDiffKind::Removed, entries);
                    }
                    (None, None) => {}
                }
            }
        }
        (Value::Array(b_arr), Value::Array(a_arr)) => {
            let max_len = b_arr.len().max(a_arr.len());
            for idx in 0..max_len {
                let child_path = join_index(prefix, idx);
                match (b_arr.get(idx), a_arr.get(idx)) {
                    (Some(bv), Some(av)) => diff_values(file, &child_path, bv, av, entries),
                    (None, Some(av)) => {
                        flatten_value(file, &child_path, av, SpecDiffKind::Added, entries);
                    }
                    (Some(bv), None) => {
                        flatten_value(file, &child_path, bv, SpecDiffKind::Removed, entries);
                    }
                    (None, None) => {}
                }
            }
        }
        (b_val, a_val) => {
            let path = if prefix.is_empty() {
                "<file>".to_string()
            } else {
                prefix.to_string()
            };
            entries.push(SpecDiffEntry {
                file: file.to_string(),
                path,
                kind: SpecDiffKind::Modified,
                before: Some(b_val.to_string()),
                after: Some(a_val.to_string()),
            });
        }
    }
}
