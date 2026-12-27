//! Integration tests for desktop release bundles and deterministic launcher artifacts.

use std::fs;
use std::process::Command;

use aetheria_protocol::EMBEDDED_BLUEPRINT_URI;
use aetheria_protocol::h6_h7::{BuildPackageParams, BuildPackageResult, handle_build_package};
use serde_json::Value;

fn temp_out_dir(tag: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("aetheria_cli_desktop_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp out dir");
    dir
}

fn build(target: &str, out_dir: &std::path::Path) -> BuildPackageResult {
    handle_build_package(BuildPackageParams {
        project_path: EMBEDDED_BLUEPRINT_URI.to_string(),
        target: target.to_string(),
        profile: Some("release".to_string()),
        out_dir: out_dir.display().to_string(),
        wasm_path: None,
        max_runtime_gzip_bytes: Some(2 * 1024 * 1024),
        license_notice: None,
    })
    .expect("build desktop bundle")
}

#[test]
fn desktop_targets_emit_hashed_deterministic_launcher_artifacts() {
    for (target, filename) in [
        ("macos", "launcher.sh"),
        ("linux", "launcher.sh"),
        ("windows", "launcher.cmd"),
    ] {
        let dir_a = temp_out_dir(&format!("{target}_a"));
        let dir_b = temp_out_dir(&format!("{target}_b"));
        let res_a = build(target, &dir_a);
        let res_b = build(target, &dir_b);

        assert_eq!(res_a.target, target);
        assert_eq!(res_a.profile, "release");
        assert_eq!(
            res_a.release_manifest.launcher_file.as_deref(),
            Some(filename)
        );
        assert!(
            res_a
                .files_written
                .iter()
                .any(|entry| entry == filename && entry.contains("launcher")),
            "{target} files_written must contain {filename}: {:?}",
            res_a.files_written
        );

        let launcher_a = fs::read(dir_a.join(filename)).expect("read launcher a");
        let launcher_b = fs::read(dir_b.join(filename)).expect("read launcher b");
        assert!(!launcher_a.is_empty(), "{target} launcher must be nonempty");
        assert_eq!(
            launcher_a, launcher_b,
            "{target} launcher bytes must be deterministic across builds"
        );
        let text = String::from_utf8(launcher_a.clone()).expect("launcher must be UTF-8");
        assert!(
            text.contains("assets.apkg"),
            "launcher references assets.apkg"
        );
        assert!(
            text.contains("release_manifest.json"),
            "launcher references release_manifest.json"
        );
        if target == "windows" {
            assert!(text.starts_with("@echo off\r\n"));
        } else {
            assert!(text.starts_with("#!/bin/sh\n"));
            assert!(text.contains("set -eu"));
        }

        let expected_hash = blake3::hash(&launcher_a).to_hex().to_string();
        assert_eq!(
            res_a.release_manifest.asset_hashes.get(filename),
            Some(&expected_hash),
            "{target} manifest must hash the launcher artifact"
        );
        let manifest: Value = serde_json::from_slice(
            &fs::read(dir_a.join("release_manifest.json")).expect("read manifest"),
        )
        .expect("parse release_manifest.json");
        assert_eq!(manifest["target"].as_str(), Some(target));
        assert_eq!(manifest["launcher_file"].as_str(), Some(filename));
        assert_eq!(
            manifest["asset_hashes"][filename].as_str(),
            Some(expected_hash.as_str())
        );
        assert_eq!(res_a.release_manifest, res_b.release_manifest);

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }
}

#[test]
fn web_target_emits_no_launcher_artifact() {
    let out_dir = temp_out_dir("web_no_launcher");
    let res = build("web", &out_dir);

    assert!(res.release_manifest.launcher_file.is_none());
    assert!(
        !res.files_written
            .iter()
            .any(|entry| entry.starts_with("launcher")),
        "web bundle must not emit a launcher: {:?}",
        res.files_written
    );
    assert!(
        !res.release_manifest
            .asset_hashes
            .keys()
            .any(|key| key.starts_with("launcher")),
        "web manifest must not hash a launcher"
    );
    assert!(!out_dir.join("launcher.sh").exists());
    assert!(!out_dir.join("launcher.cmd").exists());

    let _ = fs::remove_dir_all(&out_dir);
}

#[test]
fn cli_build_desktop_manifest_reports_launcher_json() {
    let out_dir = temp_out_dir("cli_macos");
    let output = Command::new(env!("CARGO_BIN_EXE_aetheria"))
        .args([
            "--json",
            "build",
            "--target",
            "macos",
            "--profile",
            "release",
            "--out",
            out_dir.to_str().expect("utf8 out dir"),
        ])
        .output()
        .expect("run aetheria build macos");
    assert!(
        output.status.success(),
        "aetheria build failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let result: Value = serde_json::from_str(stdout.trim()).expect("parse CLI JSON result");
    assert_eq!(result["target"].as_str(), Some("macos"));
    let files = result["files_written"]
        .as_array()
        .expect("files_written array");
    assert!(
        files.iter().any(|f| f.as_str() == Some("launcher.sh")),
        "CLI files_written must include launcher.sh: {files:?}"
    );
    assert!(
        files.iter().any(|f| f.as_str() == Some("assets.apkg")),
        "CLI files_written must include assets.apkg"
    );
    let launcher = fs::read(out_dir.join("launcher.sh")).expect("read launcher.sh");
    assert!(!launcher.is_empty());
    assert!(
        String::from_utf8(launcher)
            .expect("utf8 launcher")
            .starts_with("#!/bin/sh\n")
    );

    let _ = fs::remove_dir_all(&out_dir);
}
