//! Integration test for the turnkey standalone web release bundle (`ci4.turnkey_web_bundle`).

use std::fs;
use std::path::PathBuf;

use aetheria_protocol::EMBEDDED_BLUEPRINT_URI;
use aetheria_protocol::h6_h7::{BuildPackageParams, handle_build_package};

fn temp_out_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("aetheria_web_bundle_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp out dir");
    dir
}

#[test]
fn turnkey_web_bundle_emits_bootable_runtime_js_without_dev_chrome() {
    let out_dir = temp_out_dir("turnkey");
    let res = handle_build_package(BuildPackageParams {
        project_path: EMBEDDED_BLUEPRINT_URI.to_string(),
        target: "web".to_string(),
        profile: Some("release".to_string()),
        out_dir: out_dir.display().to_string(),
        wasm_path: None,
        max_runtime_gzip_bytes: Some(2 * 1024 * 1024),
        license_notice: None,
    })
    .expect("build turnkey web bundle");

    assert_eq!(res.target, "web");
    assert_eq!(res.profile, "release");
    assert!(!res.release_manifest.dev_chrome_included);
    assert!(res.files_written.iter().any(|f| f == "index.html"));
    assert!(res.files_written.iter().any(|f| f == "runtime.js"));
    assert!(
        res.files_written
            .iter()
            .any(|f| f == "release_manifest.json")
    );
    assert!(res.files_written.iter().any(|f| f == "LICENSE_NOTICE.txt"));
    assert!(res.files_written.iter().any(|f| f == "assets.apkg"));

    // Packaged project files are embedded in a deterministic content-addressed `.apkg`.
    let apkg_bytes = fs::read(out_dir.join("assets.apkg")).expect("read assets.apkg");
    assert!(apkg_bytes.starts_with(b"APKG"), "assets.apkg magic header");
    let apkg = aetheria_spec::AssetPack::decode(&apkg_bytes).expect("decode assets.apkg");
    assert!(
        apkg.get("game.toml").is_some(),
        "assets.apkg contains game.toml"
    );
    assert!(
        apkg.get("assets.apkg").is_none(),
        "assets.apkg must not recursively include itself"
    );
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(out_dir.join("release_manifest.json")).expect("read release_manifest.json"),
    )
    .expect("parse release_manifest.json");
    let expected_apkg_hash = blake3::hash(&apkg_bytes).to_hex().to_string();
    assert_eq!(
        manifest["asset_hashes"]["assets.apkg"].as_str(),
        Some(expected_apkg_hash.as_str())
    );
    assert!(
        manifest["asset_hashes"]["game.toml"].is_string(),
        "manifest hashes packaged project files"
    );

    let html = fs::read_to_string(out_dir.join("index.html")).expect("read index.html");
    assert!(html.contains(r#"src="./runtime.js""#));
    assert!(!html.to_ascii_lowercase().contains("director"));
    assert!(!html.to_ascii_lowercase().contains("debug_overlay"));

    let runtime_js = fs::read_to_string(out_dir.join("runtime.js")).expect("read runtime.js");
    assert!(runtime_js.contains("aetheria_create_world"));
    assert!(runtime_js.contains("aetheria_step"));
    assert!(
        runtime_js.contains("aetheria_load_apkg"),
        "runtime.js must call the WASM aetheria_load_apkg export"
    );
    assert!(
        runtime_js.contains("aetheria_load_apkg(apkgPtr, apkgBytes.length)"),
        "runtime.js must pass packaged assets.apkg bytes into aetheria_load_apkg"
    );
    assert!(
        runtime_js.contains("aetheria_result_ptr()"),
        "runtime.js must read the WASM loader result JSON"
    );
    assert!(
        runtime_js.contains("wasm_verified"),
        "runtime.js must expose wasm_verified APKG metadata"
    );
    assert!(
        runtime_js.contains("pack_hash"),
        "runtime.js must expose the WASM-verified pack_hash"
    );
    assert!(
        runtime_js.contains("window.__AETHERIA_RELEASE__"),
        "runtime.js must publish release metadata for the boot harness"
    );
    assert!(
        runtime_js.contains("assets.apkg"),
        "runtime.js must fetch/validate packaged assets.apkg"
    );
    assert!(
        runtime_js.contains("aetheria_step(world, mx, my, 32767, 0, btn, 1)"),
        "runtime.js must call aetheria_step with the real WASM ABI argument order"
    );
    assert!(
        !runtime_js.contains("aetheria_step(world, 1, mx, my"),
        "runtime.js must not use the broken aetheria_step argument order"
    );
    assert!(runtime_js.contains("aetheria_render_rgba"));
    assert!(!runtime_js.to_ascii_lowercase().contains("director"));
    assert!(!runtime_js.to_ascii_lowercase().contains("inspector"));

    let _ = fs::remove_dir_all(&out_dir);
}

#[test]
fn assets_apkg_packaging_is_byte_deterministic_across_builds() {
    let dir_a = temp_out_dir("apkg_a");
    let dir_b = temp_out_dir("apkg_b");
    let build = |out: &PathBuf| {
        handle_build_package(BuildPackageParams {
            project_path: EMBEDDED_BLUEPRINT_URI.to_string(),
            target: "web".to_string(),
            profile: Some("release".to_string()),
            out_dir: out.display().to_string(),
            wasm_path: None,
            max_runtime_gzip_bytes: Some(2 * 1024 * 1024),
            license_notice: None,
        })
        .expect("build turnkey web bundle")
    };
    let res_a = build(&dir_a);
    let res_b = build(&dir_b);
    let apkg_a = fs::read(dir_a.join("assets.apkg")).expect("read assets.apkg a");
    let apkg_b = fs::read(dir_b.join("assets.apkg")).expect("read assets.apkg b");
    assert_eq!(apkg_a, apkg_b, "assets.apkg bytes must be deterministic");
    assert_eq!(res_a.release_manifest, res_b.release_manifest);
    assert_eq!(
        res_a.release_manifest.asset_hashes.get("assets.apkg"),
        res_b.release_manifest.asset_hashes.get("assets.apkg")
    );
    let decoded = aetheria_spec::AssetPack::decode(&apkg_a).expect("decode deterministic apkg");
    assert!(decoded.get("game.toml").is_some());
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}
