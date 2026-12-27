#!/usr/bin/env node
// Verifies a packaged Aetheria desktop bundle: `release_manifest.json`, canonical
// `assets.apkg` header/BLAKE3 footer integrity, and deterministic launcher artifact.

import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { blake3Hex } from "./blake3.mjs";
import {
  REPO_ROOT,
  assert,
  locatePackagerBinary,
  parseArgs,
  printUsage,
  rel,
  runChecked,
  verifyApkgBytes,
} from "./web_bundle_harness.mjs";

const TARGETS = ["macos", "linux", "windows"];

function usage() {
  printUsage([
    "Usage: node scripts/verify_desktop_bundle.mjs [options]",
    "",
    "Options:",
    "  --bundle <dir>   Verify an existing desktop bundle directory",
    "  --target <t>     Target when packaging fresh: macos (default), linux, windows",
    "  --out <dir>      Output directory for a fresh desktop bundle",
    "  --cli <path>     Explicit `aetheria` CLI binary for fresh packaging",
    "  --help           Show this help",
    "",
    "Without --bundle the script packages via target/debug/aetheria (or cargo run offline).",
  ]);
}

function expectedLauncherName(target) {
  return target === "windows" ? "launcher.cmd" : "launcher.sh";
}

function packageDesktopBundle(opts, bundleDir) {
  const cli = opts.cli;
  if (cli) {
    assert(existsSync(cli), `--cli not found: ${cli}`);
  }
  const bin = cli ?? locatePackagerBinary();
  const buildArgs = [
    "--json",
    "--quiet",
    "build",
    "--target",
    opts.target ?? "macos",
    "--profile",
    "release",
    "--out",
    bundleDir,
  ];
  let res;
  if (bin) {
    console.log(`Packaging ${opts.target} with ${rel(bin)} (offline)...`);
    res = runChecked(bin, buildArgs, "aetheria build");
  } else {
    console.log("Packager binary not found; running cargo run --offline...");
    res = runChecked(
      "cargo",
      ["run", "--offline", "--quiet", "--bin", "aetheria", "--", ...buildArgs],
      "cargo run aetheria build",
    );
  }
  const lines = (res.stdout || "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.startsWith("{"));
  assert(lines.length > 0, "CLI build did not emit a JSON result on stdout");
  return JSON.parse(lines[lines.length - 1]);
}

function verifyDesktopBundle(bundleDir, target, cliResult) {
  assert(existsSync(bundleDir), `bundle directory not found: ${bundleDir}`);
  assert(statSync(bundleDir).isDirectory(), `bundle path is not a directory: ${bundleDir}`);

  const manifestPath = join(bundleDir, "release_manifest.json");
  const apkgPath = join(bundleDir, "assets.apkg");
  assert(existsSync(manifestPath), "missing bundle file: release_manifest.json");
  assert(statSync(manifestPath).size > 0, "empty bundle file: release_manifest.json");
  assert(existsSync(apkgPath), "missing bundle file: assets.apkg");
  assert(statSync(apkgPath).size > 0, "empty bundle file: assets.apkg");

  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  assert(manifest && typeof manifest === "object", "manifest must be an object");
  assert(manifest.target === target, `manifest.target expected ${target}, got ${manifest.target}`);
  assert(manifest.profile === "release", `manifest.profile expected release, got ${manifest.profile}`);
  assert(
    manifest.asset_hashes && typeof manifest.asset_hashes === "object",
    "manifest.asset_hashes missing",
  );
  assert(
    typeof manifest.spec_hash === "string" && manifest.spec_hash.length > 0,
    "manifest.spec_hash missing",
  );

  // --- assets.apkg header + real BLAKE3 footer integrity ---
  const apkg = readFileSync(apkgPath);
  const apkgInfo = verifyApkgBytes(apkg);
  const manifestApkgHash = manifest.asset_hashes["assets.apkg"];
  assert(
    typeof manifestApkgHash === "string" && /^[0-9a-f]{64}$/.test(manifestApkgHash),
    "manifest.asset_hashes[assets.apkg] must be 64-char lowercase hex",
  );
  assert(
    manifestApkgHash === apkgInfo.fileHash,
    `manifest assets.apkg hash mismatch (manifest=${manifestApkgHash}, computed=${apkgInfo.fileHash})`,
  );

  // --- Launcher artifact ---
  const expectedLauncher = expectedLauncherName(target);
  if (manifest.launcher_file !== undefined) {
    assert(
      manifest.launcher_file === expectedLauncher,
      `manifest.launcher_file expected ${expectedLauncher}, got ${manifest.launcher_file}`,
    );
  }
  const launcherKey = Object.keys(manifest.asset_hashes).find((key) =>
    key.startsWith("launcher."),
  );
  assert(
    launcherKey === expectedLauncher,
    `manifest.asset_hashes must contain ${expectedLauncher} (found ${launcherKey ?? "none"})`,
  );
  const manifestLauncherHash = manifest.asset_hashes[expectedLauncher];
  assert(
    typeof manifestLauncherHash === "string" && /^[0-9a-f]{64}$/.test(manifestLauncherHash),
    `manifest.asset_hashes[${expectedLauncher}] must be 64-char lowercase hex`,
  );
  const launcherPath = join(bundleDir, expectedLauncher);
  assert(existsSync(launcherPath), `missing launcher file: ${expectedLauncher}`);
  const launcherBytes = readFileSync(launcherPath);
  assert(launcherBytes.length > 0, `empty launcher file: ${expectedLauncher}`);
  const computedLauncherHash = blake3Hex(launcherBytes);
  assert(
    manifestLauncherHash === computedLauncherHash,
    `manifest ${expectedLauncher} hash mismatch (manifest=${manifestLauncherHash}, computed=${computedLauncherHash})`,
  );
  let launcherText;
  try {
    launcherText = new TextDecoder("utf-8", { fatal: true }).decode(launcherBytes);
  } catch (err) {
    throw new Error(`launcher ${expectedLauncher} is not valid UTF-8: ${err.message}`);
  }
  assert(launcherText.includes("assets.apkg"), "launcher must reference assets.apkg");
  assert(
    launcherText.includes("release_manifest.json"),
    "launcher must reference release_manifest.json",
  );
  if (target === "windows") {
    assert(launcherText.startsWith("@echo off\r\n"), "windows launcher must start with @echo off");
    assert(launcherText.includes("setlocal"), "windows launcher missing setlocal");
  } else {
    assert(launcherText.startsWith("#!/bin/sh\n"), `${target} launcher must start with #!/bin/sh`);
    assert(launcherText.includes("set -eu"), `${target} launcher missing set -eu`);
  }
  const launcherLines = launcherText.split(/\r?\n/).filter((line) => line.length > 0);
  assert(launcherLines.length >= 8, `launcher seems truncated (${launcherLines.length} lines)`);

  // --- CLI JSON result cross-check when captured ---
  if (cliResult) {
    assert(cliResult.target === target, `CLI result target expected ${target}, got ${cliResult.target}`);
    assert(
      Array.isArray(cliResult.files_written) &&
        cliResult.files_written.includes(expectedLauncher),
      `CLI files_written must include ${expectedLauncher}`,
    );
    assert(
      cliResult.files_written.includes("assets.apkg") &&
        cliResult.files_written.includes("release_manifest.json"),
      "CLI files_written must include assets.apkg and release_manifest.json",
    );
  }

  return {
    manifest,
    apkgBytes: apkg.length,
    entries: apkgInfo.entries,
    blobs: apkgInfo.blobs,
    footerHash: apkgInfo.bodyHash,
    fileHash: apkgInfo.fileHash,
    launcherFile: expectedLauncher,
    launcherBytes: launcherBytes.length,
    launcherHash: computedLauncherHash,
  };
}

async function main(argv = process.argv.slice(2)) {
  const opts = parseArgs(argv, {
    bundle: "path",
    target: "string",
    out: "path",
    cli: "path",
  });
  if (opts.help) {
    usage();
    return;
  }
  const target = opts.target ?? "macos";
  try {
    assert(TARGETS.includes(target), `unsupported --target: ${target}`);
    let bundleDir;
    let cliResult = null;
    let tempRoot = null;
    try {
      if (opts.bundle) {
        bundleDir = opts.bundle;
      } else if (opts.out) {
        bundleDir = opts.out;
        cliResult = packageDesktopBundle({ ...opts, target }, bundleDir);
      } else {
        tempRoot = mkdtempSync(join(tmpdir(), "aetheria_desktop_smoke_"));
        bundleDir = join(tempRoot, "bundle");
        cliResult = packageDesktopBundle({ ...opts, target }, bundleDir);
      }
      const result = verifyDesktopBundle(bundleDir, target, cliResult);
      console.log(
        [
          "Desktop bundle smoke PASSED",
          `  target: ${target}`,
          `  bundle: ${bundleDir}`,
          `  assets.apkg: ${result.apkgBytes} bytes (${result.entries} entries, ${result.blobs} blobs)`,
          `  assets.apkg footer BLAKE3: ${result.footerHash}`,
          `  launcher: ${result.launcherFile} (${result.launcherBytes} bytes, ${result.launcherHash})`,
          `  manifest spec hash: ${result.manifest.spec_hash}`,
        ].join("\n"),
      );
    } finally {
      if (tempRoot) rmSync(tempRoot, { recursive: true, force: true });
    }
  } catch (err) {
    console.error(`Desktop bundle smoke FAILED: ${err.message}`);
    process.exitCode = 1;
  }
}

main();
