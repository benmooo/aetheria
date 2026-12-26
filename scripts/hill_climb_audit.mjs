#!/usr/bin/env node
/**
 * Aetheria Autonomous Hill-Climbing Audit & Project QA Grader.
 * Zero external dependencies — deterministic static inspection across all 6 rubric pillars.
 *
 * Flags:
 *   --json                         Emit machine-readable JSON scorecard
 *   --rubric <1|2>                 Select rubric version (defaults to ledger.rubric_version ?? 1)
 *   --promote-v2                   Promote ledger to Rubric v2 (requires Rubric v1 == 100.00)
 *   --record-baseline              Write Spin 0 to docs/hill-climb/ledger.json & spin-00-baseline.md
 *   --record-spin <N>              Append Spin <N> to docs/hill-climb/ledger.json & spin-0N.md
 *   --summary "<text>"             Summary text for --record-spin / --promote-v2
 *   --strict-boundaries            Exit non-zero on dependency boundary or manifest violations
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT = path.resolve(__dirname, "..");

const TARGET_LOC = 600;
const WARN_LOC = 800;
const SEVERE_LOC = 1000;
const EXCESS_CEILING = 15000;

const SIM_CRATES = [
  "aetheria-math",
  "aetheria-ecs",
  "aetheria-physics",
  "aetheria-spec",
  "aetheria-script",
  "aetheria-sim",
  "aetheria-gameplay",
];

const FORBIDDEN_SIM_DEPS = [
  "wgpu",
  "winit",
  "cpal",
  "gilrs",
  "tiny-skia",
  "tokio",
  "aetheria-ui",
  "aetheria-audio",
  "aetheria-render",
  "aetheria-net",
];

const EXPECTED_WASM_CHECK_CRATES = [
  "aetheria-math",
  "aetheria-ecs",
  "aetheria-physics",
  "aetheria-spec",
  "aetheria-script",
  "aetheria-sim",
  "aetheria-blueprint",
  "aetheria-perception",
  "aetheria-render",
  "aetheria-audio",
  "aetheria-ui",
  "aetheria-gameplay",
  "aetheria-net",
  "aetheria-wasm",
];

function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, "/");
}

function readText(relPath) {
  const full = path.join(ROOT, relPath);
  if (!fs.existsSync(full)) return "";
  return fs.readFileSync(full, "utf8");
}

function exists(relPath) {
  return fs.existsSync(path.join(ROOT, relPath));
}

function hasRustModule(relBaseNoExt) {
  return exists(`${relBaseNoExt}.rs`) || exists(`${relBaseNoExt}/mod.rs`);
}

function hasTsModule(relBaseNoExt) {
  return exists(`${relBaseNoExt}.ts`) || exists(`${relBaseNoExt}/index.ts`);
}

function countLines(text) {
  if (!text.length) return 0;
  let count = 0;
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 10) count++;
  }
  return text.charCodeAt(text.length - 1) === 10 ? count : count + 1;
}

function walkFiles(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  const entries = fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walkFiles(full, predicate, out);
    } else if (entry.isFile() && predicate(full, entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function isProdSource(name, ext) {
  if (ext === ".rs") {
    return name !== "tests.rs" && !name.startsWith("tests_");
  }
  if (ext === ".ts" || ext === ".tsx") {
    return !name.endsWith(".test.ts") && !name.endsWith(".test.tsx");
  }
  return false;
}

function collectCrateDirs() {
  const cratesDir = path.join(ROOT, "crates");
  if (!fs.existsSync(cratesDir)) return [];
  return fs
    .readdirSync(cratesDir, { withFileTypes: true })
    .filter((d) => d.isDirectory() && fs.existsSync(path.join(cratesDir, d.name, "Cargo.toml")))
    .map((d) => d.name)
    .sort();
}

function parseTomlSectionKeys(tomlText, sectionHeader) {
  const lines = tomlText.split(/\r?\n/);
  const keys = [];
  let inSection = false;
  for (const rawLine of lines) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (!line) continue;
    if (line.startsWith("[")) {
      inSection = line === sectionHeader;
      continue;
    }
    if (!inSection) continue;
    const eq = line.indexOf("=");
    if (eq > 0) {
      const key = line
        .slice(0, eq)
        .trim()
        .replace(/\.workspace$/, "")
        .replace(/^["']|["']$/g, "");
      if (key) keys.push(key);
    }
  }
  return keys;
}

function parseMemberDepNames(cargoTomlText) {
  const sections = [
    "[dependencies]",
    "[dev-dependencies]",
    "[build-dependencies]",
  ];
  const deps = new Set();
  for (const sec of sections) {
    for (const k of parseTomlSectionKeys(cargoTomlText, sec)) {
      deps.add(k);
    }
  }
  // Also catch target-specific dependency tables like [target.'...'.dependencies]
  const lines = cargoTomlText.split(/\r?\n/);
  let inTargetDep = false;
  for (const rawLine of lines) {
    const line = rawLine.replace(/#.*$/, "").trim();
    if (!line) continue;
    if (line.startsWith("[")) {
      inTargetDep = /^\[target\..+\.(?:dev-|build-)?dependencies\]$/.test(line);
      continue;
    }
    if (!inTargetDep) continue;
    const eq = line.indexOf("=");
    if (eq > 0) {
      const key = line.slice(0, eq).trim().replace(/^["']|["']$/g, "");
      if (key) deps.add(key);
    }
  }
  return deps;
}

function searchDirText(relDir, exts) {
  const abs = path.join(ROOT, relDir);
  if (!fs.existsSync(abs)) return "";
  const files = walkFiles(abs, (_full, name) => exts.some((e) => name.endsWith(e)));
  return files.map((f) => fs.readFileSync(f, "utf8")).join("\n");
}

function round2(n) {
  return Math.round(n * 100) / 100;
}

function auditRepository(rubricVersion = 1) {
  const crates = collectCrateDirs();
  const prodFiles = [];

  for (const crate of crates) {
    const srcDir = path.join(ROOT, "crates", crate, "src");
    const rsFiles = walkFiles(srcDir, (_f, name) => name.endsWith(".rs") && isProdSource(name, ".rs"));
    for (const f of rsFiles) {
      const loc = countLines(fs.readFileSync(f, "utf8"));
      prodFiles.push({ path: rel(f), crate, loc });
    }
  }

  const viewerSrc = path.join(ROOT, "viewer", "src");
  const viewerFiles = walkFiles(
    viewerSrc,
    (_f, name) => (name.endsWith(".ts") || name.endsWith(".tsx")) && isProdSource(name, name.endsWith(".tsx") ? ".tsx" : ".ts"),
  );
  for (const f of viewerFiles) {
    const loc = countLines(fs.readFileSync(f, "utf8"));
    prodFiles.push({ path: rel(f), crate: "viewer", loc });
  }

  prodFiles.sort((a, b) => b.loc - a.loc || a.path.localeCompare(b.path));

  const severeFiles = prodFiles.filter((f) => f.loc > SEVERE_LOC);
  const overWarnFiles = prodFiles.filter((f) => f.loc > WARN_LOC);
  const overTargetFiles = prodFiles.filter((f) => f.loc > TARGET_LOC);
  const excessLoc = overWarnFiles.reduce((acc, f) => acc + (f.loc - WARN_LOC), 0);

  const singleFileMonolithCrates = [];
  for (const crate of crates) {
    const srcDir = path.join(ROOT, "crates", crate, "src");
    const rsFiles = walkFiles(srcDir, (_f, name) => name.endsWith(".rs") && isProdSource(name, ".rs"));
    if (rsFiles.length === 1) {
      const loc = countLines(fs.readFileSync(rsFiles[0], "utf8"));
      if (loc > WARN_LOC) {
        singleFileMonolithCrates.push({ crate, path: rel(rsFiles[0]), loc });
      }
    }
  }

  // Unidirectional dependency boundaries
  const boundaryViolations = [];
  for (const simCrate of SIM_CRATES) {
    const tomlText = readText(`crates/${simCrate}/Cargo.toml`);
    if (!tomlText) continue;
    const deps = parseMemberDepNames(tomlText);
    for (const forbidden of FORBIDDEN_SIM_DEPS) {
      if (deps.has(forbidden)) {
        boundaryViolations.push({ crate: simCrate, forbiddenDep: forbidden });
      }
    }
  }

  // Unused workspace dependencies
  const rootCargoText = readText("Cargo.toml");
  const wsDeps = parseTomlSectionKeys(rootCargoText, "[workspace.dependencies]");
  const referencedDeps = new Set();
  for (const crate of crates) {
    const tomlText = readText(`crates/${crate}/Cargo.toml`);
    for (const d of parseMemberDepNames(tomlText)) {
      referencedDeps.add(d);
    }
  }
  const unusedWsDeps = wsDeps.filter((d) => !referencedDeps.has(d));

  // Pillar 1 — 20.0 pts
  const p1SevereScore = Math.max(0, 6.0 - severeFiles.length * 0.5);
  const p1WarnScore = Math.max(0, 4.0 - overWarnFiles.length * 0.2);
  const p1SingleCrateScore = Math.max(0, 2.0 - singleFileMonolithCrates.length * 1.0);
  const p1ExcessScore = Math.max(0, 2.0 * (1 - excessLoc / EXCESS_CEILING));
  const p1BoundaryScore = boundaryViolations.length === 0 ? 4.0 : 0.0;
  const p1ManifestScore = unusedWsDeps.length === 0 ? 2.0 : 0.0;

  const p1Checks = [
    {
      id: "qa.severe_monoliths",
      label: `No severe monolith files (> ${SEVERE_LOC} LOC) [currently ${severeFiles.length}]`,
      points: 6.0,
      earned: round2(p1SevereScore),
      pass: severeFiles.length === 0,
      hint: severeFiles.length
        ? `Split ${severeFiles[0].path} (${severeFiles[0].loc} LOC) into cohesive <= 600 LOC submodules`
        : "Clean",
    },
    {
      id: "qa.warn_bloat",
      label: `No files > ${WARN_LOC} LOC [currently ${overWarnFiles.length}]`,
      points: 4.0,
      earned: round2(p1WarnScore),
      pass: overWarnFiles.length === 0,
      hint: overWarnFiles.length ? `Decompose ${overWarnFiles.length} oversized production files` : "Clean",
    },
    {
      id: "qa.single_file_crates",
      label: `No single-file monolith crates (> ${WARN_LOC} LOC) [currently ${singleFileMonolithCrates.length}]`,
      points: 2.0,
      earned: round2(p1SingleCrateScore),
      pass: singleFileMonolithCrates.length === 0,
      hint: singleFileMonolithCrates.length
        ? `Split ${singleFileMonolithCrates.map((c) => `${c.crate} (${c.loc} LOC)`).join(", ")}`
        : "Clean",
    },
    {
      id: "qa.excess_loc_budget",
      label: `Excess LOC above ${WARN_LOC} budget [currently ${excessLoc} / ${EXCESS_CEILING}]`,
      points: 2.0,
      earned: round2(p1ExcessScore),
      pass: excessLoc === 0,
      hint: excessLoc > 0 ? `Reduce excess LOC above ${WARN_LOC} across largest modules` : "Clean",
    },
    {
      id: "qa.dep_boundaries",
      label: `Unidirectional simulation dependency boundaries [${boundaryViolations.length} violations]`,
      points: 4.0,
      earned: round2(p1BoundaryScore),
      pass: boundaryViolations.length === 0,
      hint: boundaryViolations.length
        ? `Remove forbidden deps: ${boundaryViolations.map((v) => `${v.crate}->${v.forbiddenDep}`).join(", ")}`
        : "Clean",
    },
    {
      id: "qa.workspace_manifest",
      label: `Clean root Cargo.toml workspace deps [${unusedWsDeps.length} unused]`,
      points: 2.0,
      earned: round2(p1ManifestScore),
      pass: unusedWsDeps.length === 0,
      hint: unusedWsDeps.length ? `Remove unused workspace.dependencies: ${unusedWsDeps.join(", ")}` : "Clean",
    },
  ];

  // Cached source text snapshots for Pillars 2-6
  const ecsText = searchDirText("crates/aetheria-ecs/src", [".rs"]);
  const physText = searchDirText("crates/aetheria-physics/src", [".rs"]);
  const blueprintText = searchDirText("crates/aetheria-blueprint/src", [".rs"]);
  const simText = searchDirText("crates/aetheria-sim/src", [".rs"]);
  const specText = searchDirText("crates/aetheria-spec/src", [".rs"]);
  const scriptText = searchDirText("crates/aetheria-script/src", [".rs"]);
  const renderText = searchDirText("crates/aetheria-render/src", [".rs"]);
  const audioText = searchDirText("crates/aetheria-audio/src", [".rs"]);
  const uiText = searchDirText("crates/aetheria-ui/src", [".rs"]);
  const playerText = searchDirText("crates/aetheria-player/src", [".rs"]);
  const percText = searchDirText("crates/aetheria-perception/src", [".rs"]);
  const verifyText = searchDirText("crates/aetheria-verify/src", [".rs"]);
  const protoText = searchDirText("crates/aetheria-protocol/src", [".rs"]);
  const cliText = searchDirText("crates/aetheria-cli/src", [".rs"]);
  const netText = searchDirText("crates/aetheria-net/src", [".rs"]);
  const wasmText = searchDirText("crates/aetheria-wasm/src", [".rs"]);
  const viewerText = searchDirText("viewer/src", [".ts", ".tsx"]);
  const cargoCfg = readText(".cargo/config.toml");
  const ciText = readText(".github/workflows/ci.yml");
  const justText = readText("justfile");
  const docsReadme = readText("docs/README.md");
  const docsRubric = readText("docs/hill-climb/rubric.md");
  const protoDocs = readText("docs/specs/protocol-and-cli.md");
  const verifyWasmText = readText("scripts/verify_wasm_determinism.mjs");

  function check(id, label, points, pass, hint) {
    return { id, label, points, earned: pass ? points : 0, pass, hint };
  }

  // Pillar 2 — Core Engine Architecture & Modern Primitives (20.0 pts)
  const p2Checks = [
    check(
      "core.sparse_ecs",
      "Deterministic Sparse-Set ECS + EntityId recycling + SchemaRegistry",
      3.0,
      ecsText.includes("SparseColumn") && ecsText.includes("EntityAllocator") && ecsText.includes("SchemaRegistry"),
      "Implement SparseColumn, EntityAllocator, and SchemaRegistry in aetheria-ecs",
    ),
    check(
      "core.scene_hierarchy",
      "2D Scene Graph / Parent-Child Transform2D propagation (SceneHierarchy)",
      4.0,
      ecsText.includes("SceneHierarchy") &&
        ecsText.includes("LocalTransform2D") &&
        ecsText.includes("GlobalTransform2D") &&
        ecsText.includes("propagate_transforms"),
      "Add deterministic SceneHierarchy, LocalTransform2D, GlobalTransform2D & propagate_transforms to aetheria-ecs",
    ),
    check(
      "core.change_tracking",
      "Deterministic Component Change Tracking (ChangeTracker / changed_entities_since)",
      3.0,
      ecsText.includes("ChangeTracker") && ecsText.includes("changed_entities_since"),
      "Add ChangeTracker with changed_entities_since/removed_entities_since to aetheria-ecs",
    ),
    check(
      "core.event_observer",
      "Typed ECS Event Bus / Observer hooks (ObserverRegistry or EventBus)",
      2.0,
      /\b(ObserverRegistry|EventBus|ComponentObserver)\b/.test(ecsText + "\n" + simText),
      "Add a deterministic typed EventBus/ObserverRegistry in aetheria-ecs or aetheria-sim",
    ),
    check(
      "core.physics_queries",
      "Physics raycasts & overlap queries (rapier2d enhanced-determinism)",
      2.0,
      physText.includes("fn raycast") && physText.includes("fn overlap_shape"),
      "Expose raycast and overlap_shape on PhysicsBackend",
    ),
    check(
      "core.physics_shapecast_joints",
      "Physics shape casts & joints (cast_shape / JointDesc)",
      3.0,
      /\b(cast_shape|shapecast)\b/.test(physText) && /\b(JointDesc|add_joint|RevoluteJoint|DistanceJoint)\b/.test(physText),
      "Add deterministic shape casts (cast_shape) and 2D joints (JointDesc/add_joint) to aetheria-physics",
    ),
    check(
      "core.sim_runner",
      "Fixed-step runner, snapshot ring buffer & TOML spec compiler",
      3.0,
      simText.includes("SimRunner") && simText.includes("SnapshotRingBuffer") && specText.includes("CompiledProject"),
      "Provide SimRunner, SnapshotRingBuffer, and CompiledProject",
    ),
  ];

  // Pillar 3 — Modern 2D Presentation, Audio & UI Engine (20.0 pts)
  const p3Checks = [
    check(
      "pres.wgpu_graph",
      "7-pass wgpu DAG + Normal2D G-buffer + Bloom + AgX tonemapping",
      4.0,
      renderText.includes("build_canonical_render_graph") &&
        renderText.includes("Normal2D") &&
        renderText.includes("BloomConfig") &&
        renderText.includes("TonemapOperator"),
      "Wire 7-pass DAG, Normal2D G-buffer, BloomConfig, and AgX tonemapping",
    ),
    check(
      "pres.fx_camera_anim",
      "Material FX, CameraRig, Parallax, Trail VFX, Particles & AnimStateMachine",
      4.0,
      renderText.includes("MaterialEffect") &&
        renderText.includes("CameraRig") &&
        renderText.includes("ParallaxStack") &&
        renderText.includes("TrailEmitter") &&
        renderText.includes("ParticleRingBuffer") &&
        renderText.includes("AnimStateMachine"),
      "Complete MaterialEffect, CameraRig, ParallaxStack, TrailEmitter, ParticleRingBuffer, and AnimStateMachine",
    ),
    check(
      "pres.live_presenters",
      "Live winit desktop player + browser WebGPU canvas presenter parity",
      3.0,
      playerText.includes("run_native_window") &&
        renderText.includes("WgpuSurfacePresenter") &&
        hasTsModule("viewer/src/engine/webgpuPresenter"),
      "Keep native winit/wgpu presenter and browser WebGPU presenter in parity",
    ),
    check(
      "pres.audio_dsp",
      "Pure-Rust Audio DSP mixer (biquad, reverb, sidechain) & adaptive music",
      3.0,
      audioText.includes("SoftwareMixerBackend") &&
        audioText.includes("BiquadFilter") &&
        audioText.includes("SchroederReverb") &&
        audioText.includes("SidechainDucker") &&
        audioText.includes("AdaptiveMusicController"),
      "Provide pure-Rust DSP mixer and adaptive music controller in aetheria-audio",
    ),
    check(
      "pres.audio_io",
      "Real audio codecs (symphonia), OS output (cpal) & WebAudio backend",
      3.0,
      audioText.includes("decode_audio_bytes") &&
        playerText.includes("CpalAudioSink") &&
        viewerText.includes("WebAudioBackend"),
      "Wire symphonia codecs, cpal output, and WebAudioBackend",
    ),
    check(
      "pres.ui_engine",
      "Declarative UI (flex, nine-slice, rich text, focus nav, tweens, bindings)",
      3.0,
      uiText.includes("NineSliceDef") &&
        uiText.includes("RichText") &&
        uiText.includes("UiFocusState") &&
        uiText.includes("UiTweenDef") &&
        uiText.includes("UiDataContext"),
      "Complete declarative UI layout, nine-slice, rich text, focus, tweens, and bindings",
    ),
  ];

  // Pillar 4 — AI-Native Superpowers & Agent Ergonomics (20.0 pts)
  const p4Checks = [
    check(
      "ai.determinism_3arch",
      "Bit-exact 3-arch 10k-tick determinism harness (native + wasm32)",
      4.0,
      exists("scripts/canonical_determinism_hashes.json") &&
        exists("scripts/verify_wasm_determinism.mjs") &&
        exists("scripts/compare_determinism_artifacts.mjs"),
      "Maintain canonical hashes and 3-arch comparison scripts",
    ),
    check(
      "ai.timetravel_diff",
      "O(1) rewind & structural tick-to-tick diffing",
      3.0,
      ecsText.includes("diff_snapshots") && ecsText.includes("WorldDiff") && simText.includes("RewindReport"),
      "Expose rewind and structural snapshot diffing",
    ),
    check(
      "ai.perception_pyramid",
      "3-tier perception pyramid (Tier-0 digest, Tier-1 tiny-skia, Tier-2 wgpu)",
      4.0,
      percText.includes("build_semantic_digest") &&
        percText.includes("render_frame") &&
        renderText.includes("WgpuRenderBackend"),
      "Maintain Tier-0 digest, Tier-1 CPU raster, and Tier-2 wgpu render backend",
    ),
    check(
      "ai.protocol_surface",
      "Single-source-of-truth Protocol/CLI/Daemon/MCP + JSON Schema 2020-12",
      4.0,
      protoText.includes("schemars") &&
        hasRustModule("crates/aetheria-cli/src/cli") &&
        hasRustModule("crates/aetheria-cli/src/daemon") &&
        cliText.includes("mcp"),
      "Keep Protocol registry, CLI, daemon, and MCP synchronized",
    ),
    check(
      "ai.verify_harness",
      "Verification harness (invariants, reachability, bots, ddmin, FeelReport, bench.agent, net_fuzz)",
      5.0,
      hasRustModule("crates/aetheria-verify/src/invariants") &&
        hasRustModule("crates/aetheria-verify/src/reachability") &&
        hasRustModule("crates/aetheria-verify/src/playtest") &&
        hasRustModule("crates/aetheria-verify/src/minimizer") &&
        verifyText.includes("FeelReport") &&
        hasRustModule("crates/aetheria-verify/src/agent_bench") &&
        hasRustModule("crates/aetheria-verify/src/net_fuzz"),
      "Maintain full automated QA verification suite in aetheria-verify",
    ),
  ];

  // Pillar 5 — Cross-Target Scripting, Rollback Netcode & Packaging (10.0 pts)
  const p5Checks = [
    check(
      "xtarget.scripting",
      "WIT aetheria:sim@0.2.0 + Wasmtime + fuel/NaN guards + StaticGuestPlugin + JS bridge",
      4.0,
      scriptText.includes("StaticGuestPlugin") &&
        scriptText.includes("wasmtime") &&
        hasTsModule("viewer/src/engine/scriptBridge") &&
        wasmText.includes("ScriptCapability"),
      "Maintain cross-target script parity across Wasmtime, StaticGuestPlugin, and JS bridge",
    ),
    check(
      "xtarget.rollback_net",
      "aetheria-net GGPO rollback + SimFaultTransport + UDP + WebRTC bridge",
      3.5,
      netText.includes("RollbackSession") &&
        netText.includes("SimFaultTransport") &&
        hasRustModule("crates/aetheria-net/src/udp") &&
        hasTsModule("viewer/src/engine/webrtcTransport"),
      "Maintain rollback netcode across fault simulator, UDP, and WebRTC",
    ),
    check(
      "xtarget.package_profile",
      "build.package + WASM gzip budget + profile.capture Chrome/speedscope trace",
      2.5,
      protoText.includes("build.package") &&
        protoText.includes("profile.capture") &&
        simText.includes("ChromeTrace"),
      "Maintain release packaging and opt-in profiling trace export",
    ),
  ];

  // Pillar 6 — CI, Verification Hygiene & Documentation Accuracy (10.0 pts)
  const wasmCheckLine =
    cargoCfg.split(/\r?\n/).find((l) => l.trim().startsWith("wasm-check")) ?? "";
  const missingWasmCheck = EXPECTED_WASM_CHECK_CRATES.filter((c) => !wasmCheckLine.includes(`-p ${c}`));

  const docsLines = docsReadme.split(/\r?\n/);
  const docsHasStaleProposed = docsLines.some(
    (line) =>
      /\|\s*\[(?:RFC-0002|ADR-0009|ADR-0010|ADR-0011|ADR-0012)\]/.test(line) &&
      /\|\s*Proposed\s*\|/.test(line),
  );

  const p6Checks = [
    check(
      "ci.wasm_check_coverage",
      `.cargo/config.toml wasm-check covers all ${EXPECTED_WASM_CHECK_CRATES.length} wasm crates`,
      2.5,
      missingWasmCheck.length === 0,
      missingWasmCheck.length ? `Add to wasm-check: ${missingWasmCheck.join(", ")}` : "Clean",
    ),
    check(
      "ci.qa_boundary_gate",
      "CI runs Project QA strict boundary audit (hill_climb_audit.mjs --strict-boundaries)",
      2.0,
      ciText.includes("hill_climb_audit.mjs --strict-boundaries"),
      "Add `node scripts/hill_climb_audit.mjs --strict-boundaries` step to .github/workflows/ci.yml",
    ),
    check(
      "ci.feature_builds",
      "CI checks audio-codecs and native-desktop feature builds",
      2.0,
      ciText.includes("audio-codecs") && ciText.includes("native-desktop"),
      "Add audio-codecs test and native-desktop check to .github/workflows/ci.yml",
    ),
    check(
      "ci.h5_h7_tests",
      "CI explicitly tests H5-H7 crates (aetheria-net, aetheria-gameplay, aetheria-verify)",
      1.5,
      ciText.includes("aetheria-net") && ciText.includes("aetheria-gameplay") && ciText.includes("aetheria-verify"),
      "Add explicit test commands for aetheria-net, aetheria-gameplay, and aetheria-verify in ci.yml",
    ),
    check(
      "docs.status_accuracy",
      "docs/README.md marks delivered RFC-0002 & ADR-0009..0012 as Implemented",
      1.0,
      !docsHasStaleProposed && docsReadme.includes("Implemented"),
      "Update RFC-0002 and ADR-0009..0012 status from Proposed to Implemented in docs/README.md",
    ),
    check(
      "dx.justfile_recipes",
      "justfile exposes qa, hill-climb, audio-codecs-test, and native-desktop-check",
      1.0,
      justText.includes("qa:") &&
        justText.includes("hill-climb:") &&
        justText.includes("audio-codecs-test:") &&
        justText.includes("native-desktop-check:"),
      "Add qa, hill-climb, audio-codecs-test, and native-desktop-check recipes to justfile",
    ),
  ];

  let pillars;
  if (rubricVersion === 2) {
    const cratesMissingDocs = crates.filter((crate) => {
      const libRel = `crates/${crate}/src/lib.rs`;
      return exists(libRel) && !/^\s*\/\/!/m.test(readText(libRel));
    });
    const p1TargetCapScore = round2(Math.max(0, 8.0 - overTargetFiles.length * 0.5));
    const p1V1CleanPass =
      overWarnFiles.length === 0 &&
      singleFileMonolithCrates.length === 0 &&
      boundaryViolations.length === 0 &&
      unusedWsDeps.length === 0;

    const p1V2Checks = [
      {
        id: "qa2.target_600_cap",
        label: `All prod files <= ${TARGET_LOC} LOC [currently ${overTargetFiles.length} above ${TARGET_LOC}]`,
        points: 8.0,
        earned: p1TargetCapScore,
        pass: overTargetFiles.length === 0,
        hint: overTargetFiles.length
          ? `Split ${overTargetFiles[0].path} (${overTargetFiles[0].loc} LOC) into <= ${TARGET_LOC} LOC modules`
          : "Clean",
      },
      check(
        "qa2.v1_clean",
        "Zero >800 LOC bloat, 0 single-file monoliths, 0 boundary violations, 0 unused ws deps",
        4.0,
        p1V1CleanPass,
        "Preserve Rubric v1 modularity, boundary, and manifest invariants",
      ),
      check(
        "qa2.crate_docs",
        `Crate-level //! docs on all crates/*/src/lib.rs [${cratesMissingDocs.length} missing]`,
        3.0,
        cratesMissingDocs.length === 0,
        cratesMissingDocs.length
          ? `Add //! crate docs to: ${cratesMissingDocs.join(", ")}`
          : "Clean",
      ),
    ];

    const p2V2Checks = [
      check(
        "core2.ecs_query2",
        "Deterministic multi-component join (World::query2 / Query2) in aetheria-ecs",
        5.0,
        ecsText.includes("fn query2") && ecsText.includes("Query2"),
        "Implement deterministic World::query2 / Query2 in aetheria-ecs",
      ),
      check(
        "core2.char_controller",
        "KinematicCharacterController2D + move_and_slide using cast_shape in aetheria-physics",
        5.0,
        physText.includes("KinematicCharacterController2D") && physText.includes("move_and_slide"),
        "Implement KinematicCharacterController2D with move_and_slide in aetheria-physics",
      ),
      check(
        "core2.joint_motors_limits",
        "JointMotorDesc + set_joint_motor + motor snapshot parity in aetheria-physics",
        5.0,
        physText.includes("JointMotorDesc") && physText.includes("fn set_joint_motor"),
        "Implement JointMotorDesc and set_joint_motor in aetheria-physics",
      ),
      check(
        "core2.hierarchy_blueprint",
        "Opt-in propagate_scene_hierarchy + SceneHierarchy wired into sim/blueprint",
        5.0,
        (simText.includes("propagate_scene_hierarchy") || blueprintText.includes("propagate_scene_hierarchy")) &&
          blueprintText.includes("SceneHierarchy"),
        "Wire opt-in propagate_scene_hierarchy + SceneHierarchy in aetheria-sim / aetheria-blueprint",
      ),
    ];

    const p3V2Checks = [
      check(
        "pres2.normal2d_lighting_parity",
        "NormalPointLight2D diffuse/specular shading parity across wgpu_backend & webgpuPresenter",
        6.0,
        renderText.includes("NormalPointLight2D") && viewerText.includes("NormalPointLight2D"),
        "Implement NormalPointLight2D shading parity in aetheria-render and viewer/src/engine/webgpuPresenter",
      ),
      check(
        "pres2.tilemap_batcher",
        "TilemapBatcher + cull_tile_chunks chunk culling & atlas batching in aetheria-render",
        5.0,
        renderText.includes("TilemapBatcher") && renderText.includes("cull_tile_chunks"),
        "Implement TilemapBatcher and cull_tile_chunks in aetheria-render",
      ),
      check(
        "pres2.camera_framing",
        "CameraRig::frame_targets + screen_to_world / world_to_screen in aetheria-render",
        4.0,
        renderText.includes("fn frame_targets") &&
          renderText.includes("fn screen_to_world") &&
          renderText.includes("fn world_to_screen"),
        "Implement frame_targets, screen_to_world, and world_to_screen on CameraRig",
      ),
      check(
        "pres2.audio_priority_occlusion",
        "VoicePriority voice stealing + occlusion filter parity in aetheria-audio & webAudioBackend",
        5.0,
        audioText.includes("VoicePriority") && audioText.includes("occlusion") && viewerText.includes("occlusion"),
        "Implement VoicePriority and occlusion filter parity in aetheria-audio and viewer",
      ),
    ];

    const p4V2Checks = [
      check(
        "ai2.causal_tick_trace",
        "CausalTrace / TickTraceReport + world.trace protocol/CLI/MCP command",
        7.0,
        simText.includes("CausalTrace") && simText.includes("TickTraceReport") && protoText.includes("world.trace"),
        "Implement CausalTrace, TickTraceReport, and world.trace across sim/protocol/cli",
      ),
      check(
        "ai2.spatial_nav_perception",
        "Tier-0 SpatialNavHint + compute_spatial_nav_hints in aetheria-perception",
        6.0,
        percText.includes("SpatialNavHint") && percText.includes("compute_spatial_nav_hints"),
        "Implement SpatialNavHint and compute_spatial_nav_hints in aetheria-perception",
      ),
      check(
        "ai2.invariant_bisector",
        "bisect_first_violation + BisectReport divergence bisector in aetheria-verify",
        6.0,
        verifyText.includes("bisect_first_violation") && verifyText.includes("BisectReport"),
        "Implement bisect_first_violation and BisectReport in aetheria-verify",
      ),
      check(
        "ai2.mcp_batch_atomic",
        "world.batch + BatchCommandResult atomic multi-command transaction & dry-run",
        6.0,
        protoText.includes("world.batch") && protoText.includes("BatchCommandResult"),
        "Implement world.batch and BatchCommandResult in aetheria-protocol",
      ),
    ];

    const p5V2Checks = [
      check(
        "xtarget2.wit_queries_events",
        "WIT query_raycast / query_shapecast / read_bus_events parity in script & viewer",
        5.0,
        scriptText.includes("query_raycast") &&
          scriptText.includes("query_shapecast") &&
          scriptText.includes("read_bus_events") &&
          viewerText.includes("query_shapecast"),
        "Implement query_raycast, query_shapecast, and read_bus_events across aetheria-script and viewer",
      ),
      check(
        "xtarget2.net_telemetry",
        "NetTelemetry + frame_checksum_delta in aetheria-net",
        5.0,
        netText.includes("NetTelemetry") && netText.includes("frame_checksum_delta"),
        "Implement NetTelemetry and frame_checksum_delta in aetheria-net",
      ),
    ];

    const p6V2Checks = [
      check(
        "ci2.wasm_budget_gate",
        "Deterministic MAX_WASM_GZIP_BYTES budget gate + justfile wasm-budget recipe",
        5.0,
        verifyWasmText.includes("MAX_WASM_GZIP_BYTES") && justText.includes("wasm-budget"),
        "Add MAX_WASM_GZIP_BYTES check to scripts/verify_wasm_determinism.mjs and wasm-budget to justfile",
      ),
      check(
        "ci2.rubric_v2_docs",
        "Rubric v2 docs & protocol-and-cli.md synced with world.trace and world.batch",
        5.0,
        docsRubric.includes("Rubric v2") && protoDocs.includes("world.trace") && protoDocs.includes("world.batch"),
        "Update docs/hill-climb/rubric.md (Rubric v2) and docs/specs/protocol-and-cli.md (world.trace, world.batch)",
      ),
    ];

    pillars = [
      { id: 1, name: "Strict <= 600 LOC Modularity & Doc Hygiene", max: 15.0, checks: p1V2Checks },
      { id: 2, name: "Modern 2D Engine Architecture", max: 20.0, checks: p2V2Checks },
      { id: 3, name: "Modern 2D Presentation, Lighting & Audio", max: 20.0, checks: p3V2Checks },
      { id: 4, name: "AI-Native Superpowers & Agent Ergonomics", max: 25.0, checks: p4V2Checks },
      { id: 5, name: "Cross-Target Determinism & Netcode", max: 10.0, checks: p5V2Checks },
      { id: 6, name: "Continuous Verification & Docs Sync", max: 10.0, checks: p6V2Checks },
    ].map((p) => ({
      ...p,
      earned: round2(p.checks.reduce((acc, c) => acc + c.earned, 0)),
    }));
  } else {
    pillars = [
      { id: 1, name: "Codebase Elegance & Project QA", max: 20.0, checks: p1Checks },
      { id: 2, name: "Core Engine Architecture & Modern Primitives", max: 20.0, checks: p2Checks },
      { id: 3, name: "Modern 2D Presentation, Audio & UI Engine", max: 20.0, checks: p3Checks },
      { id: 4, name: "AI-Native Superpowers & Agent Ergonomics", max: 20.0, checks: p4Checks },
      { id: 5, name: "Cross-Target Scripting, Rollback Netcode & Packaging", max: 10.0, checks: p5Checks },
      { id: 6, name: "CI, Verification Hygiene & Documentation Accuracy", max: 10.0, checks: p6Checks },
    ].map((p) => ({
      ...p,
      earned: round2(p.checks.reduce((acc, c) => acc + c.earned, 0)),
    }));
  }

  const totalEarned = round2(pillars.reduce((acc, p) => acc + p.earned, 0));
  const totalMax = round2(pillars.reduce((acc, p) => acc + p.max, 0));

  // Build ranked next-spin improvement queue (largest point upside first)
  const nextQueue = [];
  for (const p of pillars) {
    for (const c of p.checks) {
      const gap = round2(c.points - c.earned);
      if (gap > 0) {
        nextQueue.push({
          pillar: p.id,
          id: c.id,
          gap,
          label: c.label,
          hint: c.hint,
        });
      }
    }
  }
  nextQueue.sort((a, b) => b.gap - a.gap || a.pillar - b.pillar || a.id.localeCompare(b.id));

  return {
    rubricVersion,
    timestamp: new Date().toISOString(),
    score: totalEarned,
    maxScore: totalMax,
    pillars,
    qa: {
      totalProdFiles: prodFiles.length,
      overTargetCount: overTargetFiles.length,
      overWarnCount: overWarnFiles.length,
      severeCount: severeFiles.length,
      excessLoc,
      worstFile: prodFiles[0] ?? null,
      singleFileMonolithCrates,
      boundaryViolations,
      unusedWsDeps,
      topFiles: prodFiles.slice(0, 15),
    },
    nextQueue: nextQueue.slice(0, 10),
  };
}

