import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import zlib from "node:zlib";

export const MAX_WASM_GZIP_BYTES = 2 * 1024 * 1024;
// Tightened from the Rubric v4 < 70% gate to <= 68% headroom in Rubric v5.
export const MAX_WASM_GZIP_BUDGET_RATIO = 0.68;
export const MAX_WASM_GZIP_BUDGET_PCT = MAX_WASM_GZIP_BUDGET_RATIO * 100;
export const MAX_WASM_GZIP_TARGET_BYTES = Math.floor(
  MAX_WASM_GZIP_BYTES * MAX_WASM_GZIP_BUDGET_RATIO,
);
export const MIN_TICKS_PER_SEC = 1_000;

function parseArgs(argv) {
  let outPath = null;
  let assertSpeed = false;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--out" && i + 1 < argv.length) {
      outPath = resolve(process.cwd(), argv[i + 1]);
      i += 1;
    } else if (argv[i] === "--assert-speed" || argv[i] === "--bench-speed") {
      assertSpeed = true;
    }
  }
  return { outPath, assertSpeed };
}

const WASM_PATH = resolve(
  process.cwd(),
  "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
);
const CANONICAL_PATH = resolve(
  process.cwd(),
  "scripts/canonical_determinism_hashes.json",
);

const canonical = JSON.parse(readFileSync(CANONICAL_PATH, "utf8"));
const EXPECTED_CHECKPOINTS = canonical.checkpoints;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function assert(cond, msg) {
  if (!cond) {
    throw new Error(`ASSERTION FAILED: ${msg}`);
  }
}

