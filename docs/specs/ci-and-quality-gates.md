# Specification: CI Pipeline, Compiler Policy & Multi-Agent Studio Gates

- **Status:** Normative (Baseline v0.1)
- **Applies To:** Repository root configs, GitHub Actions CI, multi-agent worktree workflows
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](../adr/0001-tech-stack.md) · [ADR-0002](../adr/0002-determinism-and-snapshotting.md) · [ADR-0004](../adr/0004-agent-protocol-and-session-lifecycle.md)

---

## 1. Repository Configuration Templates (Bootstrapped in `AKA-170`)

### `rust-toolchain.toml`
```toml
[toolchain]
channel = "1.100.1"              # CI/release pin; local dev MSRV is 1.98+ (Edition 2024)
components = ["rustfmt", "clippy"]
targets = ["wasm32-unknown-unknown"]
```

### `.cargo/config.toml`
- **Never** set `-C target-cpu=native` or `-C target-feature=+fma` in any simulation or release profile.
- Use explicit portable baselines when needed and keep `Cargo.lock` committed.

### `clippy.toml` (Fail-Closed Workspace Root + Scoped Host Overrides)

Because Clippy resolves `clippy.toml` upward from `CARGO_MANIFEST_DIR`, the **strict determinism policy lives at the workspace root** (`clippy.toml`) so every simulation crate and any newly added crate fails closed by default. Host/I/O crates add minimal per-crate overrides loosening only the specific items they legitimately require:

- **Inherit root `clippy.toml` (strictest):** `aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim`, `aetheria-blueprint`, `aetheria-protocol`
- **Scoped overrides (`crates/<name>/clippy.toml`):**
  - `aetheria-perception`: permits `std::fs` (PNG/diff artifact output); keeps `HashMap`/`HashSet`, clocks, RNG, env, net, threads, and platform transcendentals banned.
  - `aetheria-verify`: permits `Instant`, `std::fs`, and `std::thread` (telemetry, replays, parallel bots); keeps `HashMap`/`HashSet`, ambient RNG, env, and net banned.
  - `aetheria-render`: permits `Instant` and `std::fs`; keeps ambient RNG and net banned.
  - `aetheria-cli`: permits host I/O, env, net, threads, and clocks; adds `#![deny(clippy::print_stdout)]` to enforce clean MCP `stdio` framing.

```toml
disallowed-types = [
    { path = "std::collections::HashMap", reason = "Use BTreeMap or IndexMap<K, V, FxBuildHasher> for deterministic iteration" },
    { path = "std::collections::HashSet", reason = "Use BTreeSet for deterministic iteration" },
    { path = "std::time::Instant", reason = "Wall-clock time is forbidden in simulation crates" },
    { path = "std::time::SystemTime", reason = "Wall-clock time is forbidden in simulation crates" },
]

disallowed-methods = [
    { path = "rand::thread_rng", reason = "Use aetheria_math::RngStream (ChaCha8Rng)" },
    { path = "rand::rng", reason = "Use aetheria_math::RngStream (ChaCha8Rng)" },
    { path = "std::env::var", reason = "Ambient environment access is forbidden in simulation crates" },
    { path = "std::env::args", reason = "Ambient CLI access is forbidden in simulation crates" },
    { path = "std::fs::read", reason = "Filesystem I/O is forbidden in simulation crates" },
    { path = "std::fs::write", reason = "Filesystem I/O is forbidden in simulation crates" },
    { path = "std::net::TcpStream::connect", reason = "Network I/O is forbidden in simulation crates" },
    { path = "std::thread::spawn", reason = "Spawning threads inside sim crates breaks determinism" },
    # Platform-dependent libm transcendentals — route through aetheria-math (libm crate)
    { path = "f32::sin", reason = "Use aetheria_math::sin_f32 (libm)" },
    { path = "f32::cos", reason = "Use aetheria_math::cos_f32 (libm)" },
    { path = "f32::tan", reason = "Use aetheria_math::tan_f32 (libm)" },
    { path = "f32::asin", reason = "Use aetheria_math::asin_f32 (libm)" },
    { path = "f32::acos", reason = "Use aetheria_math::acos_f32 (libm)" },
    { path = "f32::atan", reason = "Use aetheria_math::atan_f32 (libm)" },
    { path = "f32::atan2", reason = "Use aetheria_math::atan2_f32 (libm)" },
    { path = "f32::exp", reason = "Use aetheria_math::exp_f32 (libm)" },
    { path = "f32::ln", reason = "Use aetheria_math::ln_f32 (libm)" },
    { path = "f32::log2", reason = "Use aetheria_math::log2_f32 (libm)" },
    { path = "f32::log10", reason = "Use aetheria_math::log10_f32 (libm)" },
    { path = "f32::powf", reason = "Use aetheria_math::powf_f32 (libm)" },
    { path = "f32::hypot", reason = "Use aetheria_math::hypot_f32 (libm)" },
    { path = "f64::sin", reason = "Use aetheria_math::sin_f64 (libm)" },
    { path = "f64::cos", reason = "Use aetheria_math::cos_f64 (libm)" },
    { path = "f64::tan", reason = "Use aetheria_math::tan_f64 (libm)" },
    { path = "f64::asin", reason = "Use aetheria_math::asin_f64 (libm)" },
    { path = "f64::acos", reason = "Use aetheria_math::acos_f64 (libm)" },
    { path = "f64::atan", reason = "Use aetheria_math::atan_f64 (libm)" },
    { path = "f64::atan2", reason = "Use aetheria_math::atan2_f64 (libm)" },
    { path = "f64::exp", reason = "Use aetheria_math::exp_f64 (libm)" },
    { path = "f64::ln", reason = "Use aetheria_math::ln_f64 (libm)" },
    { path = "f64::log2", reason = "Use aetheria_math::log2_f64 (libm)" },
    { path = "f64::log10", reason = "Use aetheria_math::log10_f64 (libm)" },
    { path = "f64::powf", reason = "Use aetheria_math::powf_f64 (libm)" },
    { path = "f64::hypot", reason = "Use aetheria_math::hypot_f64 (libm)" },
]
```