function renderScorecardText(report) {
  const lines = [];
  lines.push(`Aetheria Hill-Climb Scorecard (Rubric v${report.rubricVersion}): ${report.score.toFixed(2)} / ${report.maxScore.toFixed(2)}`);
  lines.push("=".repeat(64));
  for (const p of report.pillars) {
    lines.push(`  P${p.id}. ${p.name.padEnd(50)} ${p.earned.toFixed(2).padStart(5)} / ${p.max.toFixed(2)}`);
  }
  lines.push("-".repeat(64));
  lines.push(
    `Project QA: ${report.qa.totalProdFiles} prod files | >1000 LOC: ${report.qa.severeCount} | >800 LOC: ${report.qa.overWarnCount} | excess>800: ${report.qa.excessLoc} | boundary violations: ${report.qa.boundaryViolations.length} | unused ws deps: ${report.qa.unusedWsDeps.length}`,
  );
  if (report.qa.worstFile) {
    lines.push(`Worst file: ${report.qa.worstFile.path} (${report.qa.worstFile.loc} LOC)`);
  }
  lines.push("");
  lines.push("Top 15 Largest Production Files:");
  for (const f of report.qa.topFiles) {
    const tag = f.loc > SEVERE_LOC ? "SEVERE" : f.loc > WARN_LOC ? "VIOL  " : f.loc > TARGET_LOC ? "WARN  " : "OK    ";
    lines.push(`  [${tag}] ${String(f.loc).padStart(5)}  ${f.path}`);
  }
  const incomplete = report.pillars.flatMap((p) => p.checks.filter((c) => !c.pass).map((c) => ({ p: p.id, ...c })));
  lines.push("");
  lines.push(`Incomplete Rubric Checks (${incomplete.length}):`);
  for (const c of incomplete) {
    lines.push(`  [P${c.p}] ${c.id.padEnd(30)} ${c.earned.toFixed(2)}/${c.points.toFixed(2)}  ${c.label}`);
  }
  lines.push("");
  lines.push("Top 5 Ranked Next-Spin Opportunities:");
  for (const item of report.nextQueue.slice(0, 5)) {
    lines.push(`  (+${item.gap.toFixed(2)} pts) [P${item.pillar}] ${item.id}: ${item.hint}`);
  }
  return lines.join("\n");
}

