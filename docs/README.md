# Aetheria Documentation Hub

Welcome to the architectural and technical specification for **Aetheria** — an AI-native, deterministic, text-driven, observable, and machine-verifiable game engine.

> *The product is not the renderer. The product is the iteration loop.*

---

## Reading Order by Role

- **Engine Developer:** [RFC-0001](rfc/0001-aetheria-architecture.md) → [RFC-0002](rfc/0002-production-runtime-multi-genre-and-rollback.md) → [ADR-0001](adr/0001-tech-stack.md) → [ADR-0002](adr/0002-determinism-and-snapshotting.md) → [ADR-0007](adr/0007-ecs-memory-model-and-schema-evolution.md) → [ADR-0009](adr/0009-live-player-runtime-2d-art-audio-and-ui.md)–[ADR-0012](adr/0012-deterministic-rollback-netcode-and-release-engineering.md) → [CI & Quality Gates](specs/ci-and-quality-gates.md)
- **Coding Agent / Tooling Integrator:** [RFC-0001](rfc/0001-aetheria-architecture.md) → [Protocol & CLI Spec](specs/protocol-and-cli.md) → [File Formats Spec](specs/file-formats.md) → [ADR-0004](adr/0004-agent-protocol-and-session-lifecycle.md) → [ADR-0005](adr/0005-perception-pyramid-and-drawlist-ir.md) → [ADR-0011](adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md)
- **Gameplay / QA Author:** [Blueprint Roguelike Spec](specs/blueprint-roguelike.md) → [File Formats Spec](specs/file-formats.md) → [ADR-0003](adr/0003-scripting-and-declarative-specs.md) → [ADR-0006](adr/0006-verification-harness-and-synthetic-qa.md) → [ADR-0010](adr/0010-engine-game-decoupling-and-cross-target-scripting.md)
- **Creative Director / Program Tracking:** [README](../README.md) → [RFC-0002](rfc/0002-production-runtime-multi-genre-and-rollback.md) → [Horizons 4–7 Execution Spec](specs/horizons-4-to-7-execution-spec.md) → [Roadmap](roadmap.md) (H4+ Git-native)

---

## 1. Architecture Blueprint (RFCs)

| ID | Title | Status | Last Updated |
| :--- | :--- | :--- | :--- |
| [RFC-0001](rfc/0001-aetheria-architecture.md) | Aetheria — AI-Native Game Engine Architecture & Tech Stack Blueprint | Accepted (Baseline v0.1) | 2026-12-21 |
| [RFC-0002](rfc/0002-production-runtime-multi-genre-and-rollback.md) | Aetheria v0.2–v0.5 — Production Player Runtime, Multi-Genre Architecture, Agentic Benchmarks & Deterministic Rollback Netcode | Implemented | 2026-12-22 |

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
| [ADR-0009](adr/0009-live-player-runtime-2d-art-audio-and-ui.md) | Live Player Runtime, 2D Art/Normal-Map Pipeline, Audio, Declarative UI & Meta Saves | Implemented | H4: `SurfacePresenter`, `Normal2D` G-buffer, MSDF, GPU particles, `aetheria-audio`, `aetheria-ui`, `InputFrame` v2 |
| [ADR-0010](adr/0010-engine-game-decoupling-and-cross-target-scripting.md) | Engine/Game Decoupling, WIT `aetheria:sim@0.2.0` & Cross-Target Script Parity | Implemented | H5: `aetheria-gameplay`, external `games/`, WIT `@0.2.0`, `StaticGuestPlugin`, platformer proof |
| [ADR-0011](adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md) | E2E Agentic Benchmarks, Automated AI Asset Ingestion & Game-Feel Telemetry | Implemented | H6: 12-task `bench.agent`, `asset.ingest` (CIE76/Sobel/colliders), `verify.feel` `FeelReport` |
| [ADR-0012](adr/0012-deterministic-rollback-netcode-and-release-engineering.md) | Deterministic Rollback Netcode (`aetheria-net`) & Commercial Release Engineering | Implemented | H7: `RollbackSession`, `SimFaultTransport`, `verify.net_fuzz`, `aetheria build`, `profile.capture` |

