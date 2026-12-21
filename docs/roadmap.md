# Aetheria — Roadmap & Linear Tracking Index

- **Workspace:** `akatsukii` (`https://linear.app/akatsukii`)
- **Team:** `Akatsukii` (`AKA`)
- **Last Synced:** 2026-12-21
- **Architecture Source of Truth:** [Docs Hub](README.md) · [RFC-0001](rfc/0001-aetheria-architecture.md) · [ADR-0001](adr/0001-tech-stack.md)–[ADR-0007](adr/0007-ecs-memory-model-and-schema-evolution.md) · [Specs](specs/file-formats.md)

> **Workspace plan note:** Linear's current workspace tier does not enable team-scoped initiatives (`leadTeam`) or nested `subInitiatives` (Enterprise feature). All three initiatives (`I-1`, `I-2`, `I-3`) are created as peer workspace-level initiatives, and each Project is linked directly to both `I-1` and its corresponding horizon (`I-2` or `I-3`).

---

## 1. Initiatives

| ID | Initiative | Status | Priority | Target | URL |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`I-1`** | **Aetheria — AI-Native Game Engine** (Parent Program) | Active | Urgent | 2027-06-30 | https://linear.app/akatsukii/initiative/aetheria-ai-native-game-engine-27264f17ef47 |
| **`I-2`** | **Horizon 1: Deterministic 2D Wedge & Agent Loop** | Active | Urgent | 2027-03-31 | https://linear.app/akatsukii/initiative/horizon-1-deterministic-2d-wedge-and-agent-loop-7a1f7d18d18a |
| **`I-3`** | **Horizon 2: Sandboxed Scripting, Scale & Cloud QA** | Planned | High | 2027-06-30 | https://linear.app/akatsukii/initiative/horizon-2-sandboxed-scripting-scale-and-cloud-qa-db7220c6d8b9 |

---

## 2. Projects & Milestones

### `P-AKA-8` — Aetheria Core — Deterministic Simulation & Protocol
- **Status:** In Progress · **Priority:** Urgent · **Window:** 2026-12-21 → 2027-01-31 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-core-deterministic-simulation-and-protocol-3e5a7d27f6f1
- **Milestones:**
  - `M1.1 Workspace & Deterministic ECS Foundation` (Target: 2026-12-27)
  - `M1.2 Time-Travel Simulation, Physics & Text Specs` (Target: 2027-01-10)
  - `M1.3 Agent Command Daemon, CLI & MCP Server` (Target: 2027-01-31)

### `P-AKA-9` — Aetheria Eyes & Verify — Perception & Synthetic QA
- **Status:** Planned · **Priority:** Urgent · **Window:** 2027-01-11 → 2027-02-28 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-eyes-and-verify-perception-and-synthetic-qa-8cc36e4e5194
- **Milestones:**
  - `M2.1 Token-Efficient Semantic & Visual Perception` (Target: 2027-01-24)
  - `M2.2 Invariant Engine & Reachability Solvers` (Target: 2027-02-07)
  - `M2.3 Synthetic Playtest Bots & Counterexample Minimizer` (Target: 2027-02-28)

### `P-AKA-10` — Aetheria Studio — Genre Blueprint & Director Console
- **Status:** Planned · **Priority:** High · **Window:** 2027-02-08 → 2027-03-31 · **Initiatives:** `I-1`, `I-2`
- **URL:** https://linear.app/akatsukii/project/aetheria-studio-genre-blueprint-and-director-console-cc0342852850
- **Milestones:**
  - `M3.1 2D Action-Roguelike Genre Blueprint` (Target: 2027-02-21)
  - `M3.2 wgpu Renderer & Browser Director Console` (Target: 2027-03-14)
  - `M3.3 End-to-End Agent Loop Benchmark & WASM Slice Export` (Target: 2027-03-31)

### `P-AKA-11` — Aetheria Scale — Wasmtime Scripting, Guardrails & Cloud QA
- **Status:** Backlog · **Priority:** Medium · **Window:** 2027-04-01 → 2027-06-30 · **Initiatives:** `I-1`, `I-3`
- **URL:** https://linear.app/akatsukii/project/aetheria-scale-wasmtime-scripting-guardrails-and-cloud-qa-bc906c4e41ef
- **Milestones:**
  - `M4.1 Deterministic Wasmtime/WIT Scripting & Hot Reload` (Target: 2027-04-30)
  - `M4.2 Declarative Content Pipeline & Asset Guardrails` (Target: 2027-05-31)
  - `M4.3 Distributed Bot Farm, Balance Sweeps & Multi-Agent Contracts` (Target: 2027-06-30)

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

Linear auto-generates weekly cycles on team `AKA`. Cycles **17–19** are staffed with plans and issues today; future cycles (**20–26+**) will pull directly from the milestone-organized backlog below.

### Cycle 17 (Current: 2026-12-20 → 2026-12-27) — `P-AKA-8` / `M1.1`

