import fs from "node:fs";
import path from "node:path";
import {
  FORBIDDEN_SIM_DEPS,
  ROOT,
  SEVERE_LOC,
  SIM_CRATES,
  TARGET_LOC,
  WARN_LOC,
} from "./constants.mjs";

export function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, "/");
}

export function readText(relPath) {
  const full = path.join(ROOT, relPath);
  if (!fs.existsSync(full)) return "";
  return fs.readFileSync(full, "utf8");
}

export function exists(relPath) {
  return fs.existsSync(path.join(ROOT, relPath));
}

export function hasRustModule(relBaseNoExt) {
  return exists(`${relBaseNoExt}.rs`) || exists(`${relBaseNoExt}/mod.rs`);
}

export function hasTsModule(relBaseNoExt) {
  return exists(`${relBaseNoExt}.ts`) || exists(`${relBaseNoExt}/index.ts`);
}

export function round2(n) {
  return Math.round(n * 100) / 100;
}

export function check(id, label, points, pass, hint) {
  return { id, label, points, earned: pass ? points : 0, pass, hint };
}

export function countLines(text) {
  if (!text.length) return 0;
  let count = 0;
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 10) count++;
  }
  return text.charCodeAt(text.length - 1) === 10 ? count : count + 1;
}

export function walkFiles(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  const entries = fs
    .readdirSync(dir, { withFileTypes: true })
    .sort((a, b) => a.name.localeCompare(b.name));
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

export function isProdSource(name, ext) {
  if (ext === ".rs") {
    return name !== "tests.rs" && !name.startsWith("tests_");
  }
  if (ext === ".ts" || ext === ".tsx") {
    return !name.endsWith(".test.ts") && !name.endsWith(".test.tsx");
  }
  return false;
}

export function collectCrateDirs() {
  const cratesDir = path.join(ROOT, "crates");
  if (!fs.existsSync(cratesDir)) return [];
  return fs
    .readdirSync(cratesDir, { withFileTypes: true })
    .filter((d) => d.isDirectory() && fs.existsSync(path.join(cratesDir, d.name, "Cargo.toml")))
    .map((d) => d.name)
    .sort();
}

export function parseTomlSectionKeys(tomlText, sectionHeader) {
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

export function parseMemberDepNames(cargoTomlText) {
  const sections = ["[dependencies]", "[dev-dependencies]", "[build-dependencies]"];
  const deps = new Set();
  for (const sec of sections) {
    for (const k of parseTomlSectionKeys(cargoTomlText, sec)) {
      deps.add(k);
    }
  }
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

export function searchDirText(relDir, exts) {
  const abs = path.join(ROOT, relDir);
  if (!fs.existsSync(abs)) return "";
  const files = walkFiles(abs, (_full, name) => exts.some((e) => name.endsWith(e)));
  return files.map((f) => fs.readFileSync(f, "utf8")).join("\n");
}

export function searchProdDirText(relDir, exts) {
  const abs = path.join(ROOT, relDir);
  if (!fs.existsSync(abs)) return "";
  const files = walkFiles(
    abs,
    (_full, name) => exts.some((e) => name.endsWith(e)) && isProdSource(name, path.extname(name)),
  );
  return files.map((f) => fs.readFileSync(f, "utf8")).join("\n");
}

export function scanRepository() {
  const crates = collectCrateDirs();
  const prodFiles = [];

  for (const crate of crates) {
    const srcDir = path.join(ROOT, "crates", crate, "src");
    const rsFiles = walkFiles(srcDir, (_f, name) => name.endsWith(".rs") && isProdSource(name, ".rs"));
    for (const f of rsFiles) {
      prodFiles.push({ path: rel(f), crate, loc: countLines(fs.readFileSync(f, "utf8")) });
    }
  }

  const viewerSrc = path.join(ROOT, "viewer", "src");
  const viewerFiles = walkFiles(
    viewerSrc,
    (_f, name) =>
      (name.endsWith(".ts") || name.endsWith(".tsx")) &&
      isProdSource(name, name.endsWith(".tsx") ? ".tsx" : ".ts"),
  );
  for (const f of viewerFiles) {
    prodFiles.push({ path: rel(f), crate: "viewer", loc: countLines(fs.readFileSync(f, "utf8")) });
  }
  prodFiles.sort((a, b) => b.loc - a.loc || a.path.localeCompare(b.path));

  const scriptsDir = path.join(ROOT, "scripts");
  const scriptFiles = walkFiles(scriptsDir, (_f, name) => name.endsWith(".mjs")).map((f) => ({
    path: rel(f),
    crate: "scripts",
    loc: countLines(fs.readFileSync(f, "utf8")),
  }));
  scriptFiles.sort((a, b) => b.loc - a.loc || a.path.localeCompare(b.path));

  const severeFiles = prodFiles.filter((f) => f.loc > SEVERE_LOC);
  const overWarnFiles = prodFiles.filter((f) => f.loc > WARN_LOC);
  const overTargetFiles = prodFiles.filter((f) => f.loc > TARGET_LOC);
  const scriptsOverTarget = scriptFiles.filter((f) => f.loc > TARGET_LOC);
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

  const wsDeps = parseTomlSectionKeys(readText("Cargo.toml"), "[workspace.dependencies]");
  const referencedDeps = new Set();
  for (const crate of crates) {
    for (const d of parseMemberDepNames(readText(`crates/${crate}/Cargo.toml`))) {
      referencedDeps.add(d);
    }
  }
  const unusedWsDeps = wsDeps.filter((d) => !referencedDeps.has(d));

  const cratesMissingDocs = crates.filter((crate) => {
    const libRel = `crates/${crate}/src/lib.rs`;
    return exists(libRel) && !/^\s*\/\/!/m.test(readText(libRel));
  });

  const text = {
    ecs: searchDirText("crates/aetheria-ecs/src", [".rs"]),
    phys: searchDirText("crates/aetheria-physics/src", [".rs"]),
    gameplay: searchDirText("crates/aetheria-gameplay/src", [".rs"]),
    blueprint: searchDirText("crates/aetheria-blueprint/src", [".rs"]),
    blueprintTests: searchDirText("crates/aetheria-blueprint/tests", [".rs"]),
    sim: searchDirText("crates/aetheria-sim/src", [".rs"]),
    spec: searchDirText("crates/aetheria-spec/src", [".rs"]),
    script: searchDirText("crates/aetheria-script/src", [".rs"]),
    render: searchDirText("crates/aetheria-render/src", [".rs"]),
    audio: searchDirText("crates/aetheria-audio/src", [".rs"]),
    ui: searchDirText("crates/aetheria-ui/src", [".rs"]),
    player: searchDirText("crates/aetheria-player/src", [".rs"]),
    perc: searchDirText("crates/aetheria-perception/src", [".rs"]),
    verify: searchDirText("crates/aetheria-verify/src", [".rs"]),
    proto: searchDirText("crates/aetheria-protocol/src", [".rs"]),
    cli: searchDirText("crates/aetheria-cli/src", [".rs"]),
    net: searchDirText("crates/aetheria-net/src", [".rs"]),
    wasm: searchDirText("crates/aetheria-wasm/src", [".rs"]),
    viewer: searchDirText("viewer/src", [".ts", ".tsx"]),
    cargoCfg: readText(".cargo/config.toml"),
    ci: readText(".github/workflows/ci.yml"),
    just: readText("justfile"),
    docsReadme: readText("docs/README.md"),
    docsRubric: readText("docs/hill-climb/rubric.md"),
    protoDocs: readText("docs/specs/protocol-and-cli.md"),
    verifyWasm: readText("scripts/verify_wasm_determinism.mjs"),
    verifyWebBundleBoot: readText("scripts/verify_web_bundle_boot.mjs"),
    verifyDesktopBundle: readText("scripts/verify_desktop_bundle.mjs"),
    rootCargoToml: readText("Cargo.toml"),
    wasmCargoToml: readText("crates/aetheria-wasm/Cargo.toml"),
    guestSdk: searchProdDirText("crates/aetheria-guest-sdk/src", [".rs"]),
    renderWgpuProd: searchProdDirText("crates/aetheria-render/src/wgpu_backend", [".rs"]),
    renderSceneProd: searchProdDirText("crates/aetheria-render/src/scene", [".rs"]),
    renderTests: searchDirText("crates/aetheria-render/tests", [".rs"]),
    renderGpuBenchTest: readText("crates/aetheria-render/tests/gpu_bench.rs"),
    viewerPresenterProd: searchProdDirText("viewer/src/engine/webgpuPresenter", [".ts", ".tsx"]),
    viewerPresenterPack: readText("viewer/src/engine/webgpuPresenter/packScene.ts"),
    viewerPresenterCore: readText("viewer/src/engine/webgpuPresenter/presenter.ts"),
    viewerComponentsProd: searchProdDirText("viewer/src/components", [".ts", ".tsx"]),
    viewerDaemonClient: readText("viewer/src/engine/daemonClient.ts"),
    viewerTests: searchDirText("viewer/src/engine/__tests__", [".ts", ".tsx"]),
    viewerWebrtcSoakTest: readText("viewer/src/engine/__tests__/webrtcSoak.test.ts"),
    playerRuntimeProd: searchProdDirText("crates/aetheria-player/src/runtime", [".rs"]),
    simProd: searchProdDirText("crates/aetheria-sim/src", [".rs"]),
    simAppProd: readText("crates/aetheria-sim/src/app.rs"),
    simTests: searchDirText("crates/aetheria-sim/tests", [".rs"]),
    physProd: searchProdDirText("crates/aetheria-physics/src", [".rs"]),
    physRapierProd: searchProdDirText("crates/aetheria-physics/src/rapier2d_backend", [".rs"]),
    physTests: searchDirText("crates/aetheria-physics/tests", [".rs"]),
    gameplayProd: searchProdDirText("crates/aetheria-gameplay/src", [".rs"]),
    gameplayTests: searchDirText("crates/aetheria-gameplay/tests", [".rs"]),
    specProd: searchProdDirText("crates/aetheria-spec/src", [".rs"]),
    specTests: searchDirText("crates/aetheria-spec/tests", [".rs"]),
    renderProd: searchProdDirText("crates/aetheria-render/src", [".rs"]),
    scriptProd: searchProdDirText("crates/aetheria-script/src", [".rs"]),
    audioProd: searchProdDirText("crates/aetheria-audio/src", [".rs"]),
    audioTests: searchDirText("crates/aetheria-audio/tests", [".rs"]),
    uiProd: searchProdDirText("crates/aetheria-ui/src", [".rs"]),
    uiTests: [
      searchDirText("crates/aetheria-ui/tests", [".rs"]),
      readText("crates/aetheria-ui/src/tests.rs"),
      readText("crates/aetheria-ui/src/tests_rich.rs"),
    ].join("\n"),
    cliProd: searchProdDirText("crates/aetheria-cli/src", [".rs"]),
    cliTests: searchDirText("crates/aetheria-cli/tests", [".rs"]),
    cliBuildWebBundleTest: readText("crates/aetheria-cli/tests/build_web_bundle.rs"),
    verifyProd: searchProdDirText("crates/aetheria-verify/src", [".rs"]),
    verifyTests: searchDirText("crates/aetheria-verify/tests", [".rs"]),
    protoProd: searchProdDirText("crates/aetheria-protocol/src", [".rs"]),
    protocolTests: searchDirText("crates/aetheria-protocol/tests", [".rs"]),
    buildPackageProd: readText("crates/aetheria-protocol/src/h6_h7/build_package.rs"),
    netTests: searchDirText("crates/aetheria-net/tests", [".rs"]),
    netProd: searchProdDirText("crates/aetheria-net/src", [".rs"]),
    netUdpWebrtcSoakTest: readText("crates/aetheria-net/tests/udp_webrtc_soak.rs"),
    percProd: searchProdDirText("crates/aetheria-perception/src", [".rs"]),
    percTests: searchDirText("crates/aetheria-perception/tests", [".rs"]),
    wasmProd: searchProdDirText("crates/aetheria-wasm/src", [".rs"]),
    blueprintPerfBudgetTest: readText("crates/aetheria-blueprint/tests/perf_budget.rs"),
  };

  return {
    crates,
    prodFiles,
    scriptFiles,
    scriptsOverTarget,
    severeFiles,
    overWarnFiles,
    overTargetFiles,
    excessLoc,
    singleFileMonolithCrates,
    boundaryViolations,
    unusedWsDeps,
    cratesMissingDocs,
    text,
  };
}
