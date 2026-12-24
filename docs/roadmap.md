# Aetheria — Roadmap & Linear Tracking Index

- **Workspace:** `akatsukii` (`https://linear.app/akatsukii`)
- **Team:** `Akatsukii` (`AKA`)
- **Last Synced:** 2026-12-22
- **Architecture Source of Truth:** [Docs Hub](README.md) · [RFC-0001](rfc/0001-aetheria-architecture.md) · [ADR-0001](adr/0001-tech-stack.md)–[ADR-0008](adr/0008-wgpu-render-graph-and-2d-lighting.md) · [Specs](specs/file-formats.md)

> **Current status:** All planned implementation issues (`AKA-169`–`AKA-193`) are **Done** in Linear, and projects `P-AKA-8`–`P-AKA-11` are **Completed**. The implementation baseline covers Horizon 1, Horizon 2, and the Horizon 3 Tier-2/cross-arch gate. Horizons 4–7 are planned **Git-natively** (no external issue tracker; see §5).

> **Workspace plan note:** Linear's current workspace tier does not enable team-scoped initiatives (`leadTeam`) or nested `subInitiatives` (Enterprise feature). All three initiatives (`I-1`, `I-2`, `I-3`) are peer workspace-level initiatives, and each Project is linked directly to both `I-1` and its corresponding horizon (`I-2` or `I-3`).

---

## 1. Initiatives

| ID | Initiative | Status | Priority | Target | URL |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`I-1`** | **Aetheria — AI-Native Game Engine** (Parent Program) | Active | Urgent | 2027-06-30 | https://linear.app/akatsukii/initiative/aetheria-ai-native-game-engine-27264f17ef47 |
| **`I-2`** | **Horizon 1: Deterministic 2D Wedge & Agent Loop** | Completed | Urgent | 2027-03-31 | https://linear.app/akatsukii/initiative/horizon-1-deterministic-2d-wedge-and-agent-loop-7a1f7d18d18a |
| **`I-3`** | **Horizon 2: Sandboxed Scripting, Scale & Cloud QA** | Completed | High | 2027-06-30 | https://linear.app/akatsukii/initiative/horizon-2-sandboxed-scripting-scale-and-cloud-qa-db7220c6d8b9 |

---

## 2. Projects & Milestones

### `P-AKA-8` — Aetheria Core — Deterministic Simulation & Protocol
- **Status:** Completed · **Progress:** 100% · **Priority:** Urgent · **Window:** 2026-12-21 → 2027-01-31 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-core-deterministic-simulation-and-protocol-3e5a7d27f6f1
- **Milestones (all Done):**
  - `M1.1 Workspace & Deterministic ECS Foundation` (Target: 2026-12-27)
  - `M1.2 Time-Travel Simulation, Physics & Text Specs` (Target: 2027-01-10)
  - `M1.3 Agent Command Daemon, CLI & MCP Server` (Target: 2027-01-31)

### `P-AKA-9` — Aetheria Eyes & Verify — Perception & Synthetic QA
- **Status:** Completed · **Progress:** 100% · **Priority:** Urgent · **Window:** 2027-01-11 → 2027-02-28 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-eyes-and-verify-perception-and-synthetic-qa-8cc36e4e5194
- **Milestones (all Done):**
  - `M2.1 Token-Efficient Semantic & Visual Perception` (Target: 2027-01-24)
  - `M2.2 Invariant Engine & Reachability Solvers` (Target: 2027-02-07)
  - `M2.3 Synthetic Playtest Bots & Counterexample Minimizer` (Target: 2027-02-28)

### `P-AKA-10` — Aetheria Studio — Genre Blueprint & Director Console
- **Status:** Completed · **Progress:** 100% · **Priority:** High · **Window:** 2027-02-08 → 2027-03-31 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-studio-genre-blueprint-and-director-console-cc0342852850
- **Milestones (all Done):**
  - `M3.1 2D Action-Roguelike Genre Blueprint` (Target: 2027-02-21)
  - `M3.2 wgpu Renderer & Browser Director Console` (Target: 2027-03-14)
  - `M3.3 End-to-End Agent Loop Benchmark & WASM Slice Export` (Target: 2027-03-31)

