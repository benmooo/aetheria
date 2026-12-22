# Aetheria Documentation Hub

Welcome to the architectural and technical specification for **Aetheria** — an AI-native, deterministic, text-driven, observable, and machine-verifiable game engine.

> *The product is not the renderer. The product is the iteration loop.*

---

## Reading Order by Role

- **Engine Developer:** [RFC-0001](rfc/0001-aetheria-architecture.md) → [ADR-0001](adr/0001-tech-stack.md) → [ADR-0002](adr/0002-determinism-and-snapshotting.md) → [ADR-0007](adr/0007-ecs-memory-model-and-schema-evolution.md) → [CI & Quality Gates](specs/ci-and-quality-gates.md)
- **Coding Agent / Tooling Integrator:** [RFC-0001](rfc/0001-aetheria-architecture.md) → [Protocol & CLI Spec](specs/protocol-and-cli.md) → [File Formats Spec](specs/file-formats.md) → [ADR-0004](adr/0004-agent-protocol-and-session-lifecycle.md) → [ADR-0005](adr/0005-perception-pyramid-and-drawlist-ir.md)
- **Gameplay / QA Author:** [Blueprint Roguelike Spec](specs/blueprint-roguelike.md) → [File Formats Spec](specs/file-formats.md) → [ADR-0003](adr/0003-scripting-and-declarative-specs.md) → [ADR-0006](adr/0006-verification-harness-and-synthetic-qa.md)
- **Creative Director / Program Tracking:** [README](../README.md) → [RFC-0001 §10](rfc/0001-aetheria-architecture.md#10-the-human-director-console) → [Roadmap & Linear Index](roadmap.md)

---

## 1. Architecture Blueprint (RFCs)

| ID | Title | Status | Last Updated |
| :--- | :--- | :--- | :--- |
| [RFC-0001](rfc/0001-aetheria-architecture.md) | Aetheria — AI-Native Game Engine Architecture & Tech Stack Blueprint | Accepted (Baseline v0.1) | 2026-12-21 |

---

## 2. Architecture Decision Records (ADRs)

| ID | Title | Status | Scope |
| :--- | :--- | :--- | :--- |
| [ADR-0001](adr/0001-tech-stack.md) | Core Tech Stack Selection (2026) | Accepted | Rust, ECS, `rapier2d`, scripting, authoring, protocol, perception |
| [ADR-0002](adr/0002-determinism-and-snapshotting.md) | Determinism, Snapshotting & Structural Diffing | Accepted | RNG streams, compiler/Clippy policy, `postcard`, `NarrowPhase`, `BLAKE3` CI |
| [ADR-0003](adr/0003-scripting-and-declarative-specs.md) | Two-Tier Scripting & Declarative Specs | Accepted | Behavior IR, `wasmtime::Config`, `wasm32` feature gate, WIT, hot reload |
| [ADR-0004](adr/0004-agent-protocol-and-session-lifecycle.md) | Agent Protocol, Session Lifecycle & Transport Hygiene | Accepted | `aetheria-protocol`, `rmcp`, concurrency, error hints, clean `stdio`, sandboxing |
| [ADR-0005](adr/0005-perception-pyramid-and-drawlist-ir.md) | Three-Tier Perception Pyramid & Shared `DrawList` IR | Accepted | Y-down coords, Tier-0 digest, `tiny-skia` font bundling, golden diffs, `wgpu` |
| [ADR-0006](adr/0006-verification-harness-and-synthetic-qa.md) | Verification Harness, Reachability Solvers & Synthetic QA | Accepted | Invariants, key-lock BFS/A*, `rayon` bots, `ddmin` minimizer, clustering |
| [ADR-0007](adr/0007-ecs-memory-model-and-schema-evolution.md) | ECS Memory Model, `EntityId` Recycling & Schema Evolution | Accepted | Sparse-Set, min-index recycling, `ComponentTypeId`, `Commands`, `schema_hash` |
| [ADR-0008](adr/0008-wgpu-render-graph-and-2d-lighting.md) | Modern `wgpu` Tier-2 Render Graph, Analytical 2D SDF Lighting & PostFX | Accepted | 6-pass DAG, Uber-SDF, 5×7 font atlas, 2D soft shadows, Dual-Kawase bloom, AgX, Lavapipe CI |

---

## 3. Technical Specifications

| Document | Status | Contents |
| :--- | :--- | :--- |
| [File Formats & Binary Snapshot Layout](specs/file-formats.md) | Normative v0.1 | `game.toml`, prefabs, tables, ASCII/RLE levels, invariants, assets, `.replay.json`, `*.snap.bin` |
| [Command Protocol, CLI & Error Taxonomy](specs/protocol-and-cli.md) | Normative v0.1 | 9 namespaces / 36 commands, JSON-RPC envelopes, CLI exit codes, `ERR_*` codes, `Diagnostic` schema |
| [`aetheria-blueprint` — 2D Action-Roguelike](specs/blueprint-roguelike.md) | Normative v0.1 | Units, `InputFrame`, ECS components, state machines, presentation boundary, 10k-tick benchmark |
| [CI Pipeline, Compiler Policy & Studio Gates](specs/ci-and-quality-gates.md) | Normative v0.1 | `rust-toolchain.toml`, `clippy.toml`, 8-stage CI matrix, worktree contracts, `tracing` policy |

---

## 4. Roadmap & Execution Tracking

- [Roadmap & Linear Tracking Index](roadmap.md) — Active initiatives (`I-1`–`I-3`), projects (`P-AKA-8`–`P-AKA-11`), milestones, cycles, and issue dependencies.
- **Playable WASM Slice & Director Console:** `viewer/` (TypeScript + Vite + React 19 UI with `WASM Local`, `Daemon HTTP`, and `A/B Compare` modes) and `scripts/verify_wasm_determinism.mjs` (Node.js 10,000-tick cross-platform hash parity check against `target/wasm32-unknown-unknown/release/aetheria_wasm.wasm`).

---

## 5. Documentation Governance

- **ADR Lifecycle:** `Proposed` → `Accepted` → `Deprecated` / `Superseded by ADR-XXXX`. Once accepted, architectural reversals are recorded as a new ADR rather than silently erasing decision history.
- **RFC Lifecycle:** `Draft` → `In Review` → `Accepted` → `Implemented`.
- **Single Source of Truth:** When an implementation changes a wire schema, component layout, or CLI flag, update the corresponding spec or ADR in the same pull request.