Additionally, `aetheria-cli` enables `clippy::print_stdout` checks in daemon/MCP modules so stray `println!` calls cannot corrupt `stdio` JSON-RPC framing.

---

## 2. CI Pipeline Stages & Matrix

| Stage | Checks | Gate Condition |
| :--- | :--- | :--- |
| **1. Format & Lint** | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` | Zero warnings/errors |
| **2. Feature-Unification Guard** | `cargo tree -e features -p aetheria-physics` + grep check | Fails if `rapier2d` pulls `simd-stable`, `simd-nightly`, or `simd8` |
| **3. `wasm32` Build Check** | `cargo check --target wasm32-unknown-unknown` on sim/ecs/math/spec/script (no `wasmtime-host`)/perception/render | Clean compile |
| **4. Unit & Round-Trip Tests** | `cargo test --workspace` including `postcard` round-trip on live `Rapier2dBackend` (contacts, islands, joints, CCD) | 100% pass |
| **5. 3-Platform Determinism Gate** | `determinism-native` (`ubuntu-latest` `x86_64-unknown-linux-gnu` + `macos-latest` `aarch64-apple-darwin` running `aetheria-determinism-check --verify scripts/canonical_determinism_hashes.json --out determinism-<os>.json`) + `wasm-determinism` (`scripts/verify_wasm_determinism.mjs --out determinism-wasm32.json`) + `determinism-cross-arch-gate` (`scripts/compare_determinism_artifacts.mjs`) | All 3 targets match byte-for-byte across 11 checkpoints (exit `4` on `ERR_HASH_MISMATCH`) |
| **6. Spec & Replay Regression** | `aetheria spec validate` + `aetheria replay verify --strict` over all committed `replays/*.replay.json` | Exit code `0` |
| **7. Visual Golden Diffs & Tier-2 GPU CI** | Tier-1 `tiny-skia` contact-sheet golden diff (`max_diff_pct == 0.0%`); `gpu-lavapipe-ci` (`ubuntu-latest`, `mesa-vulkan-drivers vulkan-tools libvulkan-dev`, `WGPU_BACKEND=vulkan`, `cargo test -p aetheria-render --features wgpu-backend`) | Exit code `0` |
| **8. Throughput Benchmark** | 200-entity blueprint scenario in `--release` | `≥ 10,000 ticks/sec` single-core, snapshot `< 0.5 ms` p95 |

Local shortcuts in `justfile`: `just determinism-check`, `just wasm-slice`, `just wasm-determinism`, `just wasmtime-test`, `just wgpu-test`, `just viewer-build`, and `just feature-guard`.

---

## 3. Multi-Agent Git Worktree Studio Contract (Horizon 2)

Parallel coding agents operate in isolated Git worktrees with strictly scoped path ownership to avoid merge conflicts and silent regressions:

| Agent Role | Allowed Paths | Forbidden Paths | Required Pre-Merge Gate |
| :--- | :--- | :--- | :--- |
| **Systems Agent** | `crates/aetheria-*`, `scripts_src/`, `tables/weapons.toml` | `levels/`, `assets/`, `docs/adr/` | Stages 1–6 + 8 |
| **Level Design Agent** | `levels/`, `prefabs/` | `crates/`, `scripts_src/` | `spec validate` + `verify reachability` + Tier-1 contact sheet diff |
| **Balance / Economy Agent** | `tables/`, `invariants/` | `crates/`, `levels/` | `spec validate` + `verify playtest` search-bot sweep report |
| **QA / Verification Agent** | `replays/`, `invariants/`, `crates/aetheria-verify/` | `tables/`, `levels/` (read-only) | `replay verify` + `ddmin` reproducer minimization |

### Escalation Rule
If an agent task requires modifying files outside its role scope or changing a `schema_hash`-affecting ECS component, it **must** halt and emit a structured handoff note (or RFC/ADR update proposal) rather than editing across boundaries.

---

## 4. Observability & Logging Policy (`tracing`)

- Use `tracing` structured events with fields (`world_id`, `tick`, `entity_id`, `module_id`, `elapsed_us`).
- Route **all** logs strictly to `stderr` (or `.aetheria/logs/daemon.log` when daemonized) — **never `stdout`**.
- Default log filter: `info` for `aetheriad`, `warn` for CLI `--json` / MCP `--stdio` (overridable via `RUST_LOG`).
- Avoid logging inside the 60 Hz inner simulation tick loop in release builds (`trace!` only, gated behind `tracing/release_max_level_debug`).

---

## 5. Security & Dependency Hygiene

- Track `Cargo.lock` and run `cargo deny` / `cargo audit` on scheduled CI to catch vulnerable dependencies and license issues.
- Never embed secrets or API keys in game project TOML files.
- Keep `aetheria-cli` daemon bound to Unix socket (`0600`) or `127.0.0.1` by default ([ADR-0004 §5](../adr/0004-agent-protocol-and-session-lifecycle.md)).
