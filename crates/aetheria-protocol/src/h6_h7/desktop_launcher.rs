//! Deterministic desktop bundle launcher artifact generation.

use std::path::Path;

/// Returns the launcher filename for a desktop target (`None` for non-desktop targets).
pub(super) fn launcher_filename(target: &str) -> Option<&'static str> {
    match target {
        "macos" | "linux" => Some("launcher.sh"),
        "windows" => Some("launcher.cmd"),
        _ => None,
    }
}

/// Builds the deterministic desktop launcher `(filename, contents)` for packaging.
pub(super) fn build_desktop_launcher(
    target: &str,
    profile: &str,
    engine_version: &str,
    spec_hash: &str,
    runtime_wasm_file: Option<&str>,
) -> Option<(&'static str, String)> {
    let filename = launcher_filename(target)?;
    let contents = if target == "windows" {
        build_windows_cmd(
            target,
            profile,
            engine_version,
            spec_hash,
            runtime_wasm_file,
        )
    } else {
        build_posix_shell(
            target,
            profile,
            engine_version,
            spec_hash,
            runtime_wasm_file,
        )
    };
    Some((filename, contents))
}

/// Marks a generated Unix launcher script executable when supported.
pub(super) fn mark_launcher_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            let mut perms = metadata.permissions();
            let mode = perms.mode() | 0o111;
            perms.set_mode(mode);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn build_posix_shell(
    target: &str,
    profile: &str,
    engine_version: &str,
    spec_hash: &str,
    runtime_wasm_file: Option<&str>,
) -> String {
    let wasm = runtime_wasm_file.unwrap_or("");
    let mut lines = vec![
        "#!/bin/sh".to_string(),
        "set -eu".to_string(),
        "# Aetheria desktop release launcher (deterministic; no network or timestamps)."
            .to_string(),
        format!("TARGET='{target}'"),
        format!("PROFILE='{profile}'"),
        format!("ENGINE_VERSION='{engine_version}'"),
        format!("SPEC_HASH='{spec_hash}'"),
        format!("RUNTIME_WASM='{wasm}'"),
        "APKG_FILE='assets.apkg'".to_string(),
        "MANIFEST_FILE='release_manifest.json'".to_string(),
        "BUNDLE_DIR=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)".to_string(),
        "cd \"$BUNDLE_DIR\"".to_string(),
        "if [ ! -f \"$APKG_FILE\" ]; then".to_string(),
        "  echo \"Aetheria launcher: missing $APKG_FILE\" >&2".to_string(),
        "  exit 1".to_string(),
        "fi".to_string(),
        "if [ ! -f \"$MANIFEST_FILE\" ]; then".to_string(),
        "  echo \"Aetheria launcher: missing $MANIFEST_FILE\" >&2".to_string(),
        "  exit 1".to_string(),
        "fi".to_string(),
    ];
    if !wasm.is_empty() {
        lines.extend([
            "if [ ! -f \"$RUNTIME_WASM\" ]; then".to_string(),
            "  echo \"Aetheria launcher: missing $RUNTIME_WASM\" >&2".to_string(),
            "  exit 1".to_string(),
            "fi".to_string(),
        ]);
    }
    lines.push("echo \"Aetheria $ENGINE_VERSION ($TARGET/$PROFILE) spec $SPEC_HASH\"".to_string());
    lines.push(
        "echo \"Bundle files verified: $APKG_FILE, $MANIFEST_FILE${RUNTIME_WASM:+, $RUNTIME_WASM}\"".to_string(),
    );
    if wasm.is_empty() {
        lines.push("echo \"Launch command: aetheria-player --bundle .\"".to_string());
    } else {
        lines.push(
            "echo \"Launch command: aetheria-player --bundle . --runtime $RUNTIME_WASM\""
                .to_string(),
        );
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn build_windows_cmd(
    target: &str,
    profile: &str,
    engine_version: &str,
    spec_hash: &str,
    runtime_wasm_file: Option<&str>,
) -> String {
    let wasm = runtime_wasm_file.unwrap_or("");
    let mut lines = vec![
        "@echo off".to_string(),
        "rem Aetheria desktop release launcher (deterministic; no network or timestamps)."
            .to_string(),
        "setlocal".to_string(),
        format!("set \"TARGET={target}\""),
        format!("set \"PROFILE={profile}\""),
        format!("set \"ENGINE_VERSION={engine_version}\""),
        format!("set \"SPEC_HASH={spec_hash}\""),
        format!("set \"RUNTIME_WASM={wasm}\""),
        "set \"APKG_FILE=assets.apkg\"".to_string(),
        "set \"MANIFEST_FILE=release_manifest.json\"".to_string(),
        "cd /d \"%~dp0\"".to_string(),
        "if not exist \"%APKG_FILE%\" (".to_string(),
        "  echo Aetheria launcher: missing %APKG_FILE% 1>&2".to_string(),
        "  exit /b 1".to_string(),
        ")".to_string(),
        "if not exist \"%MANIFEST_FILE%\" (".to_string(),
        "  echo Aetheria launcher: missing %MANIFEST_FILE% 1>&2".to_string(),
        "  exit /b 1".to_string(),
        ")".to_string(),
    ];
    if !wasm.is_empty() {
        lines.extend([
            "if not exist \"%RUNTIME_WASM%\" (".to_string(),
            "  echo Aetheria launcher: missing %RUNTIME_WASM% 1>&2".to_string(),
            "  exit /b 1".to_string(),
            ")".to_string(),
        ]);
    }
    lines.push("echo Aetheria %ENGINE_VERSION% (%TARGET%/%PROFILE%) spec %SPEC_HASH%".to_string());
    lines.push("echo Bundle files verified: %APKG_FILE%, %MANIFEST_FILE%".to_string());
    if wasm.is_empty() {
        lines.push("echo Launch command: aetheria-player --bundle .".to_string());
    } else {
        lines.push(
            "echo Launch command: aetheria-player --bundle . --runtime %RUNTIME_WASM%".to_string(),
        );
    }
    lines.push("endlocal".to_string());
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    out
}
