//! `build.package` handler (release bundle + `release_manifest.json` + gzipped WASM budget gate).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use aetheria_blueprint::{blueprint_schema_registry, build_blueprint_sim};
use aetheria_math::StateHash;
use aetheria_spec::ingest::write_file_atomic;
use aetheria_spec::{compile_project, is_safe_relative_path};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};
use crate::session::EMBEDDED_BLUEPRINT_URI;

use super::asset_ingest::map_ingest_err;
use super::{DEFAULT_LICENSE_NOTICE, DEFAULT_MAX_RUNTIME_GZIP_BYTES, read_file_bytes};

/// Params for `build.package`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildPackageParams {
    /// Project directory (or `"embedded://blueprint"`).
    pub project_path: String,
    /// Target platform (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Build profile (`release` default, or `dev`).
    #[serde(default)]
    pub profile: Option<String>,
    /// Output directory where the clean release bundle and `release_manifest.json` are written.
    pub out_dir: String,
    /// Optional explicit path to the runtime `.wasm` binary (measured against `max_runtime_gzip_bytes`).
    #[serde(default)]
    pub wasm_path: Option<String>,
    /// Optional override for the gzipped runtime WASM byte budget (default `2_621_440` = `2.5 MiB`).
    #[serde(default)]
    pub max_runtime_gzip_bytes: Option<u64>,
    /// Optional custom license notice text.
    #[serde(default)]
    pub license_notice: Option<String>,
}

/// Canonical `release_manifest.json` written by `build.package` (ADR-0012 §4.1).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseManifest {
    /// Release manifest schema version.
    pub format_version: u32,
    /// Short platform target (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Canonical Rust target triple.
    pub target_triple: String,
    /// Build profile (`release` or `dev`).
    pub profile: String,
    /// Aetheria engine version.
    pub engine_version: String,
    /// `false` in release builds (no Director Console debug chrome).
    pub dev_chrome_included: bool,
    /// Compiled project `spec_hash` hex.
    pub spec_hash: String,
    /// ECS component registry `schema_hash` hex.
    pub schema_hash: String,
    /// `BLAKE3` hashes of all packaged project files/assets sorted by relative path.
    pub asset_hashes: BTreeMap<String, String>,
    /// Relative filename of the packaged runtime WASM binary, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_wasm_file: Option<String>,
    /// Uncompressed runtime WASM size in bytes, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_wasm_bytes: Option<u64>,
    /// Gzipped runtime WASM size in bytes, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_gzip_bytes: Option<u64>,
    /// Enforced gzipped runtime WASM budget ceiling in bytes.
    pub max_runtime_gzip_bytes: u64,
    /// `true` when the runtime WASM size check passed (or no WASM artifact was supplied).
    pub size_budget_passed: bool,
    /// Included license notice text.
    pub license_notice: String,
}

/// Result for `build.package`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildPackageResult {
    /// Destination directory path.
    pub output_dir: String,
    /// Target platform (`web`, `macos`, `linux`, `windows`).
    pub target: String,
    /// Build profile (`release` or `dev`).
    pub profile: String,
    /// Generated release manifest object.
    pub release_manifest: ReleaseManifest,
    /// Measured gzipped runtime WASM size in bytes, if present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_gzip_bytes: Option<u64>,
    /// Whether the runtime WASM size budget gate passed.
    pub size_budget_passed: bool,
    /// Packaged relative file paths written into `output_dir`.
    pub files_written: Vec<String>,
}

