import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const WASM_PATH = resolve(
  process.cwd(),
  "target/wasm32-unknown-unknown/release/aetheria_wasm.wasm",
);

// Canonical 11 macOS ARM64 checkpoint hashes from aetheria-blueprint (#20).
const EXPECTED_CHECKPOINTS = [
  { tick: 0, hash: "db2e076fd86f4ee5ed8fa54f8d8fd3c77dd425e19e7e8139cb0274d8803c0fa1" },
  { tick: 1000, hash: "c7d1d6c6c89dafcd08d36bf75225bf500cf16263b2952ee33497b3d7db4c8a3f" },
  { tick: 2000, hash: "e55ec13d857fe517f228a993318a0f42706829149b96f585f2ed861b0197de7b" },
  { tick: 3000, hash: "ec90f8c7a3114a1a7eaaa5bd1626d62a9036c9e1b6f2866539310020190b3851" },
  { tick: 4000, hash: "a3f1048a289460a7b4ba6f30906cf78144abdb530232eaf96f712ee801b1724f" },
  { tick: 5000, hash: "63a9061fac45fc7b80d6c31703a7ba4c566d75d00621df84896806fdf41a7e54" },
  { tick: 6000, hash: "8392534c498af622ef7c781e35b7af078009c4a35070adaf63877fcc27ce2a7a" },
  { tick: 7000, hash: "a3089f571c9f3d49e5e8ec9cef56ab7e7b8393f0345809d418a4fe167b622a0c" },
  { tick: 8000, hash: "d7c3aba9cc6bbdadfc60f612ed1fb2600de2ab1e0476ac5b6f6ae5f6c4c4cedf" },
  { tick: 9000, hash: "a9eab5a29fffce900321325ba2517f92b57527dd91d80b871461b9b60968815c" },
  { tick: 10000, hash: "df2e0985b86b6a3b4e1a829d04e71067440359dba5365732daa2f49d376021fd" },
];

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function assert(cond, msg) {
  if (!cond) {
    throw new Error(`ASSERTION FAILED: ${msg}`);
  }
}

async function main() {
  const wasmBytes = readFileSync(WASM_PATH);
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

  console.log(`Loaded ${WASM_PATH} (${wasmBytes.byteLength} bytes)`);

  // 1. Canonical 10,000-tick cross-platform determinism proof.
  const t0 = performance.now();
  const benchLen = ex.aetheria_run_benchmark(10000);
  const bench = readResultJson(benchLen);
  const elapsedMs = (performance.now() - t0).toFixed(1);

  assert(bench.ticks === 10000, `expected ticks=10000, got ${bench.ticks}`);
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
      `checkpoint[${i}] mismatch: expected (${exp.tick}, ${exp.hash}), got (${got.tick}, ${got.hash})`,
    );
  }
  console.log(
    `10,000-tick WASM benchmark matched all 11/11 native ARM64 BLAKE3 hashes in ${elapsedMs} ms!`,
  );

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
  assert(new Uint8Array(ex.memory.buffer, rgbaPtr, rgbaLen).length === rgbaLen, "rgba slice valid");

  const step2 = readResultJson(ex.aetheria_step(handle, 0, 1, 0, 32767, 4, 5));
  assert(step2.tick === 15, `expected tick 15, got ${step2.tick}`);
  assert(step2.hash !== hashAt10, "hash must advance after step");

  const rw = readResultJson(ex.aetheria_rewind(handle, 10));
  assert(rw.tick === 10 && rw.hash === hashAt10, `rewind mismatch: ${JSON.stringify(rw)}`);

  const digest = readResultJson(ex.aetheria_get_digest(handle, 600));
  assert(typeof digest.estimated_tokens === "number", "digest missing estimated_tokens");

  const drawList = readResultJson(ex.aetheria_get_draw_list(handle, 0xff));
  assert(Array.isArray(drawList.commands) && drawList.commands.length > 0, "drawList empty");

  const knobsBefore = readResultJson(ex.aetheria_get_knobs(handle));
  const patched = withUtf8(
    JSON.stringify({ weapon_id: "pulse_carbine", damage_bp: 2400, cooldown_ticks: 10 }),
    (ptr, len) => readResultJson(ex.aetheria_patch_knob(handle, ptr, len)),
  );
  assert(patched.spec_hash !== knobsBefore.spec_hash, "knob patch must update spec_hash");

  const reach = readResultJson(ex.aetheria_verify_reachability(handle));
  assert(typeof reach.reachable === "boolean", "reachability missing reachable bool");

  const replay = readResultJson(ex.aetheria_export_replay(handle));
  assert(replay.format_version === 1 && replay.total_ticks === 10, "replay metadata mismatch");

  ex.aetheria_destroy_world(handle);
  console.log("ABI smoke test PASSED (all 12 exports verified).");
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
