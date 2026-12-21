//! Standalone browser-runnable playable slice exporter (`aetheria slice export`).

use std::path::{Path, PathBuf};

use aetheria_protocol::{CapabilitySet, JsonRpcRequest, ProtocolError, SessionManager};
use serde_json::{Value, json};

/// Default release path for the zero-glue `aetheria_wasm.wasm` slice binary.
pub const DEFAULT_WASM_PATH: &str = "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm";

/// Arguments for [`export_slice_bundle`].
#[derive(Clone, Debug)]
pub struct SliceExportArgs {
    /// Destination directory for the standalone bundle.
    pub output_dir: PathBuf,
    /// Project directory or `"embedded://blueprint"`.
    pub project: String,
    /// Optional level override (defaults to `"floor_01_hub"`).
    pub level_id: Option<String>,
    /// Optional deterministic seed override.
    pub seed: Option<u64>,
    /// Optional explicit path to `aetheria_wasm.wasm`.
    pub wasm_path: Option<PathBuf>,
}

/// Summary returned after writing a standalone playable slice bundle.
#[derive(Clone, Debug)]
pub struct SliceExportBundleReport {
    /// Destination directory path.
    pub output_dir: PathBuf,
    /// Generated `manifest.json` object.
    pub manifest: Value,
}

/// Exports a self-contained playable slice bundle (`index.html`, `manifest.json`,
/// `replay.json`, and optional `aetheria_wasm.wasm`) to `args.output_dir`.
pub fn export_slice_bundle(
    sessions: &mut SessionManager,
    caps: &CapabilitySet,
    args: &SliceExportArgs,
) -> Result<SliceExportBundleReport, ProtocolError> {
    let mut load_params = json!({
        "project_path": args.project,
    });
    if let Some(obj) = load_params.as_object_mut() {
        if let Some(ref level) = args.level_id {
            obj.insert("level_id".to_string(), Value::String(level.clone()));
        }
        if let Some(seed) = args.seed {
            obj.insert("seed".to_string(), Value::from(seed));
        }
    }

    let load_resp = sessions.dispatch(
        &JsonRpcRequest::new(json!(1), "world.load", load_params),
        caps,
    );
    if let Some(err) = load_resp.error {
        return Err(err.data);
    }
    let loaded = load_resp.result.unwrap_or(Value::Null);
    let world_id = loaded
        .get("world_id")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProtocolError::new(
                aetheria_protocol::ErrorCode::ErrInternal,
                "missing world_id",
            )
        })?
        .to_string();

    let export_resp = sessions.dispatch(
        &JsonRpcRequest::new(json!(2), "slice.export", json!({ "world_id": world_id })),
        caps,
    );
    if let Some(err) = export_resp.error {
        return Err(err.data);
    }
    let export_val = export_resp.result.unwrap_or(Value::Null);
    let mut manifest = export_val
        .get("manifest")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let replay_val = export_val
        .get("replay")
        .cloned()
        .unwrap_or_else(|| json!({}));

    std::fs::create_dir_all(&args.output_dir).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!(
                "failed creating output dir `{}`: {err}",
                args.output_dir.display()
            ),
        )
    })?;

    // Copy optional WASM slice binary if present.
    let candidate_wasm = args
        .wasm_path
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_WASM_PATH));
    let (wasm_included, wasm_blake3) = copy_wasm_if_present(&candidate_wasm, &args.output_dir)?;

    let mut files = vec![
        "index.html".to_string(),
        "manifest.json".to_string(),
        "replay.json".to_string(),
    ];
    if wasm_included {
        files.push("aetheria_wasm.wasm".to_string());
    }

    if let Some(obj) = manifest.as_object_mut() {
        obj.insert(
            "target".to_string(),
            Value::String("wasm32-unknown-unknown".to_string()),
        );
        obj.insert("wasm_included".to_string(), Value::Bool(wasm_included));
        obj.insert(
            "wasm_blake3".to_string(),
            wasm_blake3.map_or(Value::Null, Value::String),
        );
        obj.insert("files".to_string(), json!(files));
        obj.insert(
            "viewer_url".to_string(),
            Value::String("index.html".to_string()),
        );
    }

    let html = build_standalone_html(&manifest);
    std::fs::write(args.output_dir.join("index.html"), html).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!("failed writing index.html: {err}"),
        )
    })?;

    let replay_json = serde_json::to_string_pretty(&replay_val).map_err(|err| {
        ProtocolError::new(aetheria_protocol::ErrorCode::ErrInternal, err.to_string())
    })?;
    std::fs::write(args.output_dir.join("replay.json"), replay_json).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!("failed writing replay.json: {err}"),
        )
    })?;

    let manifest_json = serde_json::to_string_pretty(&manifest).map_err(|err| {
        ProtocolError::new(aetheria_protocol::ErrorCode::ErrInternal, err.to_string())
    })?;
    std::fs::write(args.output_dir.join("manifest.json"), manifest_json).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!("failed writing manifest.json: {err}"),
        )
    })?;

    Ok(SliceExportBundleReport {
        output_dir: args.output_dir.clone(),
        manifest,
    })
}

