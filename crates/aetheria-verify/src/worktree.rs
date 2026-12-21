//! Multi-agent Git worktree studio contract enforcer (`docs/specs/ci-and-quality-gates.md` §3).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Agent role scoped to a dedicated Git worktree.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum StudioRole {
    /// Engine/gameplay systems agent (`crates/aetheria-*`, `scripts_src/`, `tables/weapons.toml`).
    Systems,
    /// Level & prefab author (`levels/`, `prefabs/`).
    LevelDesign,
    /// Balance & economy tuner (`tables/`, `invariants/`).
    Balance,
    /// QA & verification agent (`replays/`, `invariants/`, `crates/aetheria-verify/`).
    Qa,
}

/// Audit result emitted by [`audit_worktree_changes`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorktreeAuditReport {
    /// Role audited.
    pub role: StudioRole,
    /// `true` when all changed files are permitted and zero escalations triggered.
    pub passed: bool,
    /// Changed files permitted under `role`.
    pub allowed_files: Vec<String>,
    /// Changed files forbidden or outside `role`'s allowed paths.
    pub forbidden_violations: Vec<String>,
    /// Structured handoff/escalation notes (including `schema_hash`-sensitive edits).
    pub escalations: Vec<String>,
    /// Required pre-merge CI gates for `role`.
    pub required_gates: Vec<String>,
}

const SCHEMA_SENSITIVE_PATHS: &[&str] = &[
    "crates/aetheria-ecs/src/schema.rs",
    "crates/aetheria-blueprint/src/components.rs",
];

fn normalize_path(raw: &str) -> String {
    let slashed = raw.replace('\\', "/");
    slashed
        .strip_prefix("./")
        .unwrap_or(&slashed)
        .trim_start_matches('/')
        .to_string()
}

fn role_gates(role: StudioRole) -> Vec<String> {
    match role {
        StudioRole::Systems => vec![
            "fmt",
            "clippy",
            "feature-guard",
            "wasm-check",
            "test",
            "determinism-check",
            "spec-validate",
            "replay-verify",
            "throughput-bench",
        ],
        StudioRole::LevelDesign => vec![
            "spec-validate",
            "verify-reachability",
            "tier1-contact-sheet-diff",
        ],
        StudioRole::Balance => vec!["spec-validate", "verify-playtest-sweep"],
        StudioRole::Qa => vec!["replay-verify", "ddmin-minimization"],
    }
    .into_iter()
    .map(ToOwned::to_owned)
    .collect()
}

fn matches_prefix(path: &str, rule: &str) -> bool {
    if rule.ends_with('/') {
        path.starts_with(rule)
    } else if rule.ends_with('*') {
        path.starts_with(rule.trim_end_matches('*'))
    } else {
        path == rule
    }
}

fn is_allowed(role: StudioRole, path: &str) -> bool {
    let (allowed, forbidden): (&[&str], &[&str]) = match role {
        StudioRole::Systems => (
            &["crates/aetheria-*", "scripts_src/", "tables/weapons.toml"],
            &["levels/", "assets/", "docs/adr/"],
        ),
        StudioRole::LevelDesign => (&["levels/", "prefabs/"], &["crates/", "scripts_src/"]),
        StudioRole::Balance => (&["tables/", "invariants/"], &["crates/", "levels/"]),
        StudioRole::Qa => (
            &["replays/", "invariants/", "crates/aetheria-verify/"],
            &["tables/", "levels/"],
        ),
    };

    if forbidden.iter().any(|p| matches_prefix(path, p)) {
        return false;
    }
    allowed.iter().any(|p| matches_prefix(path, p))
}

/// Audits changed repository paths against `role`'s worktree ownership contract.
#[must_use]
pub fn audit_worktree_changes(role: StudioRole, changed_files: &[String]) -> WorktreeAuditReport {
    let mut allowed_files = Vec::new();
    let mut forbidden_violations = Vec::new();
    let mut escalations = Vec::new();

    let mut normalized: Vec<String> = changed_files.iter().map(|s| normalize_path(s)).collect();
    normalized.sort_unstable();
    normalized.dedup();

    for path in normalized {
        if path.split('/').any(|seg| seg == "..") {
            forbidden_violations.push(path.clone());
            escalations.push(format!("path traversal rejected: {path}"));
            continue;
        }

        if SCHEMA_SENSITIVE_PATHS.contains(&path.as_str()) {
            escalations.push(format!(
                "schema_hash escalation: '{path}' may alter snapshot compatibility; emit RFC/ADR handoff note before merging"
            ));
        }

        if is_allowed(role, &path) {
            allowed_files.push(path);
        } else {
            forbidden_violations.push(path.clone());
            escalations.push(format!(
                "role boundary violation: '{path}' is outside {role:?} ownership"
            ));
        }
    }

    let passed = forbidden_violations.is_empty() && escalations.is_empty();
    WorktreeAuditReport {
        role,
        passed,
        allowed_files,
        forbidden_violations,
        escalations,
        required_gates: role_gates(role),
    }
}
