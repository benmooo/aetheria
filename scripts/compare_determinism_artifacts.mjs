import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const args = process.argv.slice(2);
if (args.length < 2) {
  console.error(
    "Usage: node scripts/compare_determinism_artifacts.mjs <artifact-a.json> <artifact-b.json> [artifact-c.json ...]",
  );
  process.exit(1);
}

const artifacts = args.map((p) => {
  const full = resolve(process.cwd(), p);
  const data = JSON.parse(readFileSync(full, "utf8"));
  return { path: p, data };
});

const baseline = artifacts[0];
const baseCps = baseline.data.checkpoints;
if (!Array.isArray(baseCps) || baseCps.length === 0) {
  console.error(`ERR_INVALID_ARTIFACT: ${baseline.path} has no checkpoints`);
  process.exit(1);
}

// Header
const labels = artifacts.map((a) => a.data.target || `${a.data.arch}-${a.data.os}`);
console.log(
  ["tick".padStart(6), ...labels.map((l) => l.padEnd(18)), "status"].join("  "),
);
console.log("-".repeat(6 + 2 + labels.length * 20 + 8));

let firstMismatchTick = null;

for (let i = 0; i < baseCps.length; i++) {
  const tick = baseCps[i].tick;
  const expectedHash = baseCps[i].hash;
  let rowOk = true;
  const cols = [];

  for (const art of artifacts) {
    const cp = art.data.checkpoints?.[i];
    if (!cp || cp.tick !== tick || cp.hash !== expectedHash) {
      rowOk = false;
      cols.push((cp ? cp.hash.slice(0, 16) : "MISSING").padEnd(18));
    } else {
      cols.push(cp.hash.slice(0, 16).padEnd(18));
    }
  }

  if (!rowOk && firstMismatchTick === null) {
    firstMismatchTick = tick;
  }
  console.log(
    [String(tick).padStart(6), ...cols, rowOk ? "MATCH" : "MISMATCH"].join("  "),
  );
}

// Check trailing length parity across all artifacts.
for (const art of artifacts.slice(1)) {
  if ((art.data.checkpoints?.length ?? 0) !== baseCps.length) {
    console.error(
      `ERR_HASH_MISMATCH: checkpoint count differs (${baseline.path}=${baseCps.length}, ${art.path}=${art.data.checkpoints?.length ?? 0})`,
    );
    process.exit(4);
  }
}

if (firstMismatchTick !== null) {
  console.error(
    `ERR_HASH_MISMATCH: earliest diverging checkpoint tick = ${firstMismatchTick}`,
  );
  process.exit(4);
}

console.log(
  `OK: ${artifacts.length} artifacts matched byte-for-byte across all ${baseCps.length} checkpoints.`,
);