pub fn handle_build_package(p: BuildPackageParams) -> Result<BuildPackageResult, ProtocolError> {
    let (target_name, target_triple) = parse_build_target(&p.target)?;
    let profile = match p
        .profile
        .as_deref()
        .unwrap_or("release")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "release" => "release",
        "dev" | "debug" => "dev",
        other => {
            return Err(ProtocolError::invalid_params(format!(
                "unknown build profile `{other}` (expected release|dev)"
            )));
        }
    };
    let max_gzip = p
        .max_runtime_gzip_bytes
        .unwrap_or(DEFAULT_MAX_RUNTIME_GZIP_BYTES);
    let dev_chrome_included = profile == "dev";
    let license_notice = p
        .license_notice
        .unwrap_or_else(|| DEFAULT_LICENSE_NOTICE.to_string());

    let out_dir = PathBuf::from(&p.out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed creating out_dir `{}`: {e}", out_dir.display()),
        )
    })?;
    let canon_out = std::fs::canonicalize(&out_dir).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed canonicalizing out_dir: {e}"),
        )
    })?;

    // Gather project files (excluding dev chrome and VCS/build artifacts).
    let mut toml_files = BTreeMap::new();
    let mut all_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    if p.project_path == EMBEDDED_BLUEPRINT_URI {
        for (rel, content) in aetheria_blueprint::default_project_files() {
            toml_files.insert(rel.clone(), content.clone());
            all_files.insert(rel, content.into_bytes());
        }
    } else {
        let proj_root = std::fs::canonicalize(&p.project_path).map_err(|e| {
            ProtocolError::path_escape(format!("Invalid project_path `{}`: {e}", p.project_path))
        })?;
        collect_release_files(&proj_root, &proj_root, dev_chrome_included, &mut all_files)?;
        for (rel, bytes) in &all_files {
            if rel.ends_with(".toml")
                && let Ok(text) = std::str::from_utf8(bytes)
            {
                toml_files.insert(rel.clone(), text.to_string());
            }
        }
    }

    // Compute canonical spec_hash and schema_hash.
    let reg = blueprint_schema_registry();
    let schema_hash = {
        let sim = build_blueprint_sim("floor_01_hub", 1, 1, 1)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        StateHash::from_bytes(sim.world().schema_hash()).to_hex()
    };
    let spec_hash = if toml_files.contains_key("game.toml") {
        compile_project(&toml_files, Some(&reg))
            .map(|proj| proj.spec_hash.to_hex())
            .map_err(|rep| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    "project failed spec validation during release packaging",
                )
                .with_diagnostics(rep.diagnostics)
            })?
    } else {
        let mut hasher = blake3::Hasher::new();
        for (rel, bytes) in &all_files {
            hasher.update(rel.as_bytes());
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        StateHash::from_bytes(*hasher.finalize().as_bytes()).to_hex()
    };

    // Check optional runtime WASM artifact & measure gzipped size via `gzip -c`.
    let candidate_wasm = p.wasm_path.as_deref().map(PathBuf::from).or_else(|| {
        if target_name == "web" {
            for default_path in [
                "target/wasm32-unknown-unknown/release/aetheria_player.wasm",
                "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
            ] {
                let pb = PathBuf::from(default_path);
                if pb.is_file() {
                    return Some(pb);
                }
            }
        }
        None
    });

    // Embed a deterministic content-addressed `assets.apkg` covering all packaged project files.
    let apkg_entries = all_files
        .iter()
        .filter(|(rel, _)| rel.as_str() != "assets.apkg")
        .map(|(rel, bytes)| {
            let source = aetheria_spec::AssetSource::new(rel.clone(), bytes.clone());
            match asset_kind_for(rel) {
                Some(kind) => source.with_kind(kind),
                None => source,
            }
        })
        .collect::<Vec<_>>();
    let apkg = aetheria_spec::AssetPack::from_entries(apkg_entries).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed building assets.apkg: {err}"),
        )
    })?;
    let apkg_bytes = apkg.encode();
    all_files.remove("assets.apkg");
    all_files.insert("assets.apkg".to_string(), apkg_bytes);

    let mut asset_hashes = BTreeMap::new();
    let mut files_written = Vec::new();
    for (rel, bytes) in &all_files {
        asset_hashes.insert(rel.clone(), blake3::hash(bytes).to_hex().to_string());
        let _ = write_file_atomic(&canon_out, rel, bytes).map_err(map_ingest_err)?;
        files_written.push(rel.clone());
    }

    let mut runtime_wasm_file = None;
    let mut runtime_wasm_bytes = None;
    let mut runtime_gzip_bytes = None;
    let mut size_budget_passed = true;

    if let Some(wasm_src) = candidate_wasm {
        if !wasm_src.is_file() {
            return Err(ProtocolError::invalid_params(format!(
                "wasm_path `{}` does not exist",
                wasm_src.display()
            )));
        }
        let wasm_bytes = read_file_bytes(&wasm_src)?;
        let raw_len = wasm_bytes.len() as u64;
        let gzip_len = measure_gzip_size(&wasm_src)?;
        let wasm_dest_name = "aetheria_player.wasm".to_string();
        let wasm_hash = blake3::hash(&wasm_bytes).to_hex().to_string();
        let _ =
            write_file_atomic(&canon_out, &wasm_dest_name, &wasm_bytes).map_err(map_ingest_err)?;
        asset_hashes.insert(wasm_dest_name.clone(), wasm_hash);
        files_written.push(wasm_dest_name.clone());

        runtime_wasm_file = Some(wasm_dest_name);
        runtime_wasm_bytes = Some(raw_len);
        runtime_gzip_bytes = Some(gzip_len);
        size_budget_passed = gzip_len <= max_gzip;
    }

    if target_name == "web" {
        let runtime_js = build_release_web_runtime_js(runtime_wasm_file.as_deref());
        let _ = write_file_atomic(&canon_out, "runtime.js", runtime_js.as_bytes())
            .map_err(map_ingest_err)?;
        files_written.push("runtime.js".to_string());

        let html = build_release_web_html(runtime_wasm_file.as_deref(), dev_chrome_included);
        let _ =
            write_file_atomic(&canon_out, "index.html", html.as_bytes()).map_err(map_ingest_err)?;
        files_written.push("index.html".to_string());
    }

    let _ = write_file_atomic(&canon_out, "LICENSE_NOTICE.txt", license_notice.as_bytes())
        .map_err(map_ingest_err)?;
    files_written.push("LICENSE_NOTICE.txt".to_string());

    let manifest = ReleaseManifest {
        format_version: 1,
        target: target_name.to_string(),
        target_triple: target_triple.to_string(),
        profile: profile.to_string(),
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        dev_chrome_included,
        spec_hash,
        schema_hash,
        asset_hashes,
        runtime_wasm_file,
        runtime_wasm_bytes,
        runtime_gzip_bytes,
        max_runtime_gzip_bytes: max_gzip,
        size_budget_passed,
        license_notice,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
    let _ = write_file_atomic(
        &canon_out,
        "release_manifest.json",
        manifest_json.as_bytes(),
    )
    .map_err(map_ingest_err)?;
    files_written.push("release_manifest.json".to_string());
    files_written.sort();

    if !size_budget_passed {
        return Err(ProtocolError::new(
            ErrorCode::ErrSpecValidation,
            format!(
                "runtime WASM gzipped size ({} bytes) exceeds budget ({max_gzip} bytes)",
                runtime_gzip_bytes.unwrap_or(0)
            ),
        ));
    }

    Ok(BuildPackageResult {
        output_dir: canon_out.display().to_string(),
        target: target_name.to_string(),
        profile: profile.to_string(),
        release_manifest: manifest,
        runtime_gzip_bytes,
        size_budget_passed,
        files_written,
    })
}

