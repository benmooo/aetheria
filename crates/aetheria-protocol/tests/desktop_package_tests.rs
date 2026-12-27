//! Integration tests for desktop launcher artifacts and web runtime `.apkg` wiring.

use std::fs;
use std::path::{Path, PathBuf};

use aetheria_protocol::EMBEDDED_BLUEPRINT_URI;
use aetheria_protocol::h6_h7::{BuildPackageParams, BuildPackageResult, handle_build_package};

fn read_file_bytes(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut file = fs::File::open(path).expect("open fixture file");
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("read fixture file");
    bytes
}

fn write_file_bytes(path: &Path, bytes: &[u8]) {
    use std::io::Write;
    let mut file = fs::File::create(path).expect("create fixture file");
    file.write_all(bytes).expect("write fixture file");
}

fn temp_out_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("aetheria_desktop_pkg_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp out dir");
    dir
}

fn build_into(out_dir: &Path, target: &str, wasm_path: Option<&Path>) -> BuildPackageResult {
    handle_build_package(BuildPackageParams {
        project_path: EMBEDDED_BLUEPRINT_URI.to_string(),
        target: target.to_string(),
        profile: Some("release".to_string()),
        out_dir: out_dir.display().to_string(),
        wasm_path: wasm_path.map(|p| p.display().to_string()),
        max_runtime_gzip_bytes: Some(2 * 1024 * 1024),
        license_notice: None,
    })
    .expect("build package")
}

#[test]
fn desktop_targets_emit_deterministic_launcher_artifacts() {
    for (target, filename) in [
        ("macos", "launcher.sh"),
        ("linux", "launcher.sh"),
        ("windows", "launcher.cmd"),
    ] {
        let dir_a = temp_out_dir(&format!("{target}_a"));
        let dir_b = temp_out_dir(&format!("{target}_b"));
        let res_a = build_into(&dir_a, target, None);
        let res_b = build_into(&dir_b, target, None);

        assert_eq!(res_a.target, target);
        assert!(
            res_a.files_written.iter().any(|f| f == filename),
            "{target} files_written: {:?}",
            res_a.files_written
        );
        assert!(!res_a.files_written.iter().any(|f| f == "runtime.js"));
        assert!(!res_a.files_written.iter().any(|f| f == "index.html"));
        assert_eq!(
            res_a.release_manifest.launcher_file.as_deref(),
            Some(filename)
        );

        let launcher_a = read_file_bytes(&dir_a.join(filename));
        let launcher_b = read_file_bytes(&dir_b.join(filename));
        assert!(!launcher_a.is_empty());
        assert_eq!(launcher_a, launcher_b, "{target} launcher deterministic");
        let text = String::from_utf8(launcher_a.clone()).expect("utf8 launcher");
        assert!(text.contains(target));
        assert!(text.contains("release"));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
        assert!(text.contains(&res_a.release_manifest.spec_hash));
        assert!(text.contains("assets.apkg"));
        assert!(text.contains("release_manifest.json"));
        if target == "windows" {
            assert!(text.starts_with("@echo off\r\n"));
            assert!(text.contains("\r\n"));
        } else {
            assert!(text.starts_with("#!/bin/sh\nset -eu\n"));
            assert!(!text.contains('\r'));
        }
        let expected_hash = blake3::hash(&launcher_a).to_hex().to_string();
        assert_eq!(
            res_a.release_manifest.asset_hashes.get(filename),
            Some(&expected_hash)
        );
        assert_eq!(res_a.release_manifest, res_b.release_manifest);
        assert!(dir_a.join("assets.apkg").is_file());
        assert!(dir_a.join("release_manifest.json").is_file());

        let _ = fs::remove_dir_all(&dir_a);
        let _ = fs::remove_dir_all(&dir_b);
    }
}

#[test]
fn web_target_wires_apkg_loader_without_launcher() {
    let out_dir = temp_out_dir("web");
    let res = build_into(&out_dir, "web", None);
    assert!(res.release_manifest.launcher_file.is_none());
    assert!(!res.files_written.iter().any(|f| f.starts_with("launcher")));
    assert!(!out_dir.join("launcher.sh").exists());
    assert!(!out_dir.join("launcher.cmd").exists());
    assert!(res.files_written.iter().any(|f| f == "runtime.js"));

    let runtime_js = fs::read_to_string(out_dir.join("runtime.js")).expect("read runtime.js");
    for needle in [
        "assets.apkg",
        "release_manifest.json",
        "aetheria_load_apkg",
        "ex.aetheria_load_apkg(apkgPtr, apkgBytes.length)",
        "ex.aetheria_alloc(apkgBytes.length)",
        "ex.aetheria_result_ptr()",
        "ex.aetheria_dealloc(apkgPtr, apkgBytes.length)",
        "wasm_verified",
        "pack_hash",
        "aetheria_step(world, mx, my, 32767, 0, btn, 1)",
    ] {
        assert!(runtime_js.contains(needle), "runtime.js missing `{needle}`");
    }
    assert!(!runtime_js.contains("aetheria_step(world, 1, mx, my"));

    let manifest: serde_json::Value =
        serde_json::from_slice(&read_file_bytes(&out_dir.join("release_manifest.json")))
            .expect("parse manifest");
    assert!(manifest.get("launcher_file").is_none());

    let _ = fs::remove_dir_all(&out_dir);
}

#[test]
fn desktop_target_with_explicit_wasm_checks_runtime_in_launcher() {
    let src_dir = temp_out_dir("desktop_wasm_src");
    let wasm_src = src_dir.join("fake.wasm");
    write_file_bytes(&wasm_src, b"\0asm\x01\x00\x00\x00aetheria");
    let out_dir = temp_out_dir("desktop_wasm_out");
    let res = build_into(&out_dir, "linux", Some(&wasm_src));

    assert!(
        res.files_written
            .iter()
            .any(|f| f == "aetheria_player.wasm")
    );
    assert_eq!(
        res.release_manifest.runtime_wasm_file.as_deref(),
        Some("aetheria_player.wasm")
    );
    let launcher = fs::read_to_string(out_dir.join("launcher.sh")).expect("read launcher");
    assert!(launcher.contains("RUNTIME_WASM='aetheria_player.wasm'"));
    assert!(launcher.contains("--runtime $RUNTIME_WASM"));

    let _ = fs::remove_dir_all(&src_dir);
    let _ = fs::remove_dir_all(&out_dir);
}
