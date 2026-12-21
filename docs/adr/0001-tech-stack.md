# ADR-0001: Core Tech Stack Selection (2026)

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Re-architecting `aetheria` from scratch as an AI-native, deterministic, headless-first game engine.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md)

This ADR records the selection rationale and rejected alternatives across seven architectural layers.

---

## 1. Core Simulation Language

**Decision:** **Rust (Edition 2024, `rustc 1.100+`)**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Rust (Chosen)** | Memory safety, zero-cost abstractions, deterministic integer/layout control, first-class `wasm32` target, `rayon` parallelism, `schemars` + `rmcp` + `wasmtime` ecosystem, installed locally (`1.100.1`). | Longer compile times than Go/TS; mitigated via layered Cargo workspace crates. |
| **Zig (0.14.0)** | Great C interop, explicit allocators, fast builds, tiny binaries. | Ecosystem lacks mature deterministic physics (`rapier`-equivalent), official MCP SDK, and `wasmtime`-grade embeddable runtime bindings. |
| **C++23** | Industry-standard game engine ecosystem, maximum control. | Memory safety footguns hurt agent-authored velocity over 10k commits; build/package management friction (`CMake`/`vcpkg`). |
| **TypeScript / Bun** | Fastest Day-1 prototyping, native JSON handling, single language with web viewer. | Too slow for parallel 10k+ ticks/sec headless bot farms; GC pauses; weaker cross-platform binary snapshotting & native Steam/console story. |

---

## 2. Entity Component System (ECS)

**Decision:** **Custom deterministic ECS (`aetheria-ecs`)**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Custom `aetheria-ecs` (Chosen)** | Total control over `EntityId(index, gen)` stability, ID-sorted iteration, canonical `postcard` snapshotting, `schemars` component metadata, and structural JSON tick diffing. Minimal compile times. | Must build and test core storage/query primitives ourselves (~800–1,200 LoC for Horizon 1 scope). |
| **`bevy_ecs`** | Battle-tested, ergonomic, fast archetype storage. | Heavy compile footprint, implicit parallel scheduler/archetype iteration risks requiring strict overrides for bit-exact determinism and full-world snapshot/diffing. |
| **`hecs`** | Lightweight, clean Rust API. | Lacks built-in deterministic reflection/schema registry, structural tick diffing, and canonical snapshot ordering — we would wrap nearly everything anyway. |
| **`flecs` (C)** | Extremely fast, rich features (relationships, reflection). | C FFI boundary complicates `wasm32` builds, Rust borrow checking, and deterministic serde snapshots. |

---

## 3. Math, RNG & Physics

**Decision:** **Integer ticks + fixed-point economy (`i64`) + `libm` canonical math + `ChaCha8Rng` + `rapier2d` (`enhanced-determinism`, `serde-serialize`, no `simd8`)**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **Hybrid (`rapier2d` enhanced-determinism + fixed-point discrete logic) (Chosen)** | Fast path to rock-solid CCD, wall sliding, sensors, and raycasts with proven cross-platform determinism flag and full snapshot serialization. Exact integer math where it matters most (ticks, HP, currency, cooldowns, RNG). | Requires strict CI determinism testing and forbidding `simd8` / `target-cpu=native`. |
| **Pure fixed-point physics from scratch** | Mathematically guaranteed identical bit patterns everywhere. | Months of solver engineering (CCD, stacking, raycasts, bevels) before building the actual agent iteration loop. |
| **`rapier2d` default features** | Faster SIMD lanes. | Breaks cross-architecture bit-exact determinism across x86_64, ARM64, and `wasm32`. |

---

## 4. Scripting & Extensibility

**Decision:** **Two-tier model — Tier 1 declarative TOML compiled to Behavior IR + Tier 2 `wasmtime` with WebAssembly Component Model (WIT)** (see [ADR-0003](0003-scripting-and-declarative-specs.md))

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **TOML IR + `wasmtime`/WIT (Chosen)** | 80% of game tuning is safe diffable data. Custom logic gets hardware-grade isolation, `nan_canonicalization`, fuel-based tick budgets, zero ambient WASI, and multi-language mod support (Rust, Zig, AssemblyScript, etc.). | Slight host/guest marshaling boilerplate; mitigated by stateless system signatures and WIT codegen. |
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

**Decision:** **Single typed command registry (`schemars` JSON Schema 2020-12) exposed via `aetheria` CLI, `aetheriad` JSON-RPC 2.0 daemon (Unix socket / stdio / HTTP), and official Rust `rmcp` MCP server**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **JSON-RPC 2.0 + `rmcp` + `schemars` (Chosen)** | Native MCP support for coding agents, zero schema drift (generated from Rust structs), human-debuggable text wire format, works seamlessly over stdio, Unix sockets, and streamable HTTP. | Slightly larger wire payload than protobuf; irrelevant for local agent/daemon loops (binary snapshots stay `postcard`). |
| **gRPC / Protobuf** | Compact, strongly typed streaming. | Requires `.proto` codegen duality and awkward shell/agent invocation without extra wrappers. |
| **Ad-hoc REST** | Simple HTTP verbs. | Weak bidirectional event streaming and no native MCP tool-discovery contract. |

---

## 7. Perception, Rendering & Human Director Console

**Decision:** **Tier-0 semantic JSON + Tier-1 `tiny-skia` CPU rasterizer + Tier-2 `wgpu` GPU renderer + thin web `viewer/` (TypeScript/Vite/React) + `wasm32` slice export**

| Option | Strengths | Weaknesses / Rejection Reason |
| :--- | :--- | :--- |
| **3-Tier (`semantic` + `tiny-skia` + `wgpu` + web viewer) (Chosen)** | CI and headless Docker run full visual verification with zero GPU drivers; `wgpu` scales natively to Vulkan/Metal/DX12/WebGPU (Lavapipe/WARP in CI); web Director Console runs anywhere with instant A/B shareable links. | Two raster backends to keep aligned on hitbox/entity debug overlays (mitigated by sharing a single `DrawList` IR from `aetheria-perception`). |
| **Headless Chrome / WebGL2** | Reuses browser rendering. | Heavy memory/startup overhead (hundreds of MB, seconds per run), flaky GPU context loss in CI containers, and slow for batch contact sheets. |
| **Native `egui` editor only** | Pure Rust desktop binary. | Harder to share playable slices/A-B reviews with non-technical creative directors compared to a browser URL. |
