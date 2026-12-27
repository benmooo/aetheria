#!/usr/bin/env node
// Boot-smoke a packaged Aetheria web bundle in Node.js: verifies `assets.apkg`,
// instantiates the packaged `aetheria_player.wasm`, and advances 60 deterministic ticks.

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnSync } from "node:child_process";

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = dirname(SCRIPT_DIR);
const TICKS = 60;
const LEVEL_ID = "floor_01_hub";
const SEED_LO = 0xae74e21a;
const SEED_HI = 1;
const CHECKPOINT_EVERY = 120;
const LAYER_WORLD = 0x07;
const APKG_MAGIC = "APKG";

function usage() {
  console.log(
    [
      "Usage: node scripts/verify_web_bundle_boot.mjs [options]",
      "",
      "Options:",
      "  --bundle <dir>   Use an existing packaged web bundle directory",
      "  --wasm <path>    Explicit input wasm when building a fresh bundle",
      "  --help           Show this help",
      "",
      "Environment: AETHERIA_PLAYER_WASM overrides the default wasm input path.",
    ].join("\n"),
  );
}

function parseArgs(argv) {
  const out = { bundle: null, wasm: null, help: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") {
      out.help = true;
    } else if (arg === "--bundle" && i + 1 < argv.length) {
      out.bundle = resolve(process.cwd(), argv[++i]);
    } else if (arg.startsWith("--bundle=")) {
      out.bundle = resolve(process.cwd(), arg.slice("--bundle=".length));
    } else if (arg === "--wasm" && i + 1 < argv.length) {
      out.wasm = resolve(process.cwd(), argv[++i]);
    } else if (arg.startsWith("--wasm=")) {
      out.wasm = resolve(process.cwd(), arg.slice("--wasm=".length));
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return out;
}

function assert(cond, msg) {
  if (!cond) {
    throw new Error(`ASSERTION FAILED: ${msg}`);
  }
}

function rel(path) {
  const prefix = `${REPO_ROOT}/`;
  return path.startsWith(prefix) ? path.slice(prefix.length) : path;
}

function runChecked(cmd, args, label) {
  const res = spawnSync(cmd, args, {
    cwd: REPO_ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    maxBuffer: 64 * 1024 * 1024,
  });
  if (res.error) {
    throw new Error(`${label} failed to spawn: ${res.error.message}`);
  }
  if (res.status !== 0) {
    const detail = (res.stderr || res.stdout || "").trim();
    throw new Error(
      `${label} exited with status ${res.status}${detail ? `\n${detail}` : ""}`,
    );
  }
  return res;
}

function locateWasm(explicitWasm) {
  const candidates = [];
  if (explicitWasm) candidates.push(explicitWasm);
  if (process.env.AETHERIA_PLAYER_WASM) {
    candidates.push(resolve(REPO_ROOT, process.env.AETHERIA_PLAYER_WASM));
  }
  candidates.push(
    join(
      REPO_ROOT,
      "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
    ),
    join(
      REPO_ROOT,
      "target/wasm32-unknown-unknown/release/aetheria_player.wasm",
    ),
  );
  for (const candidate of candidates) {
    if (existsSync(candidate) && statSync(candidate).isFile()) {
      return candidate;
    }
  }
  if (explicitWasm) {
    throw new Error(`--wasm not found: ${explicitWasm}`);
  }
  console.log("WASM not found; building aetheria-wasm (offline)...");
  runChecked(
    "cargo",
    [
      "build",
      "--offline",
      "--target",
      "wasm32-unknown-unknown",
      "--release",
      "-p",
      "aetheria-wasm",
    ],
    "cargo build aetheria-wasm",
  );
  const built = join(
    REPO_ROOT,
    "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
  );
  if (!existsSync(built)) {
    throw new Error(`expected built wasm at ${built}`);
  }
  return built;
}

function locatePackagerBinary() {
  const candidates = [
    join(REPO_ROOT, "target/debug/aetheria"),
    join(REPO_ROOT, "target/release/aetheria"),
  ];
  for (const candidate of candidates) {
    if (existsSync(candidate) && statSync(candidate).isFile()) {
      return candidate;
    }
  }
  return null;
}

function buildBundle(wasmPath, bundleDir) {
  const bin = locatePackagerBinary();
  const buildArgs = [
    "--json",
    "--quiet",
    "build",
    "--target",
    "web",
    "--profile",
    "release",
    "--out",
    bundleDir,
    "--wasm",
    wasmPath,
  ];
  if (bin) {
    console.log(`Packaging with ${rel(bin)} (offline)...`);
    runChecked(bin, buildArgs, "aetheria build");
  } else {
    console.log("Packager binary not found; running cargo run --offline...");
    runChecked(
      "cargo",
      ["run", "--offline", "--quiet", "--bin", "aetheria", "--", ...buildArgs],
      "cargo run aetheria build",
    );
  }
}

function verifyBundleFiles(bundleDir) {
  const required = [
    "index.html",
    "runtime.js",
    "release_manifest.json",
    "aetheria_player.wasm",
    "assets.apkg",
  ];
  for (const name of required) {
    const file = join(bundleDir, name);
    assert(existsSync(file), `missing bundle file: ${name}`);
    assert(statSync(file).size > 0, `empty bundle file: ${name}`);
  }

  const manifest = JSON.parse(
    readFileSync(join(bundleDir, "release_manifest.json"), "utf8"),
  );
  assert(manifest && typeof manifest === "object", "manifest must be an object");
  assert(manifest.target === "web", `manifest.target expected web, got ${manifest.target}`);
  assert(
    manifest.profile === "release",
    `manifest.profile expected release, got ${manifest.profile}`,
  );
  assert(
    manifest.asset_hashes && typeof manifest.asset_hashes === "object",
    "manifest.asset_hashes missing",
  );
  const apkgHash = manifest.asset_hashes["assets.apkg"];
  assert(
    typeof apkgHash === "string" && /^[0-9a-f]{64}$/.test(apkgHash),
    "manifest.asset_hashes[assets.apkg] must be 64-char lowercase hex",
  );
  assert(
    typeof manifest.asset_hashes["game.toml"] === "string",
    "manifest.asset_hashes[game.toml] missing",
  );

  const apkg = readFileSync(join(bundleDir, "assets.apkg"));
  assert(apkg.length >= 48, `assets.apkg too small: ${apkg.length} bytes`);
  assert(
    apkg.subarray(0, 4).toString("ascii") === APKG_MAGIC,
    "assets.apkg must start with APKG magic",
  );
  const version = apkg.readUInt16LE(4);
  const flags = apkg.readUInt16LE(6);
  assert(version === 1, `unsupported assets.apkg version ${version}`);
  assert(flags === 0, `unsupported assets.apkg flags ${flags}`);
  const blobCount = apkg.readUInt32LE(8);
  const entryCount = apkg.readUInt32LE(12);
  assert(blobCount >= 1, "assets.apkg must contain at least one blob");
  assert(entryCount >= 1, "assets.apkg must contain at least one entry");
  return { manifest, apkg };
}

async function bootSmoke(bundleDir) {
  const { manifest, apkg } = verifyBundleFiles(bundleDir);
  const wasmFile = join(bundleDir, "aetheria_player.wasm");
  const wasmBytes = readFileSync(wasmFile);
  assert(
    wasmBytes.length >= 8 &&
      wasmBytes[0] === 0x00 &&
      wasmBytes[1] === 0x61 &&
      wasmBytes[2] === 0x73 &&
      wasmBytes[3] === 0x6d,
    "aetheria_player.wasm is not a wasm binary",
  );

  const { instance } = await WebAssembly.instantiate(wasmBytes, {});
  const ex = instance.exports;
  const requiredExports = [
    "memory",
    "aetheria_alloc",
    "aetheria_dealloc",
    "aetheria_create_world",
    "aetheria_destroy_world",
    "aetheria_step",
    "aetheria_result_ptr",
    "aetheria_render_rgba",
    "aetheria_rgba_ptr",
  ];
  for (const name of requiredExports) {
    assert(ex[name] !== undefined, `missing wasm export: ${name}`);
  }
  assert(ex.memory instanceof WebAssembly.Memory, "wasm memory export invalid");

  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const levelBytes = encoder.encode(LEVEL_ID);
  const levelPtr = ex.aetheria_alloc(levelBytes.length);
  assert(levelPtr > 0 || levelBytes.length === 0, "aetheria_alloc returned null");
  new Uint8Array(ex.memory.buffer, levelPtr, levelBytes.length).set(levelBytes);
  const handle = ex.aetheria_create_world(
    levelPtr,
    levelBytes.length,
    SEED_LO,
    SEED_HI,
    CHECKPOINT_EVERY,
  );
  ex.aetheria_dealloc(levelPtr, levelBytes.length);
  assert(handle >= 1, `aetheria_create_world failed (handle=${handle})`);

  const readResult = (len) => {
    assert(len > 0, "empty result buffer length");
    const ptr = ex.aetheria_result_ptr();
    const view = new Uint8Array(ex.memory.buffer, ptr, len);
    const parsed = JSON.parse(decoder.decode(view));
    assert(!parsed.error, `wasm returned error: ${parsed.error}`);
    return parsed;
  };

  const inputs = [
    { mx: 1, my: 0, ax: 32767, ay: 0, btn: 1 },
    { mx: 0, my: 1, ax: 0, ay: 32767, btn: 4 },
    { mx: -1, my: 0, ax: -32767, ay: 0, btn: 0 },
    { mx: 0, my: -1, ax: 0, ay: -32767, btn: 5 },
  ];
  const seenHashes = new Set();
  let finalHash = null;

  try {
    for (let i = 0; i < TICKS; i++) {
      const inp = inputs[i % inputs.length];
      const len = ex.aetheria_step(
        handle,
        inp.mx,
        inp.my,
        inp.ax,
        inp.ay,
        inp.btn,
        1,
      );
      const result = readResult(len);
      assert(
        result.tick === i + 1,
        `tick mismatch at step ${i + 1}: got ${result.tick}`,
      );
      assert(
        typeof result.hash === "string" && /^[0-9a-f]{64}$/.test(result.hash),
        `invalid hash at tick ${result.tick}: ${result.hash}`,
      );
      seenHashes.add(result.hash);
      finalHash = result.hash;
    }
    assert(finalHash !== null, "no final hash recorded");
    assert(
      seenHashes.size > 1,
      "state hash never changed across 60 ticks of non-zero input",
    );

    const width = 64;
    const height = 36;
    const rgbaLen = ex.aetheria_render_rgba(handle, width, height, LAYER_WORLD);
    assert(
      rgbaLen === width * height * 4,
      `render_rgba returned ${rgbaLen}, expected ${width * height * 4}`,
    );
    const rgbaPtr = ex.aetheria_rgba_ptr();
    const pixels = new Uint8Array(ex.memory.buffer, rgbaPtr, rgbaLen);
    assert(pixels.byteLength === rgbaLen, "render buffer length mismatch");
    let nonZero = 0;
    for (let i = 0; i < pixels.length; i += 257) {
      if (pixels[i] !== 0) nonZero += 1;
    }
    assert(nonZero > 0, "rendered RGBA frame is entirely zero");

    return {
      wasmBytes: wasmBytes.length,
      apkgBytes: apkg.length,
      entries: apkg.readUInt32LE(12),
      finalTick: TICKS,
      finalHash,
      distinctHashes: seenHashes.size,
      manifestSpecHash: manifest.spec_hash,
    };
  } finally {
    ex.aetheria_destroy_world(handle);
  }
}

async function main(argv = process.argv.slice(2)) {
  const opts = parseArgs(argv);
  if (opts.help) {
    usage();
    return;
  }

  let bundleDir = opts.bundle;
  let tempRoot = null;
  try {
    if (!bundleDir) {
      assert(
        !opts.wasm || existsSync(opts.wasm),
        `--wasm not found: ${opts.wasm}`,
      );
      const wasmPath = locateWasm(opts.wasm);
      tempRoot = mkdtempSync(join(tmpdir(), "aetheria_boot_smoke_"));
      bundleDir = join(tempRoot, "bundle");
      buildBundle(wasmPath, bundleDir);
    } else {
      assert(existsSync(bundleDir), `bundle directory not found: ${bundleDir}`);
      assert(statSync(bundleDir).isDirectory(), `bundle path is not a directory: ${bundleDir}`);
    }

    const result = await bootSmoke(bundleDir);
    console.log(
      [
        "Web bundle boot smoke PASSED",
        `  bundle: ${bundleDir}`,
        `  wasm: ${result.wasmBytes} bytes`,
        `  assets.apkg: ${result.apkgBytes} bytes (${result.entries} entries)`,
        `  ticks: ${result.finalTick} (${result.distinctHashes} distinct hashes)`,
        `  render: 64x36 RGBA OK`,
        `  final hash: ${result.finalHash}`,
      ].join("\n"),
    );
  } finally {
    if (tempRoot) {
      rmSync(tempRoot, { recursive: true, force: true });
    }
  }
}

main().catch((err) => {
  console.error(`Web bundle boot smoke FAILED: ${err.message}`);
  process.exit(1);
});