function renderSpinMarkdown(spinNum, summary, report, prevEntry) {
  const title =
    spinNum === 0
      ? "Spin 0 — Baseline"
      : !prevEntry
        ? `Spin ${spinNum} — Rubric v${report.rubricVersion} Baseline`
        : `Spin ${spinNum}`;
  const deltaStr = prevEntry ? `${(report.score - prevEntry.score >= 0 ? "+" : "")}${(report.score - prevEntry.score).toFixed(2)}` : "baseline";
  const lines = [];
  lines.push(`# ${title}`);
  lines.push("");
  lines.push(`- **Rubric Version:** \`v${report.rubricVersion}\``);
  lines.push(`- **Recorded:** \`${report.timestamp}\``);
  lines.push(`- **Score:** **${report.score.toFixed(2)} / ${report.maxScore.toFixed(2)}** (${deltaStr})`);
  lines.push(`- **Summary:** ${summary}`);
  lines.push("");
  lines.push("## Pillar Breakdown");
  lines.push("");
  lines.push("| Pillar | Score | Max | Delta |");
  lines.push("| :--- | ---: | ---: | ---: |");
  for (const p of report.pillars) {
    const prevP = prevEntry?.pillars?.find((x) => x.id === p.id);
    const d = prevP ? `${p.earned - prevP.earned >= 0 ? "+" : ""}${(p.earned - prevP.earned).toFixed(2)}` : "—";
    lines.push(`| P${p.id}. ${p.name} | ${p.earned.toFixed(2)} | ${p.max.toFixed(2)} | ${d} |`);
  }
  lines.push("");
  lines.push("## Project QA Snapshot");
  lines.push("");
  lines.push(`- Production files scanned: **${report.qa.totalProdFiles}**`);
  lines.push(`- Files above target (\`> ${TARGET_LOC}\` LOC): **${report.qa.overTargetCount}**`);
  lines.push(`- Severe monoliths (\`> ${SEVERE_LOC}\` LOC): **${report.qa.severeCount}**`);
  lines.push(`- Violations (\`> ${WARN_LOC}\` LOC): **${report.qa.overWarnCount}**`);
  lines.push(`- Excess LOC above ${WARN_LOC}: **${report.qa.excessLoc}**`);
  lines.push(`- Single-file monolith crates: **${report.qa.singleFileMonolithCrates.length}**`);
  lines.push(`- Dependency boundary violations: **${report.qa.boundaryViolations.length}**`);
  lines.push(`- Unused workspace dependencies: **${report.qa.unusedWsDeps.length}**`);
  if (report.qa.worstFile) {
    lines.push(`- Worst file: \`${report.qa.worstFile.path}\` (${report.qa.worstFile.loc} LOC)`);
  }
  lines.push("");
  lines.push("## Top Ranked Next-Spin Queue");
  lines.push("");
  for (const item of report.nextQueue.slice(0, 6)) {
    lines.push(`- **+${item.gap.toFixed(2)} pts** \`[P${item.pillar}] ${item.id}\` — ${item.hint}`);
  }
  lines.push("");
  return lines.join("\n");
}