### `P-AKA-11` — Aetheria Scale — Wasmtime Scripting, Guardrails & Cloud QA
- **Status:** Completed · **Progress:** 100% · **Priority:** Medium · **Window:** 2027-04-01 → 2027-06-30 · **Initiatives:** `I-1`, `I-3`
- **URL:** https://linear.app/akatsukii/project/aetheria-scale-wasmtime-scripting-guardrails-and-cloud-qa-bc906c4e41ef
- **Milestones (all Done):**
  - `M4.1 Deterministic Wasmtime/WIT Scripting & Hot Reload` (Target: 2027-04-30)
  - `M4.2 Declarative Content Pipeline & Asset Guardrails` (Target: 2027-05-31)
  - `M4.3 Distributed Bot Farm, Balance Sweeps & Multi-Agent Contracts` (Target: 2027-06-30)

### Horizon 3 — Tier-2 & Cross-Arch CI Gate
- **Status:** Delivered (2026-12-22) — tracked under the parent program `I-1` rather than a separate Linear project.
- **Delivered:**
  - Modern `wgpu 31.0.1` six-pass render graph with instanced Uber-SDF batching, 2D soft shadows, Dual-Kawase bloom, AgX tonemapping, and headless readback ([ADR-0008](adr/0008-wgpu-render-graph-and-2d-lighting.md)).
  - Canonical 10,000-tick determinism hashes and cross-architecture CI gate comparing `x86_64`, `ARM64`, and `wasm32` artifacts byte-for-byte.
  - Mesa Lavapipe Vulkan headless render CI job and `perceive.frame` backend/post-FX wiring through protocol and CLI.

### Archived / Legacy
- `P-AKA-3` — **aetheria (legacy WebGL v0)** — **Canceled** (superseded; old issues `AKA-18`..`AKA-24` canceled).

---

## 3. Linear Documents

| Document | Attached To | URL |
| :--- | :--- | :--- |
| **RFC-0001: Aetheria Architecture & Tech Stack Blueprint** | `I-1` | https://linear.app/akatsukii/document/rfc-0001-aetheria-architecture-and-tech-stack-blueprint-69b1a91afc44 |
| **Cycle 17 Plan — Purge, RFC Ratification & Deterministic ECS Foundation** | Cycle 17 | https://linear.app/akatsukii/document/cycle-17-plan-purge-rfc-ratification-and-deterministic-ecs-foundation-38411e52d6b4 |
| **Cycle 18 Plan — Snapshots, Time-Travel Runner & TOML Spec Compiler** | Cycle 18 | https://linear.app/akatsukii/document/cycle-18-plan-snapshots-time-travel-runner-and-toml-spec-compiler-7490efc1b912 |
| **Cycle 19 Plan — Deterministic Physics, Command Protocol & Daemon/CLI** | Cycle 19 | https://linear.app/akatsukii/document/cycle-19-plan-deterministic-physics-command-protocol-and-daemoncli-e45103b2842a |

---

## 4. Cycles & Issues

All Aetheria issues `AKA-169`–`AKA-193` are **Done** in Linear (currently grouped under Cycle 17) and cover all four project milestones plus the Horizon 3 gate.

### Cycle 17 (2026-12-20 → 2026-12-27) — Completed Baseline