fn asset_kind_for(rel: &str) -> Option<&'static str> {
    let ext = rel.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "toml" | "json" | "yaml" | "yml" => "config",
        "md" | "txt" => "text",
        "png" | "jpg" | "jpeg" | "webp" => "image",
        "wav" | "ogg" => "audio",
        "gd" | "lua" | "js" => "script",
        _ => "binary",
    })
}

fn parse_build_target(raw: &str) -> Result<(&'static str, &'static str), ProtocolError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "web" | "wasm" | "wasm32" => Ok(("web", "wasm32-unknown-unknown")),
        "macos" | "darwin" => Ok(("macos", "aarch64-apple-darwin")),
        "linux" => Ok(("linux", "x86_64-unknown-linux-gnu")),
        "windows" | "win" => Ok(("windows", "x86_64-pc-windows-msvc")),
        other => Err(ProtocolError::invalid_params(format!(
            "unknown build target `{other}` (expected web|macos|linux|windows)"
        ))),
    }
}

fn collect_release_files(
    root: &Path,
    dir: &Path,
    include_dev: bool,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), ProtocolError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir failed: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, format!("read_dir entry: {e}")))?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        // Exclude VCS, target caches, tests, and Director Console debug chrome in release mode.
        if matches!(
            name,
            ".git" | "target" | "dist" | "node_modules" | ".aetheria"
        ) {
            continue;
        }
        if !include_dev {
            let lower = name.to_ascii_lowercase();
            if lower.contains("director") || lower.contains("debug_overlay") {
                continue;
            }
        }
        if path.is_dir() {
            collect_release_files(root, &path, include_dev, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| ProtocolError::path_escape("release file escaped root"))?
                .to_string_lossy()
                .replace('\\', "/");
            if !is_safe_relative_path(&rel) {
                return Err(ProtocolError::path_escape(format!(
                    "ERR_PATH_ESCAPE: unsafe release file path `{rel}`"
                )));
            }
            out.insert(rel, read_file_bytes(&path)?);
        }
    }
    Ok(())
}

