//! `qa.audit` command handler auditing production LOC limits, sim crate dependency
//! boundaries, and unused `[workspace.dependencies]` deterministically.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use toml::Value;

use super::SessionManager;
use crate::commands::{
    DEFAULT_QA_MAX_LOC, QaAuditParams, QaAuditResult, QaBoundaryViolation, QaFileViolation,
};
use crate::error::{ErrorCode, ProtocolError};

const SIM_CRATES: &[&str] = &[
    "aetheria-math",
    "aetheria-ecs",
    "aetheria-physics",
    "aetheria-spec",
    "aetheria-script",
    "aetheria-sim",
    "aetheria-gameplay",
];

const FORBIDDEN_SIM_DEPS: &[&str] = &[
    "wgpu",
    "winit",
    "cpal",
    "gilrs",
    "tiny-skia",
    "tokio",
    "aetheria-ui",
    "aetheria-audio",
    "aetheria-render",
    "aetheria-net",
];

impl SessionManager {
    pub(super) fn qa_audit(&self, p: QaAuditParams) -> Result<QaAuditResult, ProtocolError> {
        let max_loc = p.max_loc.unwrap_or(DEFAULT_QA_MAX_LOC);
        if max_loc == 0 {
            return Err(ProtocolError::invalid_params("max_loc must be >= 1"));
        }
        let raw_root = p.root_path.as_deref().unwrap_or(".");
        let root = resolve_audit_root(raw_root)?;

        let crate_names = collect_crate_dirs(&root)?;
        let mut total_prod_files = 0usize;
        let mut files_over_limit = Vec::new();

        for crate_name in &crate_names {
            let src_dir = root.join("crates").join(crate_name).join("src");
            let mut rs_files = Vec::new();
            walk_files(&src_dir, is_prod_rs_file, &mut rs_files)?;
            for file in rs_files {
                total_prod_files += 1;
                let loc = count_file_lines(&file)?;
                if loc > max_loc {
                    files_over_limit.push(QaFileViolation {
                        path: relative_posix(&root, &file),
                        crate_name: crate_name.clone(),
                        loc,
                        limit: max_loc,
                    });
                }
            }
        }

        let viewer_src = root.join("viewer").join("src");
        let mut viewer_files = Vec::new();
        walk_files(&viewer_src, is_prod_ts_file, &mut viewer_files)?;
        for file in viewer_files {
            total_prod_files += 1;
            let loc = count_file_lines(&file)?;
            if loc > max_loc {
                files_over_limit.push(QaFileViolation {
                    path: relative_posix(&root, &file),
                    crate_name: "viewer".to_string(),
                    loc,
                    limit: max_loc,
                });
            }
        }

        files_over_limit.sort_by(|a, b| b.loc.cmp(&a.loc).then_with(|| a.path.cmp(&b.path)));

        let mut boundary_violations = Vec::new();
        let mut referenced_deps = BTreeSet::new();

        for crate_name in &crate_names {
            let cargo_path = root.join("crates").join(crate_name).join("Cargo.toml");
            let text = std::fs::read_to_string(&cargo_path).map_err(|err| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("Failed reading `{}`: {err}", cargo_path.display()),
                )
            })?;
            let deps = parse_member_deps(&text, &cargo_path)?;
            if SIM_CRATES.contains(&crate_name.as_str()) {
                for forbidden in FORBIDDEN_SIM_DEPS {
                    if deps.contains(*forbidden) {
                        boundary_violations.push(QaBoundaryViolation {
                            crate_name: crate_name.clone(),
                            forbidden_dep: (*forbidden).to_string(),
                        });
                    }
                }
            }
            referenced_deps.extend(deps);
        }

        boundary_violations.sort_by(|a, b| {
            a.crate_name
                .cmp(&b.crate_name)
                .then_with(|| a.forbidden_dep.cmp(&b.forbidden_dep))
        });

        let unused_workspace_deps = find_unused_workspace_deps(&root, &referenced_deps)?;
        let ok = files_over_limit.is_empty()
            && boundary_violations.is_empty()
            && unused_workspace_deps.is_empty();

        Ok(QaAuditResult {
            ok,
            total_prod_files,
            files_over_limit,
            boundary_violations,
            unused_workspace_deps,
        })
    }
}

