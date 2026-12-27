//! Generated `runtime.js` template for standalone web release bundles.

/// Renders the standalone release `runtime.js`, wiring the WASM `.apkg` loader export.
pub(super) fn build_release_web_runtime_js(
    wasm_file: Option<&str>,
    apkg_loader_export: &str,
) -> String {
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
  if (apkgFlags !== 0) {{
    throw new Error(`Invalid assets.apkg: unsupported flags ${{apkgFlags}}`);
  }}
  const wasmResp = await fetch("./{wasm_name}");
  if (!wasmResp.ok) {{
    throw new Error(`Failed loading {wasm_name}: ${{wasmResp.status}}`);
  }}
  const {{ instance }} = await WebAssembly.instantiate(await wasmResp.arrayBuffer(), {{}});
  const ex = instance.exports;
  const apkgPtr = ex.aetheria_alloc(apkgBytes.length);
  if (apkgPtr === 0 && apkgBytes.length > 0) {{
    throw new Error("aetheria_alloc returned null for assets.apkg");
  }}
  if (apkgBytes.length > 0) {{
    new Uint8Array(ex.memory.buffer, apkgPtr, apkgBytes.length).set(apkgBytes);
  }}
  const apkgLen = ex.{apkg_loader_export}(apkgPtr, apkgBytes.length);
  ex.aetheria_dealloc(apkgPtr, apkgBytes.length);
  if (!apkgLen) {{
    throw new Error("{apkg_loader_export} returned empty result");
  }}
  const apkgJson = JSON.parse(
    new TextDecoder().decode(new Uint8Array(ex.memory.buffer, ex.aetheria_result_ptr(), apkgLen))
  );
  if (!apkgJson.ok) {{
    throw new Error(`{apkg_loader_export} failed: ${{apkgJson.error || "unknown"}}`);
  }}
  if (
    typeof apkgJson.pack_hash !== "string" ||
    !/^[0-9a-f]{{64}}$/.test(apkgJson.pack_hash)
  ) {{
    throw new Error("Invalid assets.apkg: WASM loader returned malformed pack_hash");
  }}
  if (
    apkgJson.bytes !== apkgBytes.length ||
    apkgJson.entries !== apkgEntries ||
    apkgJson.blobs !== apkgBlobs
  ) {{
    throw new Error("Invalid assets.apkg: WASM loader metadata mismatch");
  }}
  manifest.apkg = {{
    bytes: apkgBytes.length,
    version: apkgVersion,
    flags: apkgFlags,
    blobs: apkgBlobs,
    entries: apkgEntries,
    wasm_verified: true,
    pack_hash: apkgJson.pack_hash,
  }};
  window.__AETHERIA_RELEASE__ = manifest;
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