| Issue | Milestone | Title | Status | Est |
| :--- | :--- | :--- | :--- | :--- |
| [`AKA-169`](https://linear.app/akatsukii/issue/AKA-169/purge-legacy-webgl-prototype-and-ratify-rfc-0001-architecture) | `M1.1` | Purge legacy WebGL prototype & ratify RFC-0001 architecture blueprint | **Done** | 2 |
| [`AKA-170`](https://linear.app/akatsukii/issue/AKA-170/bootstrap-rust-cargo-workspace-ci-lints-and-determinism-compiler) | `M1.1` | Bootstrap Rust Cargo workspace, CI lints & determinism compiler policy | **Done** | 2 |
| [`AKA-171`](https://linear.app/akatsukii/issue/AKA-171/implement-aetheria-math-fixed-point-primitives-libm-canonical-math-and) | `M1.1` | Implement `aetheria-math`: fixed-point primitives, `libm` canonical math & `ChaCha8Rng` streams | **Done** | 3 |
| [`AKA-172`](https://linear.app/akatsukii/issue/AKA-172/implement-aetheria-ecs-deterministic-world-stable-entityid-sorted) | `M1.1` | Implement `aetheria-ecs`: deterministic `World`, stable `EntityId`, sorted queries & schema registry | **Done** | 5 |
| [`AKA-177`](https://linear.app/akatsukii/issue/AKA-177/implement-canonical-world-snapshotting-blake3-state-hashing-and-tick) | `M1.2` | Implement canonical world snapshotting, `BLAKE3` state hashing & tick-to-tick semantic diff | **Done** | 5 |
| [`AKA-188`](https://linear.app/akatsukii/issue/AKA-188/implement-aetheria-sim-fixed-timestep-runner-input-log-replay-and) | `M1.2` | Implement `aetheria-sim`: fixed-timestep runner, input log replay & snapshot ring buffer | **Done** | 5 |
| [`AKA-178`](https://linear.app/akatsukii/issue/AKA-178/implement-aetheria-spec-toml-prefabtablelevel-schema-compiler-and) | `M1.2` | Implement `aetheria-spec`: TOML prefab/table/level schema compiler & ASCII tilemap parser | **Done** | 3 |
| [`AKA-189`](https://linear.app/akatsukii/issue/AKA-189/integrate-rapier2d-enhanced-determinism-and-cross-platform-determinism) | `M1.2` | Integrate `rapier2d` (`enhanced-determinism`) & cross-platform determinism CI test suite | **Done** | 5 |
| [`AKA-190`](https://linear.app/akatsukii/issue/AKA-190/design-and-implement-aetheria-protocol-typed-commandquery-envelope-and) | `M1.3` | Design & implement `aetheria-protocol`: typed command/query envelope & JSON Schema registry | **Done** | 3 |
| [`AKA-191`](https://linear.app/akatsukii/issue/AKA-191/implement-aetheria-cli-and-local-simulation-daemon-unix-socket-json) | `M1.3` | Implement `aetheria-cli` & local simulation daemon (Unix socket JSON-RPC) | **Done** | 5 |
| [`AKA-193`](https://linear.app/akatsukii/issue/AKA-193/implement-rmcp-mcp-server-exposing-run-step-rewind-diff-query-and) | `M1.3` | Implement `rmcp` MCP server exposing `run`, `step`, `rewind`, `diff`, `query` & `patch_component` | **Done** | 5 |
| [`AKA-192`](https://linear.app/akatsukii/issue/AKA-192/add-cross-platform-replay-determinism-benchmark-macos-arm64-vs-linux) | `M1.3` | Add cross-platform replay determinism benchmark (macOS ARM64 vs Linux x86_64 vs `wasm32`) | **Done** | 3 |
| [`AKA-173`](https://linear.app/akatsukii/issue/AKA-173/implement-tier-0-semantic-perception-scene-graph-digest-spatial) | `M2.1` | Implement Tier-0 semantic perception: scene-graph digest, spatial queries & collision/event logs | **Done** | 3 |
| [`AKA-174`](https://linear.app/akatsukii/issue/AKA-174/implement-tier-1-cpu-visual-perception-tiny-skia-annotated-frames) | `M2.1` | Implement Tier-1 CPU visual perception: `tiny-skia` annotated frames, contact sheets & golden diffs | **Done** | 5 |
| [`AKA-175`](https://linear.app/akatsukii/issue/AKA-175/build-invariant-monitor-runtime-no-tunneling-bounds-economy-tick) | `M2.2` | Build invariant monitor runtime (no-tunneling, bounds, economy, tick budget) with trace capture | **Done** | 5 |
| [`AKA-176`](https://linear.app/akatsukii/issue/AKA-176/build-static-level-reachability-and-solvability-solver-bfsa-key-lock) | `M2.2` | Build static level reachability & solvability solver (BFS/A* key-lock graph on save) | **Done** | 5 |
| [`AKA-179`](https://linear.app/akatsukii/issue/AKA-179/build-synthetic-playtest-harness-scripted-regressions-coverage-guided) | `M2.3` | Build synthetic playtest harness: scripted regressions, coverage-guided fuzzer & search bot | **Done** | 8 |
| [`AKA-180`](https://linear.app/akatsukii/issue/AKA-180/implement-counterexample-minimizer-delta-debugging-and-crash) | `M2.3` | Implement counterexample minimizer (delta debugging) & crash clustering reporter | **Done** | 5 |
| [`AKA-181`](https://linear.app/akatsukii/issue/AKA-181/build-2d-action-roguelike-genre-blueprint-combat-rooms-projectiles) | `M3.1` | Build 2D action-roguelike genre blueprint (combat, rooms, projectiles, loot, AI enemies) | **Done** | 8 |
| [`AKA-182`](https://linear.app/akatsukii/issue/AKA-182/implement-aetheria-render-wgpu-2d-spritetile-pipeline-with-offscreen) | `M3.2` | Implement `aetheria-render` (`wgpu` 2D sprite/tile pipeline with offscreen readback) | **Done** | 5 |
| [`AKA-183`](https://linear.app/akatsukii/issue/AKA-183/build-web-director-console-timeline-scrubber-hitboxinvariant-overlays) | `M3.2` | Build web Director Console (timeline scrubber, hitbox/invariant overlays, A/B variant knobs) | **Done** | 8 |
| [`AKA-184`](https://linear.app/akatsukii/issue/AKA-184/build-standalone-wasm-playable-slice-exporter-and-run-end-to-end-agent) | `M3.3` | Build standalone WASM playable slice exporter & run end-to-end agent iteration benchmark | **Done** | 5 |
| [`AKA-185`](https://linear.app/akatsukii/issue/AKA-185/implement-aetheria-script-wasmtimewit-host-with-nan-canonicalization) | `M4.1` | Implement `aetheria-script`: Wasmtime/WIT host with NaN canonicalization, fuel budgets & hot reload | **Done** | 8 |
| [`AKA-186`](https://linear.app/akatsukii/issue/AKA-186/build-declarative-content-pipeline-guardrails-schema-budgets-auto) | `M4.2` | Build declarative content pipeline guardrails (schema budgets, auto-colliders, style consistency) | **Done** | 5 |
| [`AKA-187`](https://linear.app/akatsukii/issue/AKA-187/build-distributed-headless-bot-farm-parameter-sweep-optimizer-and) | `M4.3` | Build distributed headless bot farm, parameter-sweep optimizer & multi-agent git worktree contracts | **Done** | 8 |

---

## 5. Horizons 4–7 Roadmap (Git-Native — No External Tracker)

From Horizon 4 onward, architecture decisions, execution waves, and verification gates live directly in Git under `docs/`:

- **Blueprint RFC:** [RFC-0002: Production Player Runtime, Multi-Genre Architecture, Agentic Benchmarks & Deterministic Rollback Netcode](rfc/0002-production-runtime-multi-genre-and-rollback.md)
- **Swarm Execution Spec:** [Horizons 4–7 Execution Spec](specs/horizons-4-to-7-execution-spec.md)

| Stage | Milestones | Status | Architecture Doc | Focus & Exit Gate |
| :--- | :--- | :--- | :--- | :--- |
| **Horizon 4** | `M5.1`–`M5.4` | Delivered | [ADR-0009](adr/0009-live-player-runtime-2d-art-audio-and-ui.md) | Live Tier-2 `wgpu` surface (WebGPU + `winit` `aetheria-player`), `Normal2D` G-buffer, sprites/animations/auto-tiling, MSDF fonts, GPU particles, `aetheria-audio`, `aetheria-ui`, `InputFrame` v2 & `*.save.json`. |
| **Horizon 5** | `M6.1`–`M6.3` | Delivered | [ADR-0010](adr/0010-engine-game-decoupling-and-cross-target-scripting.md) | Extract `aetheria-gameplay`, externalize `games/crypt_roguelike/`, WIT `aetheria:sim@0.2.0`, cross-target parity (`Wasmtime` / JS bridge / `StaticGuestPlugin`), ship `games/skybound_platformer/` with **0** core engine edits. |
| **Horizon 6** | `M7.1`–`M7.3` | Delivered | [ADR-0011](adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md) | 12-task `bench.agent` benchmark, deterministic `asset.ingest` (alpha-trim, CIE76 palette lock, Sobel normal maps, auto-colliders, audio normalize), and `verify.feel` `FeelReport` telemetry. |
| **Horizon 7** | `M8.1`–`M8.3` | Delivered | [ADR-0012](adr/0012-deterministic-rollback-netcode-and-release-engineering.md) | `aetheria-net` GGPO-style rollback (`SimFaultTransport`, UDP, WebRTC bridge), `verify.net_fuzz` + `.netrepro.json`, `aetheria build` (`<= 2.5 MiB` gzipped WASM), and `aetheria profile` flamegraphs. |
| **Horizon 8+** | — | Deferred | [RFC-0002 §3](rfc/0002-production-runtime-multi-genre-and-rollback.md#3-multi-horizon-stage-overview-horizons-47--deferred-horizon-8) | Stylized 2.5D / 3D (`rapier3d` + 3D `wgpu`) — deferred until Horizons 4–6 ship complete 2D games. |

---

## 6. Issue Labels (`AKA`)

- New: `area:sim`, `area:protocol`, `area:perception`, `area:verify`, `area:scripting`, `area:viewer`, `area:blueprint`
- Reused: `area:core`, `area:agent`, `area:cli`, `area:release`, `documentation`
