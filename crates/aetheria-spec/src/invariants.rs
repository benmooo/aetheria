//! `invariants/*.toml` declarative invariant rules (`docs/specs/file-formats.md` §6).

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col};

/// Known declarative invariant kinds from `docs/specs/file-formats.md` §6.
pub const KNOWN_INVARIANT_KINDS: &[&str] = &[
    "max_penetration",
    "finite_components",
    "field_range",
    "tick_duration_max",
    "monotonic_cooldowns",
    "no_orphan_projectiles",
    "entity_cap",
    "bounds_check",
];

/// Raw `invariants/*.toml` file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvariantFile {
    /// Declared invariant rules.
    #[serde(default)]
    pub invariant: Vec<InvariantDef>,
}

/// Flat, `postcard`-safe declarative invariant rule (`[[invariant]]`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InvariantDef {
    /// Stable rule ID (e.g., `"no_wall_tunneling"`).
    pub id: String,
    /// Rule kind (e.g., `"max_penetration"`, `"finite_components"`, `"field_range"`).
    pub kind: String,
    /// Diagnostic severity emitted when violated.
    pub severity: DiagnosticSeverity,
    /// Maximum allowed penetration depth (`max_penetration`).
    #[serde(default)]
    pub max_depth: Option<f32>,
    /// Component names checked for finiteness (`finite_components`).
    #[serde(default)]
    pub components: Option<Vec<String>>,
    /// Target component name (`field_range`).
    #[serde(default)]
    pub component: Option<String>,
    /// Target field name (`field_range`).
    #[serde(default)]
    pub field: Option<String>,
    /// Inclusive minimum bound (`field_range`).
    #[serde(default)]
    pub min: Option<i64>,
    /// Inclusive maximum constant bound (`field_range`).
    #[serde(default)]
    pub max: Option<i64>,
    /// Sibling field acting as inclusive upper bound (`field_range`).
    #[serde(default)]
    pub max_field: Option<String>,
    /// Maximum tick duration in microseconds (`tick_duration_max`).
    #[serde(default)]
    pub max_us: Option<u64>,
}

/// Validates and canonicalizes declarative invariant rules.
pub(crate) fn validate_invariants(
    file: &str,
    source: &str,
    invariants: &mut [InvariantDef],
    out: &mut Vec<Diagnostic>,
) {
    for inv in invariants.iter_mut() {
        let (line, col) = find_line_col(source, &inv.id);
        if inv.id.trim().is_empty() {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_invariant_id",
                DiagnosticSeverity::Error,
                "Invariant id must not be empty.",
                "Set [[invariant]].id to a stable identifier.",
            ));
        }
        if !KNOWN_INVARIANT_KINDS.contains(&inv.kind.as_str()) {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "unknown_invariant_kind",
                DiagnosticSeverity::Error,
                format!("Invariant `{}` uses unknown kind `{}`.", inv.id, inv.kind),
                format!("Use one of: {}.", KNOWN_INVARIANT_KINDS.join(", ")),
            ));
        }
        if let Some(depth) = inv.max_depth {
            if !depth.is_finite() || depth < 0.0 {
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "invalid_invariant_value",
                    DiagnosticSeverity::Error,
                    format!(
                        "Invariant `{}` max_depth ({depth}) must be finite and >= 0.",
                        inv.id
                    ),
                    "Set max_depth to a finite non-negative number.",
                ));
            } else {
                inv.max_depth = Some(canonicalize_f32(depth));
            }
        }
    }
}