function readLedger() {
  const ledgerPath = path.join(ROOT, "docs", "hill-climb", "ledger.json");
  let ledger = { rubric_version: 1, max_score: 100.0, spins: [] };
  if (fs.existsSync(ledgerPath)) {
    ledger = JSON.parse(fs.readFileSync(ledgerPath, "utf8"));
  }
  if (!Array.isArray(ledger.spins)) {
    ledger.spins = [];
  }
  return ledger;
}

function entryRubricVersion(entry) {
  return typeof entry?.rubricVersion === "number" ? entry.rubricVersion : 1;
}

function recordEntry(spinNum, summary, report, rubricVersion = 1, ledgerRubricVersion = null) {
  const hcDir = path.join(ROOT, "docs", "hill-climb");
  const spinsDir = path.join(hcDir, "spins");
  fs.mkdirSync(spinsDir, { recursive: true });

  const ledgerPath = path.join(hcDir, "ledger.json");
  const ledger = readLedger();
  if (ledgerRubricVersion !== null) {
    ledger.rubric_version = ledgerRubricVersion;
  }
  const filtered = ledger.spins.filter((s) => s.spin !== spinNum);
  const sameRubricPrev = filtered
    .filter((s) => entryRubricVersion(s) === rubricVersion && s.spin < spinNum)
    .sort((a, b) => a.spin - b.spin);
  const refPrev = spinNum === 0 ? null : sameRubricPrev.length > 0 ? sameRubricPrev[sameRubricPrev.length - 1] : null;

  const entry = {
    spin: spinNum,
    rubricVersion,
    timestamp: report.timestamp,
    summary,
    score: report.score,
    maxScore: report.maxScore,
    delta: refPrev ? round2(report.score - refPrev.score) : 0.0,
    pillars: report.pillars.map((p) => ({ id: p.id, name: p.name, earned: p.earned, max: p.max })),
    qa: {
      totalProdFiles: report.qa.totalProdFiles,
      overTargetCount: report.qa.overTargetCount,
      severeCount: report.qa.severeCount,
      overWarnCount: report.qa.overWarnCount,
      excessLoc: report.qa.excessLoc,
      singleFileMonolithCount: report.qa.singleFileMonolithCrates.length,
      boundaryViolationCount: report.qa.boundaryViolations.length,
      unusedWsDepCount: report.qa.unusedWsDeps.length,
      worstFile: report.qa.worstFile,
    },
  };

  filtered.push(entry);
  filtered.sort((a, b) => a.spin - b.spin);
  ledger.spins = filtered;
  fs.writeFileSync(ledgerPath, `${JSON.stringify(ledger, null, 2)}\n`, "utf8");

  const pad = String(spinNum).padStart(2, "0");
  const mdName = spinNum === 0 ? "spin-00-baseline.md" : `spin-${pad}.md`;
  fs.writeFileSync(path.join(spinsDir, mdName), renderSpinMarkdown(spinNum, summary, report, refPrev), "utf8");
  return { ledgerPath: rel(ledgerPath), spinPath: rel(path.join(spinsDir, mdName)) };
}