fn resolve_audit_root(raw_root: &str) -> Result<PathBuf, ProtocolError> {
    let path = Path::new(raw_root);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ProtocolError::path_escape(format!(
            "Path traversal (`..`) rejected in root_path: `{raw_root}`"
        )));
    }
    let canon = std::fs::canonicalize(path).map_err(|err| {
        ProtocolError::path_escape(format!("Invalid root_path `{raw_root}`: {err}"))
    })?;
    if !canon.is_dir() {
        return Err(ProtocolError::invalid_params(format!(
            "root_path `{raw_root}` is not a directory"
        )));
    }
    Ok(canon)
}

fn collect_crate_dirs(root: &Path) -> Result<Vec<String>, ProtocolError> {
    let crates_dir = root.join("crates");
    if !crates_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut dirs = Vec::new();
    let entries = std::fs::read_dir(&crates_dir).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading `{}`: {err}", crates_dir.display()),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|err| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("Directory error: {err}"))
        })?;
        let path = entry.path();
        if path.is_dir()
            && path.join("Cargo.toml").is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            dirs.push(name.to_string());
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn walk_files(
    dir: &Path,
    predicate: fn(&str) -> bool,
    out: &mut Vec<PathBuf>,
) -> Result<(), ProtocolError> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries = Vec::new();
    let read = std::fs::read_dir(dir).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading `{}`: {err}", dir.display()),
        )
    })?;
    for entry in read {
        let entry = entry.map_err(|err| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("Directory error: {err}"))
        })?;
        entries.push(entry);
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type().map_err(|err| {
            ProtocolError::new(ErrorCode::ErrInternal, format!("Stat error: {err}"))
        })?;
        if file_type.is_dir() {
            walk_files(&path, predicate, out)?;
        } else if file_type.is_file()
            && let Some(name) = entry.file_name().to_str()
            && predicate(name)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn is_prod_rs_file(name: &str) -> bool {
    name.ends_with(".rs") && name != "tests.rs" && !name.starts_with("tests_")
}

fn is_prod_ts_file(name: &str) -> bool {
    (name.ends_with(".ts") || name.ends_with(".tsx"))
        && !name.ends_with(".test.ts")
        && !name.ends_with(".test.tsx")
}

fn count_file_lines(path: &Path) -> Result<usize, ProtocolError> {
    let text = std::fs::read_to_string(path).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading `{}`: {err}", path.display()),
        )
    })?;
    Ok(count_lines(&text))
}

fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let newlines = text.bytes().filter(|&b| b == b'\n').count();
    if text.ends_with('\n') {
        newlines
    } else {
        newlines + 1
    }
}

fn relative_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn parse_member_deps(toml_text: &str, path: &Path) -> Result<BTreeSet<String>, ProtocolError> {
    let value: Value = toml::from_str(toml_text).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrSpecValidation,
            format!("Failed parsing `{}`: {err}", path.display()),
        )
    })?;
    let mut deps = BTreeSet::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        collect_dep_table(value.get(section), &mut deps);
    }
    if let Some(Value::Table(targets)) = value.get("target") {
        for target_cfg in targets.values() {
            for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                collect_dep_table(target_cfg.get(section), &mut deps);
            }
        }
    }
    Ok(deps)
}

fn collect_dep_table(node: Option<&Value>, out: &mut BTreeSet<String>) {
    if let Some(Value::Table(tbl)) = node {
        for key in tbl.keys() {
            out.insert(key.clone());
        }
    }
}

fn find_unused_workspace_deps(
    root: &Path,
    referenced_deps: &BTreeSet<String>,
) -> Result<Vec<String>, ProtocolError> {
    let ws_cargo = root.join("Cargo.toml");
    if !ws_cargo.is_file() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&ws_cargo).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading `{}`: {err}", ws_cargo.display()),
        )
    })?;
    let value: Value = toml::from_str(&text).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrSpecValidation,
            format!("Failed parsing `{}`: {err}", ws_cargo.display()),
        )
    })?;
    let mut ws_deps = BTreeSet::new();
    if let Some(ws) = value.get("workspace") {
        collect_dep_table(ws.get("dependencies"), &mut ws_deps);
    }
    Ok(ws_deps
        .into_iter()
        .filter(|dep| !referenced_deps.contains(dep))
        .collect())
}
