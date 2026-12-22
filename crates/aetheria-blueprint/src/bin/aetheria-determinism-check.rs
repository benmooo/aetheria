//! Canonical 10,000-tick cross-platform determinism verification binary (`AKA-192`).
//!
//! Outputs checkpoint `BLAKE3` hashes every 1,000 ticks (`0..=10000`), optionally
//! verifies them against `scripts/canonical_determinism_hashes.json` (exiting with
//! code `4` on `ERR_HASH_MISMATCH`), and optionally writes a JSON artifact for
//! cross-platform comparison via `scripts/compare_determinism_artifacts.mjs`.

#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

use std::process::ExitCode;
use std::time::Instant;

use aetheria_blueprint::canonical_benchmark_scenario;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CheckpointEntry {
    tick: u64,
    hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DeterminismArtifact {
    arch: String,
    os: String,
    target: String,
    ticks: u64,
    elapsed_ms: f64,
    ticks_per_sec: f64,
    final_hash: String,
    checkpoints: Vec<CheckpointEntry>,
}

#[derive(Clone, Debug, Deserialize)]
struct CanonicalManifest {
    checkpoints: Vec<CheckpointEntry>,
}

fn compile_target_triple() -> String {
    let arch = std::env::consts::ARCH;
    let os = std::env::consts::OS;
    match (arch, os) {
        ("aarch64", "macos") => "aarch64-apple-darwin".to_string(),
        ("x86_64", "macos") => "x86_64-apple-darwin".to_string(),
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu".to_string(),
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu".to_string(),
        _ => format!("{arch}-unknown-{os}"),
    }
}

fn main() -> ExitCode {
    let mut verify_path: Option<String> = None;
    let mut out_path: Option<String> = None;

    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--verify" if i + 1 < args.len() => {
                verify_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                eprintln!(
                    "Usage: aetheria-determinism-check [--verify <canonical.json>] [--out <artifact.json>]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                return ExitCode::from(1);
            }
        }
    }

    let start = Instant::now();
    let result = match canonical_benchmark_scenario() {
        Ok(r) => r,
        Err(err) => {
            eprintln!("ERR_INTERNAL: benchmark failed: {err}");
            return ExitCode::from(1);
        }
    };
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let ticks = result
        .checkpoints
        .last()
        .map(|(t, _)| t.as_u64())
        .unwrap_or(0);
    let ticks_per_sec = if elapsed_ms > 0.0 {
        (ticks as f64) / (elapsed_ms / 1000.0)
    } else {
        0.0
    };

    let checkpoints: Vec<CheckpointEntry> = result
        .checkpoints
        .iter()
        .map(|(tick, hash)| CheckpointEntry {
            tick: tick.as_u64(),
            hash: hash.to_hex(),
        })
        .collect();

    let artifact = DeterminismArtifact {
        arch: std::env::consts::ARCH.to_string(),
        os: std::env::consts::OS.to_string(),
        target: compile_target_triple(),
        ticks,
        elapsed_ms: (elapsed_ms * 100.0).round() / 100.0,
        ticks_per_sec: (ticks_per_sec * 10.0).round() / 10.0,
        final_hash: result.final_hash.to_hex(),
        checkpoints: checkpoints.clone(),
    };

    eprintln!(
        "aetheria-determinism-check: {} | {} ticks in {:.1} ms ({:.0} ticks/sec) | violations={}",
        artifact.target,
        artifact.ticks,
        artifact.elapsed_ms,
        artifact.ticks_per_sec,
        result.violations.len()
    );
    for cp in &artifact.checkpoints {
        eprintln!("  tick={:>5} hash={}", cp.tick, cp.hash);
    }

    if let Some(path) = out_path {
        let json = match serde_json::to_string_pretty(&artifact) {
            Ok(s) => format!("{s}\n"),
            Err(err) => {
                eprintln!("ERR_INTERNAL: failed to serialize artifact: {err}");
                return ExitCode::from(1);
            }
        };
        if let Err(err) = std::fs::write(&path, json) {
            eprintln!("ERR_INTERNAL: failed to write `{path}`: {err}");
            return ExitCode::from(1);
        }
        eprintln!("Wrote determinism artifact to {path}");
    }

    if let Some(path) = verify_path {
        let raw = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("ERR_INTERNAL: failed to read `{path}`: {err}");
                return ExitCode::from(1);
            }
        };
        let canonical: CanonicalManifest = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("ERR_INTERNAL: invalid canonical hash JSON `{path}`: {err}");
                return ExitCode::from(1);
            }
        };

        if canonical.checkpoints.len() != checkpoints.len() {
            eprintln!(
                "ERR_HASH_MISMATCH: expected {} checkpoints, got {}",
                canonical.checkpoints.len(),
                checkpoints.len()
            );
            return ExitCode::from(4);
        }
        for (exp, got) in canonical.checkpoints.iter().zip(checkpoints.iter()) {
            if exp.tick != got.tick || exp.hash != got.hash {
                eprintln!(
                    "ERR_HASH_MISMATCH: earliest diverging tick={} (expected {} got {})",
                    exp.tick, exp.hash, got.hash
                );
                return ExitCode::from(4);
            }
        }
        eprintln!(
            "OK: all {}/{} checkpoints match `{path}` byte-for-byte.",
            checkpoints.len(),
            canonical.checkpoints.len()
        );
    }

    ExitCode::SUCCESS
}