fn copy_wasm_if_present(
    src: &Path,
    dest_dir: &Path,
) -> Result<(bool, Option<String>), ProtocolError> {
    if !src.exists() {
        return Ok((false, None));
    }
    let bytes = std::fs::read(src).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!("failed reading wasm `{}`: {err}", src.display()),
        )
    })?;
    let digest = blake3::hash(&bytes).to_hex().to_string();
    std::fs::write(dest_dir.join("aetheria_wasm.wasm"), &bytes).map_err(|err| {
        ProtocolError::new(
            aetheria_protocol::ErrorCode::ErrInternal,
            format!("failed writing aetheria_wasm.wasm: {err}"),
        )
    })?;
    Ok((true, Some(digest)))
}

fn build_standalone_html(manifest: &Value) -> String {
    let level_id = manifest
        .get("level_id")
        .and_then(Value::as_str)
        .unwrap_or("floor_01_hub");
    let seed = manifest
        .get("seed")
        .and_then(Value::as_u64)
        .unwrap_or(0xAE74_E21A_0000_0001);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Aetheria Playable Slice — {level_id}</title>
<style>
  :root {{ color-scheme: dark; --bg:#090d14; --panel:#111827; --border:#1f2937; --fg:#e5e7eb; --muted:#94a3b8; --accent:#38bdf8; --ok:#22c55e; --warn:#f59e0b; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; background:var(--bg); color:var(--fg); display:flex; flex-direction:column; min-height:100vh; }}
  header {{ display:flex; flex-wrap:wrap; gap:12px; align-items:center; justify-content:space-between; padding:10px 16px; background:var(--panel); border-bottom:1px solid var(--border); font-size:12px; }}
  .hud {{ display:flex; flex-wrap:wrap; gap:12px; align-items:center; }}
  .badge {{ padding:3px 8px; border:1px solid var(--border); border-radius:4px; background:#0b1220; }}
  button {{ background:#172235; color:var(--fg); border:1px solid var(--border); border-radius:4px; padding:4px 10px; font:inherit; cursor:pointer; }}
  button:hover {{ border-color:var(--accent); }}
  main {{ flex:1; display:flex; flex-direction:column; align-items:center; justify-content:center; padding:16px; gap:12px; }}
  canvas {{ image-rendering: pixelated; border:1px solid var(--border); background:#05080f; max-width:96vw; width:640px; height:480px; }}
  .controls {{ display:flex; flex-wrap:wrap; gap:8px; align-items:center; font-size:12px; color:var(--muted); }}
  input[type=range] {{ width:260px; accent-color:var(--accent); }}
  .status {{ font-size:12px; color:var(--muted); }}
</style>
</head>
<body>
<header>
  <div class="hud">
    <strong>AETHERIA SLICE</strong>
    <span class="badge">Level: {level_id}</span>
    <span class="badge">Tick: <span id="tick">0</span></span>
    <span class="badge">Hash: <span id="hash">—</span></span>
    <span class="badge">FPS: <span id="fps">0</span></span>
  </div>
  <div class="hud">
    <button id="playBtn">Pause</button>
    <button id="stepBtn">+1</button>
    <button id="resetBtn">Reset</button>
    <button id="replayBtn">Export .replay.json</button>
  </div>
</header>
<main>
  <canvas id="view" width="320" height="240"></canvas>
  <div class="controls">
    <label>Timeline <input id="scrub" type="range" min="0" max="0" value="0" /></label>
    <label><input type="checkbox" data-bit="1" checked /> Tiles</label>
    <label><input type="checkbox" data-bit="2" checked /> Sprites</label>
    <label><input type="checkbox" data-bit="4" checked /> Hitboxes</label>
    <label><input type="checkbox" data-bit="8" checked /> Hurtboxes</label>
    <label><input type="checkbox" data-bit="16" checked /> Vel</label>
    <label><input type="checkbox" data-bit="32" /> Nav</label>
    <label><input type="checkbox" data-bit="64" checked /> IDs</label>
    <label><input type="checkbox" data-bit="128" checked /> Viol</label>
  </div>
  <div class="status" id="status">WASD/Arrows move · Mouse aim · Click primary · Right-click secondary · Space dash · E interact · Q potion</div>
</main>
<script type="module">
const LEVEL_ID = {level_json};
const SEED_LO = {seed_lo};
const SEED_HI = {seed_hi};
const canvas = document.getElementById("view");
const ctx = canvas.getContext("2d");
const tickEl = document.getElementById("tick");
const hashEl = document.getElementById("hash");
const fpsEl = document.getElementById("fps");
const statusEl = document.getElementById("status");
const scrub = document.getElementById("scrub");
const playBtn = document.getElementById("playBtn");
const keys = new Set();
let mouseAim = [32767, 0];
let mouseButtons = 0;
let playing = true;
let layerMask = 0b11011111;
let maxTick = 0;
let wasm = null;
let handle = 0;
const dec = new TextDecoder();
const enc = new TextEncoder();

function readStr(ptr, len) {{
  return dec.decode(new Uint8Array(wasm.memory.buffer, ptr, len));
}}
function writeStr(str) {{
  const bytes = enc.encode(str);
  const ptr = wasm.aetheria_alloc(bytes.length);
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  return [ptr, bytes.length];
}}
function createWorld() {{
  if (handle) wasm.aetheria_destroy_world(handle);
  const [lp, ll] = writeStr(LEVEL_ID);
  handle = wasm.aetheria_create_world(lp, ll, SEED_LO, SEED_HI, 60);
  wasm.aetheria_dealloc(lp, ll);
  maxTick = 0;
  scrub.max = "0";
  scrub.value = "0";
}}
function currentInput() {{
  let mx = 0, my = 0, buttons = mouseButtons;
  if (keys.has("KeyA") || keys.has("ArrowLeft")) mx -= 1;
  if (keys.has("KeyD") || keys.has("ArrowRight")) mx += 1;
  if (keys.has("KeyW") || keys.has("ArrowUp")) my -= 1;
  if (keys.has("KeyS") || keys.has("ArrowDown")) my += 1;
  if (keys.has("Space")) buttons |= 4;
  if (keys.has("KeyE")) buttons |= 8;
  if (keys.has("KeyQ")) buttons |= 16;
  return [mx, my, mouseAim[0], mouseAim[1], buttons];
}}
function render() {{
  const byteLen = wasm.aetheria_render_rgba(handle, canvas.width, canvas.height, layerMask);
  if (byteLen === canvas.width * canvas.height * 4) {{
    const ptr = wasm.aetheria_rgba_ptr();
    const pixels = new Uint8ClampedArray(wasm.memory.buffer, ptr, byteLen);
    ctx.putImageData(new ImageData(pixels.slice(), canvas.width, canvas.height), 0, 0);
  }}
}}
function step(n) {{
  const [mx, my, ax, ay, btn] = currentInput();
  const len = wasm.aetheria_step(handle, mx, my, ax, ay, btn, n);
  const info = JSON.parse(readStr(wasm.aetheria_result_ptr(), len));
  tickEl.textContent = String(info.tick);
  hashEl.textContent = (info.hash || "").slice(0, 12);
  if (info.tick > maxTick) {{ maxTick = info.tick; scrub.max = String(maxTick); }}
  scrub.value = String(info.tick);
  render();
}}

window.addEventListener("keydown", e => keys.add(e.code));
window.addEventListener("keyup", e => keys.delete(e.code));
canvas.addEventListener("mousemove", e => {{
  const r = canvas.getBoundingClientRect();
  const dx = e.clientX - (r.left + r.width / 2);
  const dy = e.clientY - (r.top + r.height / 2);
  const mag = Math.hypot(dx, dy) || 1;
  mouseAim = [Math.round((dx / mag) * 32767), Math.round((dy / mag) * 32767)];
}});
canvas.addEventListener("mousedown", e => {{ mouseButtons |= e.button === 2 ? 2 : 1; }});
canvas.addEventListener("mouseup", e => {{ mouseButtons &= ~(e.button === 2 ? 2 : 1); }});
canvas.addEventListener("contextmenu", e => e.preventDefault());
document.querySelectorAll("input[data-bit]").forEach(cb => {{
  cb.addEventListener("change", () => {{
    const bit = Number(cb.dataset.bit);
    layerMask = cb.checked ? (layerMask | bit) : (layerMask & ~bit);
    if (wasm && handle) render();
  }});
}});
playBtn.addEventListener("click", () => {{ playing = !playing; playBtn.textContent = playing ? "Pause" : "Play"; }});
document.getElementById("stepBtn").addEventListener("click", () => {{ playing = false; playBtn.textContent = "Play"; step(1); }});
document.getElementById("resetBtn").addEventListener("click", () => {{ createWorld(); render(); }});
scrub.addEventListener("input", () => {{
  if (!wasm || !handle) return;
  const target = Number(scrub.value);
  const len = wasm.aetheria_rewind(handle, target);
  const info = JSON.parse(readStr(wasm.aetheria_result_ptr(), len));
  tickEl.textContent = String(info.tick);
  hashEl.textContent = (info.hash || "").slice(0, 12);
  render();
}});
document.getElementById("replayBtn").addEventListener("click", () => {{
  if (!wasm || !handle) return;
  const len = wasm.aetheria_export_replay(handle);
  const text = readStr(wasm.aetheria_result_ptr(), len);
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([text], {{ type: "application/json" }}));
  a.download = `${{LEVEL_ID}}.replay.json`;
  a.click();
}});

try {{
  const res = await fetch("./aetheria_wasm.wasm");
  if (!res.ok) throw new Error(`HTTP ${{res.status}}`);
  const mod = await WebAssembly.instantiate(await res.arrayBuffer(), {{}});
  wasm = mod.instance.exports;
  createWorld();
  render();
  let last = performance.now(), frames = 0, fpsAt = last;
  function loop(now) {{
    if (playing && now - last >= 16) {{ last = now; step(1); frames++; }}
    if (now - fpsAt >= 500) {{ fpsEl.textContent = String(Math.round((frames * 1000) / (now - fpsAt))); frames = 0; fpsAt = now; }}
    requestAnimationFrame(loop);
  }}
  requestAnimationFrame(loop);
}} catch (err) {{
  statusEl.textContent = `WASM slice unavailable (${{err.message}}). Place aetheria_wasm.wasm alongside index.html and serve over HTTP.`;
}}
</script>
</body>
</html>
"#,
        level_id = level_id,
        level_json = serde_json::to_string(level_id).unwrap_or_else(|_| "\"floor_01_hub\"".into()),
        seed_lo = (seed & 0xffff_ffff) as u32,
        seed_hi = ((seed >> 32) & 0xffff_ffff) as u32,
    )
}
