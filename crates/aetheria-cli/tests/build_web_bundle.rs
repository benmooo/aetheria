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

    let html = fs::read_to_string(out_dir.join("index.html")).expect("read index.html");
    assert!(html.contains(r#"src="./runtime.js""#));
    assert!(!html.to_ascii_lowercase().contains("director"));
    assert!(!html.to_ascii_lowercase().contains("debug_overlay"));

    let runtime_js = fs::read_to_string(out_dir.join("runtime.js")).expect("read runtime.js");
    assert!(runtime_js.contains("aetheria_create_world"));
    assert!(runtime_js.contains("aetheria_step"));
    assert!(runtime_js.contains("aetheria_render_rgba"));
    assert!(!runtime_js.to_ascii_lowercase().contains("director"));
    assert!(!runtime_js.to_ascii_lowercase().contains("inspector"));

    let _ = fs::remove_dir_all(&out_dir);
}