export async function main(argv = process.argv.slice(2)) {
  const { outPath, assertSpeed } = parseArgs(argv);
  const wasmBytes = readFileSync(WASM_PATH);
  const gzipBytes = zlib.gzipSync(wasmBytes, { level: 9 }).byteLength;
  const pctBudget = ((gzipBytes / MAX_WASM_GZIP_BYTES) * 100).toFixed(1);
  console.log(
    `Loaded ${WASM_PATH} (${wasmBytes.byteLength} raw bytes, ${gzipBytes} gzip bytes / ${MAX_WASM_GZIP_BYTES} budget [${pctBudget}%])`,
  );
  assert(
    gzipBytes <= MAX_WASM_GZIP_BYTES,
    `WASM gzip size ${gzipBytes} bytes exceeds MAX_WASM_GZIP_BYTES (${MAX_WASM_GZIP_BYTES} bytes)`,
  );
  assert(
    gzipBytes < MAX_WASM_GZIP_TARGET_BYTES,
    `WASM gzip size ${gzipBytes} bytes (${pctBudget}%) must be strictly below ${MAX_WASM_GZIP_BUDGET_PCT}% (${MAX_WASM_GZIP_TARGET_BYTES} bytes)`,
  );

  const { instance } = await WebAssembly.instantiate(wasmBytes, {});
  const ex = instance.exports;

  const readResultJson = (len) => {
    const ptr = ex.aetheria_result_ptr();
    const view = new Uint8Array(ex.memory.buffer, ptr, len);
    return JSON.parse(decoder.decode(view));
  };

  const withUtf8 = (str, fn) => {
    const bytes = encoder.encode(str);
    const ptr = ex.aetheria_alloc(bytes.length);
    new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
    try {
      return fn(ptr, bytes.length);
    } finally {
      ex.aetheria_dealloc(ptr, bytes.length);
    }
  };

  // 1. Canonical 10,000-tick cross-platform determinism proof.
  const t0 = performance.now();
  const benchLen = ex.aetheria_run_benchmark(canonical.ticks);
  const bench = readResultJson(benchLen);
  const elapsedMs = performance.now() - t0;
  const ticksPerSec = elapsedMs > 0 ? bench.ticks / (elapsedMs / 1000) : 0;

  assert(
    bench.ticks === canonical.ticks,
    `expected ticks=${canonical.ticks}, got ${bench.ticks}`,
  );
  assert(
    bench.violations_count === 0,
    `expected 0 violations, got ${bench.violations_count}`,
  );
  assert(
    bench.checkpoints.length === EXPECTED_CHECKPOINTS.length,
    `expected ${EXPECTED_CHECKPOINTS.length} checkpoints, got ${bench.checkpoints.length}`,
  );

  for (let i = 0; i < EXPECTED_CHECKPOINTS.length; i++) {
    const exp = EXPECTED_CHECKPOINTS[i];
    const got = bench.checkpoints[i];
    assert(
      got.tick === exp.tick && got.hash === exp.hash,
      `ERR_HASH_MISMATCH at checkpoint[${i}]: expected (${exp.tick}, ${exp.hash}), got (${got.tick}, ${got.hash})`,
    );
  }
  console.log(
    `10,000-tick WASM benchmark matched all ${EXPECTED_CHECKPOINTS.length}/${EXPECTED_CHECKPOINTS.length} canonical BLAKE3 hashes in ${elapsedMs.toFixed(1)} ms (${ticksPerSec.toFixed(0)} ticks/sec)!`,
  );

  if (assertSpeed) {
    assert(
      ticksPerSec >= MIN_TICKS_PER_SEC,
      `WASM throughput ${ticksPerSec.toFixed(0)} ticks/sec below MIN_TICKS_PER_SEC (${MIN_TICKS_PER_SEC})`,
    );
  }

  if (outPath) {
    const artifact = {
      arch: "wasm32",
      os: "unknown",
      target: "wasm32-unknown-unknown",
      wasm_raw_bytes: wasmBytes.byteLength,
      wasm_gzip_bytes: gzipBytes,
      max_wasm_gzip_bytes: MAX_WASM_GZIP_BYTES,
      ticks: bench.ticks,
      elapsed_ms: Number(elapsedMs.toFixed(2)),
      ticks_per_sec: Number(ticksPerSec.toFixed(1)),
      final_hash: bench.final_hash,
      checkpoints: bench.checkpoints,
    };
    writeFileSync(outPath, `${JSON.stringify(artifact, null, 2)}\n`);
    console.log(`Wrote determinism artifact to ${outPath}`);
  }

  // 2. Smoke-test full interactive ABI.
  const handle = withUtf8("floor_01_hub", (ptr, len) =>
    ex.aetheria_create_world(ptr, len, 42, 0, 5),
  );
  assert(handle >= 1, `expected valid handle >= 1, got ${handle}`);

  const step1 = readResultJson(ex.aetheria_step(handle, 1, 0, 32767, 0, 1, 10));
  assert(step1.tick === 10, `expected tick 10, got ${step1.tick}`);
  const hashAt10 = step1.hash;

  const rgbaLen = ex.aetheria_render_rgba(handle, 128, 96, 0xff);
  assert(rgbaLen === 128 * 96 * 4, `unexpected rgbaLen=${rgbaLen}`);
  const rgbaPtr = ex.aetheria_rgba_ptr();
  assert(
    new Uint8Array(ex.memory.buffer, rgbaPtr, rgbaLen).length === rgbaLen,
    "rgba slice valid",
  );

  const step2 = readResultJson(ex.aetheria_step(handle, 0, 1, 0, 32767, 4, 5));
  assert(step2.tick === 15, `expected tick 15, got ${step2.tick}`);
  assert(step2.hash !== hashAt10, "hash must advance after step");

  const rw = readResultJson(ex.aetheria_rewind(handle, 10));
  assert(
    rw.tick === 10 && rw.hash === hashAt10,
    `rewind mismatch: ${JSON.stringify(rw)}`,
  );

  const digest = readResultJson(ex.aetheria_get_digest(handle, 600));
  assert(
    typeof digest.estimated_tokens === "number",
    "digest missing estimated_tokens",
  );

  const drawList = readResultJson(ex.aetheria_get_draw_list(handle, 0xff));
  assert(
    Array.isArray(drawList.commands) && drawList.commands.length > 0,
    "drawList empty",
  );

  const knobsBefore = readResultJson(ex.aetheria_get_knobs(handle));
  const patched = withUtf8(
    JSON.stringify({
      weapon_id: "pulse_carbine",
      damage_bp: 2400,
      cooldown_ticks: 10,
    }),
    (ptr, len) => readResultJson(ex.aetheria_patch_knob(handle, ptr, len)),
  );
  assert(
    patched.spec_hash !== knobsBefore.spec_hash,
    "knob patch must update spec_hash",
  );

  const reach = readResultJson(ex.aetheria_verify_reachability(handle));
  assert(
    typeof reach.reachable === "boolean",
    "reachability missing reachable bool",
  );

  const replay = readResultJson(ex.aetheria_export_replay(handle));
  assert(
    replay.format_version === 1 && replay.total_ticks === 10,
    "replay metadata mismatch",
  );

  ex.aetheria_destroy_world(handle);
  console.log("ABI smoke test PASSED (all 12 exports verified).");
}

const isEntrypoint =
  Boolean(process.argv[1]) &&
  import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href;

if (isEntrypoint) {
  main().catch((err) => {
    console.error(err);
    process.exit(err?.message?.includes("ERR_HASH_MISMATCH") ? 4 : 1);
  });
}