function main() {
  const args = process.argv.slice(2);
  const asJson = args.includes("--json");
  const strictBoundaries = args.includes("--strict-boundaries");
  const recordBaseline = args.includes("--record-baseline");
  const promoteV2 = args.includes("--promote-v2");

  const ledger = readLedger();
  const rubricIdx = args.indexOf("--rubric");
  let rubricVersion = typeof ledger.rubric_version === "number" ? ledger.rubric_version : 1;
  if (rubricIdx >= 0) {
    const rawRubric = args[rubricIdx + 1];
    const parsed = Number.parseInt(rawRubric, 10);
    if ((parsed !== 1 && parsed !== 2) || String(parsed) !== String(rawRubric)) {
      console.error(`Invalid --rubric value: ${rawRubric ?? "(missing)"}. Expected 1 or 2.`);
      process.exit(1);
    }
    rubricVersion = parsed;
  }

  const spinIdx = args.indexOf("--record-spin");
  const recordSpin = spinIdx >= 0 ? Number.parseInt(args[spinIdx + 1], 10) : null;
  const summaryIdx = args.indexOf("--summary");
  const summary = summaryIdx >= 0 ? (args[summaryIdx + 1] ?? "") : "";

  if (promoteV2) {
    if (ledger.rubric_version === 2 || ledger.spins.some((s) => entryRubricVersion(s) === 2)) {
      console.error("PROMOTE V2 REFUSED: ledger is already at Rubric v2.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    if (
      round2(v1Report.score) !== 100.0 ||
      v1Report.qa.boundaryViolations.length > 0 ||
      v1Report.qa.unusedWsDeps.length > 0
    ) {
      console.error(
        `PROMOTE V2 REFUSED: Rubric v1 score must equal 100.00 (currently ${v1Report.score.toFixed(2)} / 100.00).`,
      );
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(2);
    const out = recordEntry(
      nextSpin,
      summary || `Spin ${nextSpin}: promote Rubric v2 baseline`,
      report,
      2,
      2,
    );
    console.log(`Promoted to Rubric v2 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    if (asJson) {
      console.log(JSON.stringify(report, null, 2));
    } else {
      console.log(renderScorecardText(report));
    }
    if (strictBoundaries && (report.qa.boundaryViolations.length > 0 || report.qa.unusedWsDeps.length > 0)) {
      console.error("STRICT BOUNDARY CHECK FAILED");
      process.exit(1);
    }
    return;
  }

  const report = auditRepository(rubricVersion);

  if (recordBaseline) {
    const out = recordEntry(0, "Spin 0 baseline audit before autonomous hill-climbing", report, rubricVersion);
    console.log(`Recorded baseline: ${out.ledgerPath}, ${out.spinPath}`);
  } else if (recordSpin !== null && Number.isFinite(recordSpin)) {
    const out = recordEntry(recordSpin, summary || `Spin ${recordSpin}`, report, rubricVersion);
    console.log(`Recorded spin ${recordSpin}: ${out.ledgerPath}, ${out.spinPath}`);
  }

  if (asJson) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    console.log(renderScorecardText(report));
  }

  if (strictBoundaries && (report.qa.boundaryViolations.length > 0 || report.qa.unusedWsDeps.length > 0)) {
    console.error("STRICT BOUNDARY CHECK FAILED");
    process.exit(1);
  }
}

main();
