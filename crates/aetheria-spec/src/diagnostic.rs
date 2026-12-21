//! Diagnostic records, validation reports, and TOML span-to-line/column helpers.

use aetheria_math::StateHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Severity level for spec validation diagnostics and declarative invariants.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    /// Informational notice (does not fail validation).
    Info,
    /// Non-blocking warning (does not fail validation).
    Warn,
    /// Blocking validation error.
    #[default]
    Error,
    /// Fatal blocking error.
    Fatal,
}

impl DiagnosticSeverity {
    /// Returns `true` when this severity blocks compilation (`Error` or `Fatal`).
    #[inline]
    pub const fn is_blocking(self) -> bool {
        matches!(self, Self::Error | Self::Fatal)
    }
}

/// Structured diagnostic entry matching `docs/specs/protocol-and-cli.md` §4.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Diagnostic {
    /// Project-relative file path (e.g., `"levels/floor_01_hub.toml"`).
    pub file: String,
    /// 1-based line number (`1` if file-level).
    pub line: u32,
    /// 1-based column number (`1` if line-level or file-level).
    pub column: u32,
    /// Stable machine-readable rule identifier (e.g., `"unknown_legend_glyph"`).
    pub rule_id: String,
    /// Severity level.
    pub severity: DiagnosticSeverity,
    /// Human-readable description of the problem.
    pub message: String,
    /// Actionable suggestion for resolving the diagnostic.
    pub fix_hint: String,
}

impl Diagnostic {
    /// Constructs a new [`Diagnostic`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        file: impl Into<String>,
        line: u32,
        column: u32,
        rule_id: impl Into<String>,
        severity: DiagnosticSeverity,
        message: impl Into<String>,
        fix_hint: impl Into<String>,
    ) -> Self {
        Self {
            file: file.into(),
            line: line.max(1),
            column: column.max(1),
            rule_id: rule_id.into(),
            severity,
            message: message.into(),
            fix_hint: fix_hint.into(),
        }
    }

    /// Canonical sort key `(file, line, column, rule_id)`.
    pub fn sort_key(&self) -> (&str, u32, u32, &str) {
        (&self.file, self.line, self.column, &self.rule_id)
    }
}

/// Aggregated validation result returned by [`crate::compile_project`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationReport {
    /// `true` if no blocking (`error` or `fatal`) diagnostics were emitted.
    pub ok: bool,
    /// Deterministic `BLAKE3` digest over all sorted `(path, content)` input files.
    pub spec_hash: StateHash,
    /// Deterministically sorted diagnostics ordered by `(file, line, column, rule_id)`.
    pub diagnostics: Vec<Diagnostic>,
}

impl ValidationReport {
    /// Sorts diagnostics canonically and computes `ok` from blocking severities.
    pub fn finalize(spec_hash: StateHash, mut diagnostics: Vec<Diagnostic>) -> Self {
        diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        let ok = !diagnostics.iter().any(|d| d.severity.is_blocking());
        Self {
            ok,
            spec_hash,
            diagnostics,
        }
    }
}

/// High-level spec compilation error codes aligned with `docs/specs/protocol-and-cli.md` §4.
#[derive(Clone, Debug, Error)]
pub enum SpecError {
    /// One or more validation diagnostics failed.
    #[error("spec validation failed with {} diagnostic(s)", report.diagnostics.len())]
    Validation {
        /// Structured report containing all sorted diagnostics.
        report: ValidationReport,
    },
    /// Cyclic prefab inheritance chain.
    #[error("prefab inheritance cycle: {0}")]
    PrefabCycle(String),
}

impl SpecError {
    /// Returns the canonical `ERR_*` protocol code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Validation { .. } => "ERR_SPEC_VALIDATION",
            Self::PrefabCycle(_) => "ERR_PREFAB_CYCLE",
        }
    }
}

/// Converts a 0-based byte offset into a 1-based `(line, column)` pair.
pub fn offset_to_line_col(source: &str, byte_offset: usize) -> (u32, u32) {
    let clamped = byte_offset.min(source.len());
    let mut line: u32 = 1;
    let mut col: u32 = 1;
    for (idx, ch) in source.char_indices() {
        if idx >= clamped {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            col = 1;
        } else {
            col = col.saturating_add(1);
        }
    }
    (line, col)
}

/// Finds the 1-based `(line, column)` of the first occurrence of `needle` in `source`.
/// Falls back to `(1, 1)` when not found.
pub fn find_line_col(source: &str, needle: &str) -> (u32, u32) {
    if let Some(offset) = source.find(needle) {
        offset_to_line_col(source, offset)
    } else {
        (1, 1)
    }
}

/// Converts a `toml::de::Error` into a [`Diagnostic`] with exact `line:column` location.
pub fn toml_error_to_diagnostic(
    file: &str,
    source: &str,
    err: &toml::de::Error,
    rule_id: &str,
) -> Diagnostic {
    let (line, col) = err
        .span()
        .map_or((1, 1), |span| offset_to_line_col(source, span.start));
    let message = err.message().to_string();
    let fix_hint = if message.contains("unknown field") {
        "Remove the unknown field or check spelling against the file format specification."
            .to_string()
    } else if message.contains("missing field") {
        "Add the required field documented in docs/specs/file-formats.md.".to_string()
    } else {
        "Fix TOML syntax or field type to match docs/specs/file-formats.md.".to_string()
    };
    Diagnostic::new(
        file,
        line,
        col,
        rule_id,
        DiagnosticSeverity::Error,
        message,
        fix_hint,
    )
}

/// Returns `true` when `path` is a safe relative path strictly within the project root.
pub fn is_safe_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') {
        return false;
    }
    // Reject Windows drive letters such as `C:\foo` or `C:/foo`.
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    for segment in path.split(['/', '\\']) {
        if segment == ".." {
            return false;
        }
    }
    true
}