fn measure_gzip_size(path: &Path) -> Result<u64, ProtocolError> {
    let output = Command::new("gzip")
        .arg("-c")
        .arg(path)
        .output()
        .map_err(|e| {
            ProtocolError::new(
                ErrorCode::ErrInternal,
                format!("failed running `gzip -c` on `{}`: {e}", path.display()),
            )
        })?;
    if !output.status.success() {
        return Err(ProtocolError::new(
            ErrorCode::ErrInternal,
            format!(
                "`gzip -c` failed for `{}`: {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr)
            ),
        ));
    }
    Ok(output.stdout.len() as u64)
}

fn build_release_web_runtime_js(wasm_file: Option<&str>) -> String {
    let wasm_name = wasm_file.unwrap_or("aetheria_player.wasm");
    format!(
        r#"// Aetheria turnkey standalone web runtime (release mode).
const WIDTH = 640;
const HEIGHT = 360;
const TICK_MS = 1000 / 60;
const LAYER_WORLD = 0x07;

async function boot() {{
  const canvas = document.getElementById("aetheria-canvas");
  const ctx = canvas.getContext("2d");
  const manifest = await (await fetch("./release_manifest.json")).json();
  const apkgResp = await fetch("./assets.apkg");
  if (!apkgResp.ok) {{
    throw new Error(`Failed loading assets.apkg: ${{apkgResp.status}}`);
  }}
  const apkgBytes = new Uint8Array(await apkgResp.arrayBuffer());
  if (apkgBytes.length < 16) {{
    throw new Error(`Invalid assets.apkg: expected at least 16 header bytes, got ${{apkgBytes.length}}`);
  }}
  if (
    apkgBytes[0] !== 0x41 ||
    apkgBytes[1] !== 0x50 ||
    apkgBytes[2] !== 0x4b ||
    apkgBytes[3] !== 0x47
  ) {{
    throw new Error("Invalid assets.apkg: bad magic (expected APKG)");
  }}
  const apkgView = new DataView(apkgBytes.buffer, apkgBytes.byteOffset, apkgBytes.byteLength);
  const apkgVersion = apkgView.getUint16(4, true);
  const apkgFlags = apkgView.getUint16(6, true);
  const apkgBlobs = apkgView.getUint32(8, true);
  const apkgEntries = apkgView.getUint32(12, true);
  if (apkgVersion !== 1) {{
    throw new Error(`Invalid assets.apkg: unsupported format version ${{apkgVersion}}`);
  }}
  manifest.apkg = {{
    bytes: apkgBytes.length,
    version: apkgVersion,
    flags: apkgFlags,
    blobs: apkgBlobs,
    entries: apkgEntries,
  }};
  window.__AETHERIA_RELEASE__ = manifest;
  const wasmResp = await fetch("./{wasm_name}");
  if (!wasmResp.ok) {{
    throw new Error(`Failed loading {wasm_name}: ${{wasmResp.status}}`);
  }}
  const {{ instance }} = await WebAssembly.instantiate(await wasmResp.arrayBuffer(), {{}});
  const ex = instance.exports;
  const enc = new TextEncoder();
  const writeStr = (str) => {{
    const bytes = enc.encode(str);
    const ptr = ex.aetheria_alloc(bytes.length);
    new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
    return {{ ptr, len: bytes.length }};
  }};
  const lvl = writeStr("floor_01_hub");
  const world = ex.aetheria_create_world(lvl.ptr, lvl.len, 0xae74e21a, 0x00000001, 120);
  ex.aetheria_dealloc(lvl.ptr, lvl.len);
  if (!(world >= 1)) {{
    throw new Error(`Failed creating world (handle=${{world}})`);
  }}

  const keys = new Set();
  window.addEventListener("keydown", (e) => keys.add(e.code));
  window.addEventListener("keyup", (e) => keys.delete(e.code));

  const img = ctx.createImageData(WIDTH, HEIGHT);
  let last = performance.now();
  let acc = 0;

  function sampleInput() {{
    const mx = (keys.has("KeyD") || keys.has("ArrowRight") ? 1 : 0) - (keys.has("KeyA") || keys.has("ArrowLeft") ? 1 : 0);
    const my = (keys.has("KeyS") || keys.has("ArrowDown") ? 1 : 0) - (keys.has("KeyW") || keys.has("ArrowUp") ? 1 : 0);
    const btn = (keys.has("KeyJ") ? 1 : 0) | (keys.has("Space") || keys.has("ShiftLeft") ? 4 : 0);
    return {{ mx, my, btn }};
  }}

  function frame(now) {{
    acc = Math.min(acc + (now - last), 100);
    last = now;
    while (acc >= TICK_MS) {{
      const {{ mx, my, btn }} = sampleInput();
      ex.aetheria_step(world, mx, my, 32767, 0, btn, 1);
      acc -= TICK_MS;
    }}
    const len = ex.aetheria_render_rgba(world, WIDTH, HEIGHT, LAYER_WORLD);
    if (len === WIDTH * HEIGHT * 4) {{
      const ptr = ex.aetheria_rgba_ptr();
      img.data.set(new Uint8Array(ex.memory.buffer, ptr, len));
      ctx.putImageData(img, 0, 0);
    }}
    requestAnimationFrame(frame);
  }}

  requestAnimationFrame(frame);
}}

boot().catch((err) => console.error("[aetheria-runtime]", err));
"#
    )
}

fn build_release_web_html(_wasm_file: Option<&str>, dev_chrome: bool) -> String {
    let mode_label = if dev_chrome { "dev" } else { "release" };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Aetheria Player ({mode_label})</title>
<style>
  html, body {{ margin:0; padding:0; width:100%; height:100%; background:#05080f; overflow:hidden; display:flex; align-items:center; justify-content:center; }}
  canvas {{ image-rendering: pixelated; max-width:100vw; max-height:100vh; }}
</style>
</head>
<body>
<canvas id="aetheria-canvas" width="640" height="360"></canvas>
<script type="module" src="./runtime.js"></script>
</body>
</html>
"#
    )
}
