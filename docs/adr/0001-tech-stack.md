# ADR-0001: Core Tech Stack Selection (2026)

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Re-architecting `aetheria` from scratch as an AI-native, deterministic, headless-first game engine.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [ADR-0003](0003-scripting-and-declarative-specs.md) · [ADR-0004](0004-agent-protocol-and-session-lifecycle.md) · [ADR-0005](0005-perception-pyramid-and-drawlist-ir.md) · [ADR-0006](0006-verification-harness-and-synthetic-qa.md) · [ADR-0007](0007-ecs-memory-model-and-schema-evolution.md)

This ADR records the selection rationale and rejected alternatives across seven architectural layers.

---

## 1. Core Simulation Language

**Decision:** **Rust (Edition 2024, MSRV `1.98+`, CI/release pinned via `rust-toolchain.toml` to `1.100.x`)**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Rust (Chosen)** | Memory safety, zero-cost abstractions, deterministic integer/layout control, first-class `wasm32-unknown-unknown` target, `rayon` parallelism, `schemars` + `rmcp` + `wasmtime` ecosystem. Local dev baselines work on `1.98+` while CI/release pins exact compiler patches via `rust-toolchain.toml` to guarantee bit-exact codegen parity. | Longer compile times than Go/TS; mitigated via layered Cargo workspace crates. Requires installing the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`) for slice export and determinism CI. |
| **Zig (0.14.0)** | Great C interop, explicit allocators, fast builds, tiny binaries. | Ecosystem lacks mature deterministic physics (`rapier`-equivalent), official MCP SDK, and `wasmtime`-grade embeddable runtime bindings. |
| **C++23** | Industry-standard game engine ecosystem, maximum control. | Memory safety footguns hurt agent-authored velocity over 10k commits; build/package management friction (`CMake`/`vcpkg`). |
| **TypeScript / Bun** | Fastest Day-1 prototyping, native JSON handling, single language with web viewer. | Too slow for parallel 10k+ ticks/sec headless bot farms; GC pauses; weaker cross-platform binary snapshotting & native Steam/console story. |

---

## 2. Entity Component System (ECS)

**Decision:** **Custom deterministic Sparse-Set ECS (`aetheria-ecs`)** (see [ADR-0007](0007-ecs-memory-model-and-schema-evolution.md))

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Custom `aetheria-ecs` (Chosen)** | Total control over `EntityId(index, gen)` stability, min-index recycling, deterministic `ComponentTypeId` (derived via `BLAKE3`, never `std::any::TypeId`), ID-sorted iteration, canonical `postcard` snapshotting, `schemars` component metadata, and structural JSON tick diffing. Minimal compile times. Sparse-Set dense columns avoid archetype fragmentation at Horizon 1 entity counts (`200–2,000`). | Must build and test core storage/query primitives ourselves (~800–1,200 LoC for Horizon 1 scope). Query API boundary preserves room for a future archetype/chunk backend past ~50k entities. |
| **`bevy_ecs`** | Battle-tested, ergonomic, fast archetype storage. | Heavy compile footprint, implicit parallel scheduler/archetype iteration risks requiring strict overrides for bit-exact determinism and full-world snapshot/diffing. |
| **`hecs`** | Lightweight, clean Rust API. | Lacks built-in deterministic reflection/schema registry, structural tick diffing, and canonical snapshot ordering — we would wrap nearly everything anyway. |
| **`flecs` (C)** | Extremely fast, rich features (relationships, reflection). | C FFI boundary complicates `wasm32` builds, Rust borrow checking, and deterministic serde snapshots. |

---

## 3. Math, RNG & Physics

**Decision:** **Integer ticks + fixed-point economy (`i64`) + `libm` canonical math + `ChaCha8Rng` + `rapier2d` (`enhanced-determinism`, `serde-serialize`; forbidding `simd-stable`, `simd-nightly`, and `simd8`)**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Hybrid (`rapier2d` enhanced-determinism + fixed-point discrete logic) (Chosen)** | Fast path to rock-solid CCD, wall sliding, sensors, and raycasts with proven cross-platform determinism flag and full snapshot serialization. Exact integer math where it matters most (ticks, HP/damage in basis points, currency, cooldowns, RNG). Single-threaded per world while parallelizing *across* worlds with `rayon` for bot farms and sweeps. | Requires strict CI determinism testing, forbidding `simd-stable`, `simd-nightly`, `simd8`, `-C target-cpu=native`, and `-C target-feature=+fma`. (Note: `rapier2d/parallel` is compatible with `enhanced-determinism`, but intentionally omitted in Horizon 1 to avoid thread-pool overhead inside `rayon` worker fan-outs.) |
| **Pure fixed-point physics from scratch** | Mathematically guaranteed identical bit patterns everywhere. | Months of solver engineering (CCD, stacking, raycasts, bevels) before building the actual agent iteration loop. |
| **`rapier2d` SIMD features (`simd-stable`, `simd-nightly`, `simd8`)** | Faster vectorized lanes. | Incompatible with `enhanced-determinism` and breaks cross-architecture bit-exact determinism across `x86_64`, `aarch64`, and `wasm32`. |

---

## 4. Scripting & Extensibility

**Decision:** **Two-tier model — Tier 1 declarative TOML compiled to Behavior IR + Tier 2 `wasmtime` with WebAssembly Component Model (WIT) behind a native-only `wasmtime-host` feature gate** (see [ADR-0003](0003-scripting-and-declarative-specs.md))

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **TOML IR + `wasmtime`/WIT (Chosen)** | 80% of game tuning is safe diffable data that compiles identically on native and `wasm32`. Custom logic gets hardware-grade isolation, `cranelift_nan_canonicalization(true)`, `relaxed_simd_deterministic(true)`, fuel-based tick budgets, zero ambient WASI, and multi-language mod support (Rust, Zig, AssemblyScript, etc.). | `wasmtime` is native-only (cannot compile into `wasm32-unknown-unknown` browser bundles); mitigated by feature-gating `wasmtime-host` so Tier-1 slices stay target-portable, with Horizon 2 defining a browser-native `WebAssembly.Instance` adapter. Slight host/guest marshaling boilerplate mitigated by stateless WIT codegen. |
| **`mlua` (Luau)** | Fast iteration, optional typing, beloved in gamedev. | Requires careful global-lib stripping for sandboxing and custom Lua VM state snapshotting for rollback/rewind. Kept as an optional future `ScriptHost` adapter. |
| **`rhai`** | Pure Rust, built-in op-count limits. | Slower AST interpreter for hot inner loops; less familiar ecosystem for complex multi-file systems. |
| **QuickJS / V8** | Familiar JS/TS syntax. | Heavy runtime footprint, GC non-determinism, and difficult deterministic memory snapshotting. |

---

## 5. Text-Native Authoring Format

**Decision:** **TOML for specs/prefabs/tuning tables + embedded ASCII/RLE tilemaps; canonical JSON for wire/CLI/MCP/diff payloads**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **TOML + ASCII tilemaps (Chosen)** | Crystal-clear `git diff`, native multi-line strings for spatial ASCII room layouts LLMs can read/edit accurately, zero indentation sensitivity, mature Rust `toml` + `schemars` pipeline. | Verbose for deeply nested trees (kept shallow by design via flat tables and prefab IDs). |
| **YAML** | Ubiquitous. | Indentation-bug prone for agents; implicit typing footguns (`on`/`off`/`no` → booleans). |
| **RON (Rusty Object Notation)** | Idiomatic Rust structs/enums. | Less familiar to general LLMs and external tooling compared to TOML/JSON; weaker external schema validation tooling. |
| **KDL** | Clean node syntax. | Smaller ecosystem and less LLM pretraining familiarity than TOML. |

---

## 6. Agent Protocol & Command Surface

**Decision:** **Single typed command registry (`schemars` 1.0, JSON Schema 2020-12) exposed via `aetheria` CLI, `aetheriad` JSON-RPC 2.0 daemon (Unix socket / stdio / WebSocket / HTTP), and official Rust `rmcp` MCP server** (see [ADR-0004](0004-agent-protocol-and-session-lifecycle.md))

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **JSON-RPC 2.0 + `rmcp` + `schemars` 1.0 (Chosen)** | Native MCP support for coding agents (`transport-io` for local stdio and `transport-streamable-http-server` for HTTP/SSE with `Mcp-Session-Id`), zero schema drift (generated from Rust structs), human-debuggable text wire format, and exact parity with CLI and Director Console WebSocket traffic. | Slightly larger wire payload than protobuf; irrelevant for local agent/daemon loops (binary snapshots stay `postcard`). |
| **gRPC / Protobuf** | Compact, strongly typed streaming. | Requires `.proto` codegen duality and awkward shell/agent invocation without extra wrappers. |
| **Ad-hoc REST** | Simple HTTP verbs. | Weak bidirectional event streaming and no native MCP tool-discovery contract. |

---

## 7. Perception, Rendering & Human Director Console

**Decision:** **Tier-0 semantic JSON + Tier-1 `tiny-skia` CPU rasterizer (with embedded deterministic font) + Tier-2 `wgpu` GPU renderer + thin web `viewer/` (TypeScript/Vite/React) + `wasm32` slice export** (see [ADR-0005](0005-perception-pyramid-and-drawlist-ir.md))

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **3-Tier (`semantic` + `tiny-skia` + `wgpu` + web viewer) (Chosen)** | CI and headless Docker run full visual verification with zero GPU drivers; `wgpu` scales natively to Vulkan/Metal/DX12/WebGPU (Lavapipe/WARP in CI); web Director Console runs anywhere with instant A/B shareable links. Audio and cosmetic particles remain purely downstream consumers of deterministic `PresentationCue` events emitted by `aetheria-sim`. | `tiny-skia` has **no built-in text engine**; requires bundling a deterministic bitmap atlas or `fontdue` + embedded OFL monospace font via `include_bytes!` (never host OS fonts). Two raster backends stay aligned on hitbox/entity overlays by sharing a single `DrawList` IR from `aetheria-perception`. |
| **Headless Chrome / WebGL2** | Reuses browser rendering. | Heavy memory/startup overhead (hundreds of MB, seconds per run), flaky GPU context loss in CI containers, and slow for batch contact sheets. |
| **Native `egui` editor only** | Pure Rust desktop binary. | Harder to share playable slices/A-B reviews with non-technical creative directors compared to a browser URL. |

---

## 8. Consequences, Risks & Mitigations

### Positive Consequences
- **Zero-GPU verification loop:** CI runners, Docker sandboxes, and coding agents can run full simulation, Tier-0 digests, Tier-1 annotated PNGs, static solvers, and parallel bots on commodity CPUs.
- **One schema, three surfaces:** CLI, JSON-RPC daemon, and MCP server cannot drift because they derive from `aetheria-protocol` Rust structs and `schemars` 1.0.
- **Clean 3D/modding seams:** `PhysicsBackend`, `RenderBackend`, `SpatialIndex`, and `ScriptHost` isolate Horizon 1 2D choices from future 3D or dynamic scripting backends.

### Risks & Mitigations
| Risk | Likelihood | Mitigation |
| :--- | :--- | :--- |
| **Rust compiler patch drift changes float/solver codegen** | Medium | Pin exact CI/release compiler version in `rust-toolchain.toml` (`1.100.x`); document MSRV `1.98+` for local exploration only; verify hashes in cross-platform CI. |
| **Transitive Cargo feature enables `rapier2d` SIMD** | Medium | Enforce a `cargo tree` feature-unification CI check rejecting `simd-stable`, `simd-nightly`, and `simd8` in simulation builds. |
| **Custom ECS scope creep** | Medium | Strictly limit Horizon 1 `aetheria-ecs` to Sparse-Set storage, `EntityId`, sorted queries, deferred `Commands`, `postcard` snapshots, and JSON diffing ([ADR-0007](0007-ecs-memory-model-and-schema-evolution.md)). |
| **Two rasterizers (`tiny-skia` vs `wgpu`) drift visually** | Low | Both backends strictly consume the same `DrawList` IR and Y-down coordinate contract ([ADR-0005](0005-perception-pyramid-and-drawlist-ir.md)). |
| **Browser `wasm32` slices cannot host `wasmtime`** | Known | Feature-gate `wasmtime-host` to native targets only; Horizon 1 slices ship Tier-1 Behavior IR + Rust blueprint; Horizon 2 adds a browser-native adapter ([ADR-0003](0003-scripting-and-declarative-specs.md)). |

---

## 9. Verification Criteria

This ADR is satisfied when:
1. Workspace `rust-toolchain.toml` pins the CI/release compiler and compiles all simulation crates for `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`, and `wasm32-unknown-unknown`.
2. `cargo tree -e features -p aetheria-physics` confirms `enhanced-determinism` and `serde-serialize` are enabled and none of `simd-stable`, `simd-nightly`, or `simd8` appear.
3. `aetheria-script` compiles for `wasm32-unknown-unknown` with default/no-default native features (excluding `wasmtime-host`).
4. `aetheria-perception` produces bit-identical annotated PNGs across macOS and Linux using only bundled font assets.
5. `aetheria-protocol` emits valid JSON Schema 2020-12 documents consumed identically by `aetheria`, `aetheriad`, and `rmcp`.