---

## 3. Technical Specifications

| Document | Status | Contents |
| :--- | :--- | :--- |
| [File Formats & Binary Snapshot Layout](specs/file-formats.md) | Normative v0.1 | `game.toml`, prefabs, tables, ASCII/RLE levels, invariants, assets, `.replay.json`, `*.snap.bin` |
| [Command Protocol, CLI & Error Taxonomy](specs/protocol-and-cli.md) | Normative v0.1 | 18 namespaces / 57 commands, JSON-RPC envelopes, CLI exit codes, `ERR_*` codes, `Diagnostic` schema |
| [`aetheria-blueprint` — 2D Action-Roguelike](specs/blueprint-roguelike.md) | Normative v0.1 | Units, `InputFrame`, ECS components, state machines, presentation boundary, 10k-tick benchmark |
| [CI Pipeline, Compiler Policy & Studio Gates](specs/ci-and-quality-gates.md) | Normative v0.1 | `rust-toolchain.toml`, `clippy.toml`, 8-stage CI matrix, worktree contracts, `tracing` policy |
| [Horizons 4–7 Execution Spec](specs/horizons-4-to-7-execution-spec.md) | Delivered v0.2 | New crates, TOML/JSON schemas, protocol extensions, wave-by-wave multi-agent Swarm plan (`M5.1`–`M8.3`) |

---

## 4. Roadmap & Execution Tracking

- [Roadmap](roadmap.md) — Historical H1–H3 tracking (`§1`–`§4`) and Git-native **Horizons 4–7** stage plan (`§5`, no external issue tracker).
- **Playable WASM Slice & Director Console:** `viewer/` (TypeScript + Vite + React 19 UI with `WASM Local`, `Daemon HTTP`, and `A/B Compare` modes), `scripts/verify_wasm_determinism.mjs` (Node.js 10,000-tick cross-platform hash parity check against `target/wasm32-unknown-unknown/release/aetheria_wasm.wasm`), `scripts/verify_web_bundle_boot.mjs` (turnkey web bundle boot & in-WASM `.apkg` smoke), and `scripts/verify_desktop_bundle.mjs` (desktop `launcher` bundle smoke).

---

## 5. Hill-Climbing Engine Evaluation

- [Rubric](hill-climb/rubric.md) — Weighted 6-pillar scoring specification (100 points) for QA, core primitives, presentation, agent ergonomics, cross-target packaging, and CI/docs hygiene. Completed **Rubric v1** (`100/100`, Spin 3), **Rubric v2** (`100/100`, Spin 7), **Rubric v3** (`100/100`, Spin 10), **Rubric v4** (`100/100`, Spin 15: *Integration, Performance & Live-Loop Reality*), **Rubric v5** (`100/100`, Spin 19: *2D Authoring Craft, Asset Packs, PCG & Autonomous Root-Cause*), and **Rubric v6** (`100/100`, Spin 23: *World Streaming, Blended Animation, Live Runtime Craft & Autonomous AI Repair*).
- [Ledger](hill-climb/ledger.json) — Machine-readable spin history, pillar scores, and QA telemetry.
- [Spin 0 Baseline](hill-climb/spins/spin-00-baseline.md) — Initial audit snapshot prior to autonomous hill-climbing spins.
- `scripts/hill_climb_audit.mjs` + `scripts/hill_climb/` modular audit suite (`--rubric 1|2|3|4|5|6`, `--strict-boundaries`, `--json`, `--record-spin`).

---

## 6. Documentation Governance

- **ADR Lifecycle:** `Proposed` → `Accepted` → `Deprecated` / `Superseded by ADR-XXXX`. Once accepted, architectural reversals are recorded as a new ADR rather than silently erasing decision history.
- **RFC Lifecycle:** `Draft` → `In Review` → `Accepted` → `Implemented`.
- **Single Source of Truth:** When an implementation changes a wire schema, component layout, or CLI flag, update the corresponding spec or ADR in the same pull request.