| Issue | Title | Status | Est | Labels |
| :--- | :--- | :--- | :--- | :--- |
| [`AKA-169`](https://linear.app/akatsukii/issue/AKA-169/purge-legacy-webgl-prototype-and-ratify-rfc-0001-architecture) | Purge legacy WebGL prototype & ratify RFC-0001 architecture blueprint | **Done** | 2 | `documentation`, `area:core` |
| [`AKA-170`](https://linear.app/akatsukii/issue/AKA-170/bootstrap-rust-cargo-workspace-ci-lints-and-determinism-compiler) | Bootstrap Rust Cargo workspace, CI lints & determinism compiler policy | Todo | 2 | `area:core`, `area:release` |
| [`AKA-171`](https://linear.app/akatsukii/issue/AKA-171/implement-aetheria-math-fixed-point-primitives-libm-canonical-math-and) | Implement `aetheria-math`: fixed-point primitives, `libm` canonical math & `ChaCha8Rng` streams | Todo | 3 | `area:sim`, `area:core` |
| [`AKA-172`](https://linear.app/akatsukii/issue/AKA-172/implement-aetheria-ecs-deterministic-world-stable-entityid-sorted) | Implement `aetheria-ecs`: deterministic `World`, stable `EntityId`, sorted queries & schema registry | Todo | 5 | `area:sim`, `area:core` |

### Cycle 18 (Next: 2026-12-27 → 2027-01-03) — `P-AKA-8` / `M1.2`

| Issue | Title | Status | Est | Blocked By |
| :--- | :--- | :--- | :--- | :--- |
| [`AKA-177`](https://linear.app/akatsukii/issue/AKA-177/implement-canonical-world-snapshotting-blake3-state-hashing-and-tick) | Implement canonical world snapshotting, `BLAKE3` state hashing & tick-to-tick semantic diff | Todo | 5 | `AKA-172` |
| [`AKA-188`](https://linear.app/akatsukii/issue/AKA-188/implement-aetheria-sim-fixed-timestep-runner-input-log-replay-and) | Implement `aetheria-sim`: fixed-timestep runner, input log replay & snapshot ring buffer | Todo | 5 | `AKA-177` |
| [`AKA-178`](https://linear.app/akatsukii/issue/AKA-178/implement-aetheria-spec-toml-prefabtablelevel-schema-compiler-and) | Implement `aetheria-spec`: TOML prefab/table/level schema compiler & ASCII tilemap parser | Todo | 3 | `AKA-172` |

### Cycle 19 (Upcoming: 2027-01-03 → 2027-01-10) — `P-AKA-8` / `M1.2` & `M1.3`

| Issue | Title | Milestone | Status | Est | Blocked By |
| :--- | :--- | :--- | :--- | :--- | :--- |
| [`AKA-189`](https://linear.app/akatsukii/issue/AKA-189/integrate-rapier2d-enhanced-determinism-and-cross-platform-determinism) | Integrate `rapier2d` (`enhanced-determinism`) & cross-platform determinism CI test suite | `M1.2` | Todo | 5 | `AKA-188` |
| [`AKA-190`](https://linear.app/akatsukii/issue/AKA-190/design-and-implement-aetheria-protocol-typed-commandquery-envelope-and) | Design & implement `aetheria-protocol`: typed command/query envelope & JSON Schema registry | `M1.3` | Todo | 3 | `AKA-188` |
| [`AKA-191`](https://linear.app/akatsukii/issue/AKA-191/implement-aetheria-cli-and-local-simulation-daemon-unix-socket-json) | Implement `aetheria-cli` & local simulation daemon (Unix socket JSON-RPC) | `M1.3` | Todo | 5 | `AKA-190` |

### Planned Backlog (Target Cycles 20+)

| Issue | Title | Project / Milestone | Est | Blocked By |
| :--- | :--- | :--- | :--- | :--- |
| [`AKA-193`](https://linear.app/akatsukii/issue/AKA-193/implement-rmcp-mcp-server-exposing-run-step-rewind-diff-query-and) | Implement `rmcp` MCP server exposing `run`, `step`, `rewind`, `diff`, `query` & `patch_component` | `P-AKA-8` / `M1.3` | 5 | `AKA-191` |
| [`AKA-192`](https://linear.app/akatsukii/issue/AKA-192/add-cross-platform-replay-determinism-benchmark-macos-arm64-vs-linux) | Add cross-platform replay determinism benchmark (macOS ARM64 vs Linux x86_64 vs `wasm32`) | `P-AKA-8` / `M1.3` | 3 | `AKA-189` |
| [`AKA-173`](https://linear.app/akatsukii/issue/AKA-173/implement-tier-0-semantic-perception-scene-graph-digest-spatial) | Implement Tier-0 semantic perception: scene-graph digest, spatial queries & collision/event logs | `P-AKA-9` / `M2.1` | 3 | — |
| [`AKA-174`](https://linear.app/akatsukii/issue/AKA-174/implement-tier-1-cpu-visual-perception-tiny-skia-annotated-frames) | Implement Tier-1 CPU visual perception: `tiny-skia` annotated frames, contact sheets & golden diffs | `P-AKA-9` / `M2.1` | 5 | — |
| [`AKA-175`](https://linear.app/akatsukii/issue/AKA-175/build-invariant-monitor-runtime-no-tunneling-bounds-economy-tick) | Build invariant monitor runtime (no-tunneling, bounds, economy, tick budget) with trace capture | `P-AKA-9` / `M2.2` | 5 | — |
| [`AKA-176`](https://linear.app/akatsukii/issue/AKA-176/build-static-level-reachability-and-solvability-solver-bfsa-key-lock) | Build static level reachability & solvability solver (BFS/A* key-lock graph on save) | `P-AKA-9` / `M2.2` | 5 | — |
| [`AKA-179`](https://linear.app/akatsukii/issue/AKA-179/build-synthetic-playtest-harness-scripted-regressions-coverage-guided) | Build synthetic playtest harness: scripted regressions, coverage-guided fuzzer & search bot | `P-AKA-9` / `M2.3` | 8 | — |
| [`AKA-180`](https://linear.app/akatsukii/issue/AKA-180/implement-counterexample-minimizer-delta-debugging-and-crash) | Implement counterexample minimizer (delta debugging) & crash clustering reporter | `P-AKA-9` / `M2.3` | 5 | — |
| [`AKA-181`](https://linear.app/akatsukii/issue/AKA-181/build-2d-action-roguelike-genre-blueprint-combat-rooms-projectiles) | Build 2D action-roguelike genre blueprint (combat, rooms, projectiles, loot, AI enemies) | `P-AKA-10` / `M3.1` | 8 | — |
| [`AKA-182`](https://linear.app/akatsukii/issue/AKA-182/implement-aetheria-render-wgpu-2d-spritetile-pipeline-with-offscreen) | Implement `aetheria-render` (`wgpu` 2D sprite/tile pipeline with offscreen readback) | `P-AKA-10` / `M3.2` | 5 | — |
| [`AKA-183`](https://linear.app/akatsukii/issue/AKA-183/build-web-director-console-timeline-scrubber-hitboxinvariant-overlays) | Build web Director Console (timeline scrubber, hitbox/invariant overlays, A/B variant knobs) | `P-AKA-10` / `M3.2` | 8 | — |
| [`AKA-184`](https://linear.app/akatsukii/issue/AKA-184/build-standalone-wasm-playable-slice-exporter-and-run-end-to-end-agent) | Build standalone WASM playable slice exporter & run end-to-end agent iteration benchmark | `P-AKA-10` / `M3.3` | 5 | — |
| [`AKA-185`](https://linear.app/akatsukii/issue/AKA-185/implement-aetheria-script-wasmtimewit-host-with-nan-canonicalization) | Implement `aetheria-script`: Wasmtime/WIT host with NaN canonicalization, fuel budgets & hot reload | `P-AKA-11` / `M4.1` | 8 | — |
| [`AKA-186`](https://linear.app/akatsukii/issue/AKA-186/build-declarative-content-pipeline-guardrails-schema-budgets-auto) | Build declarative content pipeline guardrails (schema budgets, auto-colliders, style consistency) | `P-AKA-11` / `M4.2` | 5 | — |
| [`AKA-187`](https://linear.app/akatsukii/issue/AKA-187/build-distributed-headless-bot-farm-parameter-sweep-optimizer-and) | Build distributed headless bot farm, parameter-sweep optimizer & multi-agent git worktree contracts | `P-AKA-11` / `M4.3` | 8 | — |

---

## 5. Planned Cadence Beyond Cycle 19

| Cycles | Target Dates | Focus |
| :--- | :--- | :--- |
| **Cycles 20–21** | Jan 10 – Jan 24, 2027 | Finish `P-AKA-8` (`M1.3`: `AKA-192`, `AKA-193`) & start `P-AKA-9` (`M2.1`: `AKA-173`, `AKA-174`) |
| **Cycles 22–23** | Jan 24 – Feb 7, 2027 | Complete `M2.2` invariants & reachability solvers (`AKA-175`, `AKA-176`) |
| **Cycles 24–26** | Feb 7 – Feb 28, 2027 | Complete `M2.3` synthetic bots & minimizer (`AKA-179`, `AKA-180`) + `M3.1` blueprint (`AKA-181`) |
| **Cycles 27–30** | Mar 1 – Mar 31, 2027 | Complete `M3.2` (`wgpu` + Director Console) & `M3.3` (WASM slice export + Horizon 1 benchmark) |
| **Apr – Jun 2027** | Horizon 2 (`I-3`) | Execute `P-AKA-11` (`M4.1` Wasmtime/WIT → `M4.2` guardrails → `M4.3` distributed bot farm & contracts) |

---

## 6. Issue Labels (`AKA`)

- New: `area:sim`, `area:protocol`, `area:perception`, `area:verify`, `area:scripting`, `area:viewer`, `area:blueprint`
- Reused: `area:core`, `area:agent`, `area:cli`, `area:release`, `documentation`
