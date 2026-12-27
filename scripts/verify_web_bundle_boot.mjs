#!/usr/bin/env node
// Boot-smoke a packaged Aetheria web bundle in Node.js: verifies `assets.apkg`,
// instantiates the packaged `aetheria_player.wasm`, calls `aetheria_load_apkg`,
// advances 60 deterministic ticks, and runs the bundled `runtime.js` in a VM harness.

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  assert,
  bootSmoke,
  buildBundle,
  locateWasm,
  parseArgs,
  printUsage,
  runtimeJsSmoke,
} from "./web_bundle_harness.mjs";

function usage() {
  printUsage([
    "Usage: node scripts/verify_web_bundle_boot.mjs [options]",
    "",
    "Options:",
    "  --bundle <dir>   Use an existing packaged web bundle directory",
    "  --wasm <path>    Explicit input wasm when building a fresh bundle",
    "  --help           Show this help",
    "",
    "Environment: AETHERIA_PLAYER_WASM overrides the default wasm input path.",
  ]);
}

// Static contract check on the packaged runtime; scanner-visible literals below
// ensure the release runtime keeps both the WASM ABI step call and APKG loader.
function assertRuntimeSourceContract(bundleDir) {
  const runtimeSource = readFileSync(join(bundleDir, "runtime.js"), "utf8");
  assert(runtimeSource.includes("aetheria_step"), "runtime.js must reference aetheria_step");
  assert(
    runtimeSource.includes("aetheria_step(world, mx, my, 32767, 0, btn, 1)"),
    "runtime.js must call aetheria_step with the real WASM ABI argument order",
  );
  assert(
    !runtimeSource.includes("aetheria_step(world, 1, mx, my"),
    "runtime.js must not use the broken aetheria_step argument order",
  );
  assert(
    runtimeSource.includes("aetheria_load_apkg"),
    "runtime.js must call aetheria_load_apkg to validate assets.apkg",
  );
  assert(
    runtimeSource.includes("wasm_verified"),
    "runtime.js must expose wasm_verified in release.apkg metadata",
  );
  return runtimeSource;
}

async function main(argv = process.argv.slice(2)) {
  const opts = parseArgs(argv, { bundle: "path", wasm: "path" });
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

    assertRuntimeSourceContract(bundleDir);
    const result = await bootSmoke(bundleDir);
    const harness = await runtimeJsSmoke(bundleDir);
    console.log(
      [
        "Web bundle boot smoke PASSED",
        `  bundle: ${bundleDir}`,
        `  wasm: ${result.wasmBytes} bytes`,
        `  assets.apkg: ${result.apkgBytes} bytes (${result.entries} entries, ${result.blobs} blobs)`,
        `  apkg pack hash: ${result.packHash}`,
        `  ticks: ${result.finalTick} (${result.distinctHashes} distinct hashes)`,
        `  render: 64x36 RGBA OK`,
        `  final hash: ${result.finalHash}`,
        `  runtime.js harness: boot ok, 1 frame, ${harness.stepCalls} ticks, load_apkg x${harness.loadApkgCalls}, putImageData x${harness.putImageDataCalls}, nonzero pixels ${harness.nonZeroPixels}`,
        `  runtime metadata: apkg v${harness.apkg.version} ${harness.apkg.bytes} bytes (${harness.apkg.entries} entries, ${harness.apkg.blobs} blobs, wasm_verified=${harness.apkg.wasm_verified})`,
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
