# RFC-0001: Aetheria — AI-Native Game Engine Architecture & Tech Stack Blueprint

- **Status:** Accepted (Baseline v0.1)
- **Date:** 2026-12-21
- **Authors:** Akatsuki Noh & Architecture Design Team
- **Linear Tracking:** Parent Initiative *Aetheria — AI-Native Game Engine* (see [`docs/roadmap.md`](../roadmap.md))
- **Related ADRs:**
  - [ADR-0001: Core Tech Stack Selection](../adr/0001-tech-stack.md)
  - [ADR-0002: Determinism, Snapshotting & Structural Diffing](../adr/0002-determinism-and-snapshotting.md)
  - [ADR-0003: Two-Tier Scripting & Declarative Specs](../adr/0003-scripting-and-declarative-specs.md)
  - [ADR-0004: Agent Protocol, Session Lifecycle & Transport Hygiene](../adr/0004-agent-protocol-and-session-lifecycle.md)
  - [ADR-0005: Three-Tier Perception Pyramid & Shared `DrawList` IR](../adr/0005-perception-pyramid-and-drawlist-ir.md)
  - [ADR-0006: Verification Harness, Reachability Solvers & Synthetic QA](../adr/0006-verification-harness-and-synthetic-qa.md)
  - [ADR-0007: ECS Memory Model, `EntityId` Recycling & Schema Evolution](../adr/0007-ecs-memory-model-and-schema-evolution.md)
- **Related Specifications:**
  - [Documentation Hub](../README.md) · [File Formats](../specs/file-formats.md) · [Protocol & CLI](../specs/protocol-and-cli.md) · [Blueprint Roguelike](../specs/blueprint-roguelike.md) · [CI & Quality Gates](../specs/ci-and-quality-gates.md)

---

## 1. Executive Summary & Reframe

> **"The product is not the renderer. The product is the iteration loop."**

Traditional game engines (Unity, Unreal, Godot) were built for human hands on a GUI surface: scene trees, inspector panels, drag-and-drop prefabs, and opaque binary scene state. Bolting a chat sidebar onto a GUI-first engine fails because coding agents are weak at mouse-driven spatial GUIs and strong at **text, diffs, deterministic commands, formal schemas, and fast feedback loops**.

**Aetheria** inverts the architecture. It is a **programmable, observable, deterministic simulation server** whose primary user is a coding agent and whose creative director is a human.

### Core Thesis

An AI-native game engine fuses four properties into one runtime:

1. **A Deterministic World Model** — integer fixed-timestep ticks (`tick` / `step` / `pause` / `rewind`), hierarchical seeded RNG, replayable input logs, and canonical `BLAKE3` state checksums. Same inputs produce bit-exact outputs across machines and platforms. Debugging, testing, replays, rollback netcode, and anti-cheat all fall out of this single invariant.
2. **Eyes and Hands (Token-Efficient Perception)** — first-class perception and input APIs rather than screenshots as an afterthought. Agents consume compact semantic scene digests, collision/event traces, and tick diffs first, falling back to CPU-rasterized annotated frames and contact sheets only when spatial judgment requires pixels.
3. **A Verification Harness** — game correctness made machine-checkable. Static solvers validate level reachability and schema budgets on save; runtime monitors enforce invariants; parallel synthetic playtest bots fuzz, search, and minimize counterexamples to minimal reproducer bundles.
4. **A Text-Native Authoring Surface** — every editor action is a typed CLI, JSON-RPC 2.0, or MCP command with a JSON Schema 2020-12 contract. The entire game project lives as diffable text in Git. Any visual editor or viewer is strictly a downstream lens over that state.

### Explicit Non-Goals (What We Will Not Build)

- **Not a GUI engine with an AI sidebar.** The renderer and Director Console never own authoritative state.
- **Not a one-shot "prompt → game" toy.** One-shot toys produce disposable slop. Aetheria optimizes for living games that stay coherent across 10,000+ agent commits.
- **Not a day-one general-purpose 3D engine.** We win a tight, fast, verifiable wedge first, then expand upward into 3D and distributed cloud QA while preserving clean trait boundaries.

---

## 2. Strategic Wedge & Evolution Path

### Horizon 1 — Wedge: 2D Top-Down Action-Roguelike & Tactical Dungeon Simulation

The proving ground and flagship blueprint (`aetheria-blueprint`) is a **2D top-down action-roguelike / tactical dungeon simulation**. This genre maximizes loop density and verifiability:

- **Continuous + discrete hybrid physics:** hurtboxes/hitboxes, projectile sweeps, knockback, dash i-frames, and wall sliding paired with discrete grid/room connectivity and key-lock progression.
- **Rich, cheaply checkable invariants:** no wall tunneling, bounded coordinates, non-negative economy, cooldown consistency, guaranteed room reachability, boss-room solvability, and finite tick budgets.
- **Extreme headless throughput:** `≥ 10,000` ticks/sec on a single CPU core without a GPU or display server — letting an agent simulate 10 minutes of gameplay (36,000 ticks) in under 4 seconds.
- **3D-extensible seams:** physics (`PhysicsBackend`), rendering (`RenderBackend`), and spatial queries (`SpatialIndex`) live behind clean traits so a future 3D backend (`rapier3d` + 3D `wgpu` pipeline) slots in without breaking ECS, protocol, replay, perception, or verification contracts.

### Horizon 2 — Scale: Sandboxed Scripting, Content Guardrails & Cloud QA

Once the Horizon 1 closed loop is rock-solid end-to-end:

- **Sandboxed Wasmtime/WIT scripting** with NaN canonicalization, per-tick fuel budgets, capability-scoped host APIs, and stateless-system hot reload.
- **Declarative content pipeline guardrails** enforcing asset memory budgets, auto-colliders, palette/style coherence, and dependency integrity on every save.
- **Distributed headless bot farms** running parameter sweeps, balance optimization, crash clustering, and visual regression diffs across thousands of seeds.
- **Multi-agent studio contracts** allowing parallel systems, level-design, narrative, and QA agents to collaborate via Git worktrees gated by deterministic verification CI.

---

## 3. Chosen Modern Tech Stack (2026)

Full trade-off matrices and rejected alternatives are documented in [ADR-0001](../adr/0001-tech-stack.md).

| Layer | Choice | Key Rationale |
| :--- | :--- | :--- |
| **Core Language** | **Rust (Edition 2024, MSRV `1.98+`, pinned `1.100.x` in `rust-toolchain.toml`)** | Memory safety, fearless parallelism (`rayon`), native speed, first-class `wasm32-unknown-unknown` target, and strong proc-macro/schema ecosystem. |
| **ECS** | **Custom deterministic Sparse-Set ECS (`aetheria-ecs`)** | Dense Sparse-Set columns with stable `EntityId(u32 index, u32 gen)`, min-index recycling, `BLAKE3`-derived `ComponentTypeId`, ID-sorted iteration, `schemars` 1.0 registry, `postcard` snapshots, and structural JSON diffing ([ADR-0007](../adr/0007-ecs-memory-model-and-schema-evolution.md)). |
| **Math & RNG** | **Integer ticks + fixed-point economy (`i64` bp) + `libm` + `ChaCha8Rng`** | Discrete ticks (`u64`), basis-points (`i64`) for HP/economy/damage, canonical `libm` transcendentals, signed-zero normalization, and hierarchical PRNG streams `H(world_seed, subsystem_id, tick)`. |
| **Physics (2D Wedge)** | **`rapier2d` (`enhanced-determinism`, `serde-serialize`; forbidding `simd-stable`, `simd-nightly`, `simd8`)** | Mature continuous collision detection (CCD) with cross-platform determinism mode and full serde snapshot support (including `NarrowPhase`, joints, and islands). Trait-wrapped for future `rapier3d`. |
| **Checksums & Hashing** | **`blake3`** | Fast, portable, cryptographic canonical world-state hash every N ticks for instant desync detection and replay verification. |
| **Serialization** | **`postcard` (ephemeral binary snapshots) + canonical JSON (wire/diff/replays)** | Compact, deterministic binary layout for ring-buffer checkpoints (`AETH` framing + `schema_hash` + `BLAKE3` MAC); canonical key-ordered JSON for diffs, traces, `.replay.json`, and agent APIs. |
| **Authoring Format** | **TOML specs/prefabs/tables + embedded ASCII/RLE tilemaps** | Human- and LLM-friendly, clean line-based `git diff`, zero YAML indentation hazards, validated against JSON Schema 2020-12 via `schemars` 1.0 ([File Formats](../specs/file-formats.md)). |
| **Scripting (2-Tier)** | **Tier 1: Declarative TOML → Behavior IR**<br>**Tier 2: `wasmtime 51.0.2` + WIT (native-only `wasmtime-host` feature)** | 80% of content is portable intent-level data. Custom logic runs in isolated Wasm with lean native features (`cranelift`, `runtime`, `std`; `wasm_threads` compiled out), `cranelift_nan_canonicalization(true)`, `relaxed_simd_deterministic(true)`, `consume_fuel(true)`, `memory_init_cow(false)`, zero ambient WASI, and stateless hot reload ([ADR-0003](../adr/0003-scripting-and-declarative-specs.md)). |
| **Agent Protocol & CLI** | **`aetheriad` daemon + `aetheria` CLI + `rmcp` MCP server** | Single typed command registry (`schemars` 1.0) compiled once into CLI flags, JSON-RPC 2.0 (Unix socket / stdio / WebSocket / Streamable HTTP), and official Rust MCP server ([ADR-0004](../adr/0004-agent-protocol-and-session-lifecycle.md)). |
| **Perception (Eyes)** | **Tier 0: Semantic JSON Digest**<br>**Tier 1: `tiny-skia` + bundled font (CPU)**<br>**Tier 2: `wgpu` (GPU)** | Zero-GPU CI/Docker support for Tier 0 & Tier 1 annotated contact sheets and hitbox overlays using a shared `DrawList` IR; GPU parity via `wgpu` (Vulkan/Metal/DX12/WebGPU; Lavapipe/WARP in CI) ([ADR-0005](../adr/0005-perception-pyramid-and-drawlist-ir.md)). |
| **Director Console** | **`viewer/` (TypeScript + Vite + React + WebSocket) + `wasm32` slice exporter** | Thin visual lens over `aetheriad` and exported replays. Humans scrub timelines, inspect overlays, test playable slices, and compare A/B variants in any browser. |
| **Parallelism & Build** | **`rayon` (bot farms) + `tokio` (daemon I/O) + `just`** | Strict separation between synchronous deterministic sim threads and async protocol/UI I/O. |

---

## 4. Layered Workspace & Crate Architecture

Aetheria is structured as a **12-crate Cargo workspace** plus the thin **`viewer/`** web package. Dependency flow is strictly unidirectional: **simulation crates never import rendering, windowing, audio, or UI crates.**

```mermaid
flowchart TD
    CLI["aetheria-cli\n(CLI binary + aetheriad + rmcp MCP)"] --> PROTO["aetheria-protocol\n(Command/Query envelopes + JSON Schema)"]
    VIEWER["viewer/\n(TS/React Director Console)"] -. WebSocket / HTTP JSON-RPC .-> CLI
    VIEWER -. Loads WASM .-> SLICE["wasm32 Playable Slice"]

    PROTO --> VERIFY["aetheria-verify\n(Invariants, Solvers, Bots, Minimizer)"]
    PROTO --> PERC["aetheria-perception\n(Tier-0 Digest + Tier-1 tiny-skia)"]
    PROTO --> RENDER["aetheria-render\n(Tier-2 wgpu 2D Pipeline)"]
    PROTO --> BP["aetheria-blueprint\n(2D Action-Roguelike Skeleton)"]

    RENDER --> SIM["aetheria-sim\n(Fixed-step Runner, Replay, Ring Buffer)"]
    PERC --> SIM
    VERIFY --> SIM
    BP --> SIM

    SIM --> SCRIPT["aetheria-script\n(Behavior IR + Wasmtime/WIT Host)"]
    SIM --> SPEC["aetheria-spec\n(TOML Compiler + ASCII Tilemap)"]
    SIM --> PHYS["aetheria-physics\n(rapier2d enhanced-determinism)"]
    SIM --> ECS["aetheria-ecs\n(Deterministic World, Registry, Diff)"]

    SCRIPT --> ECS
    SPEC --> ECS
    PHYS --> MATH["aetheria-math\n(Fixed-Point, libm, ChaCha8Rng, BLAKE3)"]
    ECS --> MATH
```

### Crate Responsibilities & Boundary Rules

| Crate | Responsibility | Forbidden Dependencies |
| :--- | :--- | :--- |
| `aetheria-math` | Tick clock types, fixed-point scalars (`Millicoin`, `BasisPoints`, `Fixed32`), `libm` wrappers, deterministic `RngStream` (`ChaCha8Rng`), `StateHash` (`blake3`). | `std::time::Instant`, `std::thread`, `rand::thread_rng`, I/O. |
| `aetheria-ecs` | Deterministic `World`, `EntityId(index, gen)`, dense component columns, sorted query iterators, `ComponentMeta` + `schemars` registry, `postcard` snapshot/restore, structural JSON diff. | Physics, rendering, async runtimes, filesystem. |
| `aetheria-physics` | `PhysicsBackend` trait + `Rapier2dBackend` (`enhanced-determinism`, `serde-serialize`), CCD, deterministic collision event queue sorted by `(entity_a, entity_b)`. | Rendering, scripting, I/O, `simd-stable`, `simd-nightly`, `simd8`. |
| `aetheria-spec` | TOML parser, `schemars` validator, ASCII/RLE tilemap compiler, prefab inheritance resolver, declarative weapon/enemy/room IR builder. | Rendering, network, wall-clock time. |
| `aetheria-script` | Tier-1 compiled Behavior IR VM + `ScriptHost` trait + Tier-2 `wasmtime` WIT runtime gated behind native-only `wasmtime-host` feature (`cranelift_nan_canonicalization`, `relaxed_simd_deterministic`, fuel metering, stateless hot reload). | Ambient WASI, filesystem, network, clocks. |
| `aetheria-sim` | Core simulation runner: fixed 60 Hz tick driver, input log record/replay, snapshot ring buffer, `run()`/`step()`/`rewind()`/`diff()` API, telemetry & event buffer. | `wgpu`, `tiny-skia`, `tokio`, UI. |
| `aetheria-perception` | Shared `DrawList` IR, Tier-0 semantic scene-graph digest, spatial queries, event summaries, and Tier-1 CPU rasterizer (`tiny-skia` + bundled deterministic font) producing annotated PNG frames, contact sheets, and golden diffs. | `wgpu`, GPU drivers, windowing, host OS fonts. |
| `aetheria-verify` | Static save-time validators, runtime invariant evaluators, region-compressed BFS/A* reachability & key-lock solver, `rayon`-parallel bots (scripted, fuzzer, search), delta-debugging minimizer. | GPU drivers, UI. |
| `aetheria-render` | Tier-2 `wgpu` 2D sprite/tile/overlay renderer with offscreen readback and browser WebGPU/WebGL2 support. Purely consumes immutable `WorldSnapshot` pairs, `DrawList` IR, and downstream `PresentationCue` events. | Mutation of simulation state. |
| `aetheria-protocol` | Single source of truth for typed commands, queries, responses, error codes, capability scopes, and auto-generated JSON Schema 2020-12 descriptors. | Direct GPU access. |
| `aetheria-blueprint` | Opinionated 2D action-roguelike starter skeleton (rooms, doors, player controller, combat, projectiles, loot, AI states, invariant pack, reference bots). | Hardcoded UI. |
| `aetheria-cli` | Ships `aetheria` CLI binary, `aetheriad` local Unix-socket/HTTP daemon, and `rmcp` MCP stdio/HTTP server. | Game-specific hacks outside `blueprint`. |

---

## 5. Deterministic World Model & Time-as-an-API

### 5.1 Fixed-Timestep Execution Contract

- **Tick rate:** Fixed integer `TICK_HZ = 60` (`dt = 1/60 s` logical constant). Variable frame delta `dt` never enters simulation crates.
- **Canonical tick pipeline:** Each tick `t` executes strictly in topological phase order:
  1. `InputIngest` — decode deterministic `InputFrame` sorted by `PlayerId`.
  2. `ScriptPreStep` — execute Tier-1 Behavior IR & Tier-2 Wasm systems within fuel budget.
  3. `GameplayIntent` — apply movement, dash, attack, cooldown, and economy mutations (fixed-point integers).
  4. `PhysicsStep` — run `rapier2d` step; emit collision/sensor events sorted by `(EntityId, EntityId, Kind)`.
  5. `CombatAndState` — resolve damage, status effects, deaths, spawns, room transitions, and loot drops.
  6. `InvariantCheck` — evaluate active runtime invariants; record violations with tick + entity IDs + context.
  7. `HashAndCheckpoint` — optionally compute `blake3` state hash and push `postcard` snapshot to ring buffer.

### 5.2 `Time-as-an-API` Core Signature

```rust
pub struct RunRequest {
    pub seed: u64,
    pub start_tick: Tick,
    pub ticks: u64,
    pub inputs: InputScript,             // sparse tick -> InputFrame list
    pub invariants: Vec<InvariantId>,    // subset or "all"
    pub checkpoint_every: u64,           // ring buffer stride (0 = endpoints only)
    pub capture: CaptureSpec,            // digest ticks, frame ticks, event filter
}

pub struct RunReport {
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub final_hash: StateHash,           // 32-byte BLAKE3 hex
    pub tick_hashes: Vec<(Tick, StateHash)>,
    pub elapsed_wall_ms: u64,
    pub ticks_per_sec: f64,
    pub telemetry: TelemetrySummary,     // min/p95/max tick us, entity counts, mem
    pub events: Vec<SimEvent>,           // bounded, filterable event stream
    pub violations: Vec<InvariantViolation>,
    pub observations: Vec<Observation>,  // Tier-0 digests and/or Tier-1 artifact refs
}
```

### 5.3 Rewind, Replay & Structural Diff

- **Ring buffer checkpoints:** O(1) seek to any retained checkpoint, then deterministic fast-forward replay of stored `InputFrame`s to any exact target tick.
- **`world.diff(tick_a, tick_b)`:** Produces a compact, token-efficient structural diff listing only:
  - `spawned`: entity IDs + archetype/prefab tag
  - `despawned`: entity IDs + reason
  - `modified`: `{ entity_id, component, field, from, to }` (numeric floats rounded only for display when requested, raw bits available in strict mode)
  - `events_between`: summary counts + notable event IDs
  - `hash_a`, `hash_b`
- **Cross-platform CI gate:** Every PR replays a canonical 10,000-tick blueprint scenario on **macOS ARM64**, **Linux x86_64**, and **`wasm32-unknown-unknown`**. Mismatched `BLAKE3` hashes fail CI immediately.

### 5.4 Coordinate System, Units & Presentation Boundary

- **Y-down screen-aligned 2D coordinates:** `(0.0, 0.0)` top-left, `+X` East, `+Y` South, `1 tile = 16.0` world units ([ADR-0005 §2](../adr/0005-perception-pyramid-and-drawlist-ir.md)).
- **Explicit units:** `_ticks` (`TICK_HZ = 60`), `_bp` (`i64` basis points, `100 bp = 1.00` unit) for HP/damage/economy/drop weights, and finite normalized `f32` (`-0.0` → `+0.0`) for spatial physics.
- **Authoritative vs presentation:** `hitstop_ticks` and `invuln_ticks` are authoritative simulation state inside `BLAKE3` hashes. Audio SFX triggers, screen shake, cosmetic particles, and render interpolation (`alpha ∈ [0, 1]`) are purely downstream consumers of `PresentationCue` events and never affect hashes. See [Blueprint Specification](../specs/blueprint-roguelike.md).

See [ADR-0002](../adr/0002-determinism-and-snapshotting.md) for compiler flags, Clippy bans, `NarrowPhase` snapshotting, and `postcard` rules.

---

## 6. Text-Native Authoring & Command Surface

### 6.1 Game Project Layout (100% Diffable Text)

```text
my-roguelike/
├── game.toml                  # Project manifest, tick rate, budgets, blueprint version
├── tables/
│   ├── weapons.toml           # Declarative weapon specs
│   ├── enemies.toml           # Enemy archetypes & tuning knobs
│   └── loot.toml              # Drop weights (integer basis points, sum == 10000)
├── prefabs/
│   ├── player.toml            # Component composition with typed defaults
│   └── chest.toml
├── levels/
│   ├── floor_01_hub.toml      # Metadata + ASCII tilemap + entity spawn table
│   └── floor_01_boss.toml
├── invariants/
│   └── core.toml              # Declarative invariant assertions & budgets
├── scripts/
│   └── boss_phase2.wasm       # Optional Tier-2 WIT component
├── scripts_src/               # Source for custom Wasm components
└── replays/
    └── regression_wall_clip.replay.json
```

### 6.2 Example Declarative Specs

**Weapon intent spec (`tables/weapons.toml`):**

```toml
[weapon.pulse_carbine]
display_name = "Pulse Carbine"
rarity = "rare"
pattern = "burst"
burst_count = 3
burst_spacing_ticks = 4      # 66.7ms at 60Hz
cooldown_ticks = 24          # 0.4s at 60Hz
projectile_prefab = "bolt_energy"
damage_bp = 1200             # 12.00 fixed-point units
stamina_cost_bp = 800
knockback_impulse = 140
```

**Room spec with embedded ASCII tilemap (`levels/floor_01_hub.toml`):**

```toml
[level]
id = "floor_01_hub"
tile_size = 16
theme = "crypt_slate"
entry = "spawn_main"
exit = "door_east"

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"E" = "spawn:slime_basic"
"K" = "spawn:key_bronze"
"D" = "door_locked:key_bronze"
"X" = "door_exit"

layout = """
################
#P...#....E....#
#....D...###...#
#..K.#....#....#
#....#....#...X#
################
"""
```

### 6.3 Core Typed Command Catalog (CLI / JSON-RPC / MCP)

Every command shares one typed Rust struct (`schemars` 1.0 + `serde`), guaranteeing exact parity across `aetheria <namespace> <cmd>`, `aetheriad` JSON-RPC 2.0, and `rmcp` MCP tools. Below is the core subset — the full **9-namespace, 36-command catalog**, error taxonomy (`ERR_*`), CLI exit codes, and `Diagnostic` schema live in [Protocol & CLI Spec](../specs/protocol-and-cli.md) and [ADR-0004](../adr/0004-agent-protocol-and-session-lifecycle.md).

> **Verified Wave 5 / Wave 6 Baseline:** Zero-glue `aetheria-wasm` (`target/wasm32-unknown-unknown/release/aetheria_wasm.wasm`) matches all **11/11** native macOS ARM64 10,000-tick `BLAKE3` hashes byte-for-byte via `scripts/verify_wasm_determinism.mjs` and powers the `viewer/` Director Console. Native-only `WasmtimeScriptHost` (`wasmtime 51.0.2`, features `cranelift`, `runtime`, `std`) enforces deterministic NaN canonicalization, fuel metering, memory caps, and atomic hot-reload rollback.

| Command | Purpose | Key Return Fields |
| :--- | :--- | :--- |
| `world.load` | Load project directory, compile specs, validate schemas & static invariants. | `world_id`, `tick`, `hash`, `warnings`, `validation_report` |
| `world.step` | Advance simulation by `n` ticks (default 1) with optional `InputFrame`s. | `tick`, `hash`, `events`, `violations` |
| `world.run` | Execute bounded scenario (`ticks`, `inputs`, `seed`, `capture`). | `RunReport` |
| `world.rewind` | Seek deterministically to `target_tick` via ring buffer + replay. | `tick`, `hash`, `restored_from_checkpoint` |
| `world.diff` | Structural component/entity diff between `tick_a` and `tick_b`. | `WorldDiff` |
| `entity.spawn` | Spawn entity from prefab with typed component overrides. | `entity_id`, `hash` |
| `entity.query` | Filter entities by components, tags, or spatial AABB/circle. | `entities[]` (paginated, deterministic ID order) |
| `entity.patch_component` | Apply validated JSON patch to a component field on an entity. | `entity_id`, `component`, `previous`, `current`, `hash` |
| `spec.validate` | Run schema, reference, budget, and reachability validation on save. | `ok`, `diagnostics[]` (file, line, rule, fix hint) |
| `verify.invariants` | Evaluate invariant suite over current state or replay log. | `passed`, `violations[]` |
| `verify.reachability` | Run BFS/A* + key-lock progression solver on a level or seed range. | `reachable`, `solution_path`, `unreached_targets`, `softlocks` |
| `verify.playtest` | Launch parallel synthetic bots (`scripted` / `fuzz` / `search`). | `sessions`, `win_rate`, `crash_clusters`, `minimized_repros` |
| `perceive.digest` | Emit Tier-0 token-efficient semantic digest for current tick or window. | `SemanticDigest` JSON (~200–800 tokens) |
| `perceive.frame` | Render Tier-1 CPU annotated frame or multi-tick contact sheet (PNG). | `artifact_path`, `legend`, `annotations[]`, `golden_diff_pct` |
| `slice.export` | Export standalone playable `wasm32` slice bundle or replay clip for human review. | `bundle_path`, `manifest`, `viewer_url` |

---

## 7. Token-Efficient Perception Specification

Raw 1080p screenshots burn thousands of tokens while hiding exact entity IDs, velocities, hitbox intersections, and frame-to-frame deltas. Aetheria uses a **three-tier perception pyramid**:

### Tier 0 — Semantic Digest (Default, ~200–800 tokens)

```json
{
  "tick": 413,
  "state_hash": "9f2a84c1...",
  "level": "floor_01_hub",
  "player": {
    "id": "e1",
    "pos": [112.5, 48.0],
    "vel": [2.0, 0.0],
    "hp_bp": 8000,
    "max_hp_bp": 10000,
    "state": "dash",
    "cooldowns_ticks": { "dash": 14, "primary": 0 }
  },
  "nearby_entities": [
    { "id": "e14", "prefab": "slime_basic", "rel": [28.0, -4.0], "dist": 28.3, "hp_bp": 2000, "state": "chase" },
    { "id": "e7",  "prefab": "wall_solid",  "rel": [6.5, 0.0],   "dist": 6.5,  "overlap": true }
  ],
  "events_this_tick": [
    { "type": "collision_penetration", "a": "e1", "b": "e7", "depth": 1.75, "normal": [-1.0, 0.0] }
  ],
  "violations": [
    { "rule": "no_wall_tunneling", "severity": "error", "entities": ["e1", "e7"], "detail": "penetration 1.75 > max 1.0" }
  ],
  "diff_summary": { "modified": 3, "spawned": 0, "despawned": 0 },
  "omitted_entities": 0,
  "omitted_events": 0
}
```

### Tier 1 — CPU Annotated Frames & Contact Sheets (`tiny-skia`)

When spatial feel, readability, or visual overlap must be inspected (including in headless Docker/CI with no GPU):

- Renders clean flat/sprite layers plus toggleable semantic overlays: entity ID tags (`e1`, `e14`), AABB/circle hitboxes vs hurtboxes, velocity vectors, navmesh tiles, and red highlight rings on invariant violations.
- **Contact sheets:** 4–12 keyframes stitched into one PNG with tick headers and structured legend JSON (e.g., *"5 frames around tick 413: player `e1` hitbox clipped wall `e7` on frame 3"*).
- **Golden visual diffs:** Pixel-threshold diff PNG + percentage delta + bounding box of changed region against a committed baseline build.

### Tier 2 — Full `wgpu` Visual Rendering

High-fidelity GPU rendering ([ADR-0008](../adr/0008-wgpu-render-graph-and-2d-lighting.md)) gated behind the `wgpu-backend` feature (`wgpu 31.0.1`, zero `unsafe` via `bytemuck` + `pollster`): a 6-pass Render Graph DAG (`scene_hdr_pass` → `lighting_2d_pass` → `bloom_downsample_pass` → `bloom_upsample_pass` → `post_tonemap_pass` → `overlay_debug_pass`) combining unified instanced Uber-SDF primitives, a GPU `96×48` 5×7 bitmap font atlas, analytical 2D box-SDF soft shadows, Dual-Kawase bloom, AgX/ACES Filmic/Reinhard/Linear tonemapping, and crisp post-tonemap debug overlays. Runs headless on Apple Metal locally, Mesa **Lavapipe** in Linux CI (`gpu-lavapipe-ci`), and WARP on Windows CI, with automatic `SoftwareDrawListBackend` fallback.

---

## 8. Verification Harness & Synthetic Playtesting

### 8.1 Static Validators (Save-Time, `< 100 ms` target)

- **Schema & reference integrity:** Every TOML file validates against `schemars` JSON Schema 2020-12; prefab references, loot weight sums, and tag names resolve with exact `file:line` diagnostics.
- **Reachability & key-lock solver:** Builds a directed state graph over `(room, tile_region, collected_keys_bitmask)` and runs BFS/A* to verify:
  - Spawn can reach every mandatory objective and the exit.
  - No key is trapped behind the door it unlocks.
  - Corridor widths exceed `player_hitbox_diameter * safety_margin`.

### 8.2 Runtime Invariant Monitors

Invariants are evaluated every tick in `verify` and `playtest` modes (zero-cost compiled out in shipping release if desired):

- **Physics:** `no_wall_tunneling`, `no_out_of_bounds`, `finite_transforms` (no `NaN`/`Inf`).
- **Economy & Progression:** `non_negative_currency`, `hp_within_bounds`, `cooldowns_monotonic`.
- **Performance:** `tick_budget_us <= 2000` (leaves >8x headroom at 60 Hz).
- **Lifecycle:** `no_orphan_projectiles`, `entity_cap_respected`.

### 8.3 Three Synthetic Bot Classes (`rayon`-Parallel)

1. **Scripted Regression Bots:** Re-run committed `.replay.json` input logs against new commits; assert final `BLAKE3` hash or invariant pass conditions.
2. **Coverage-Guided Fuzzers:** Mutate action sequences biased toward unseen `(room_id, state_bucket, event_kind)` fingerprints; expose edge-case crashes, softlocks, and tunneling bugs.
3. **Goal-Directed Search Bots:** Lightweight utility/A* agents attempting to clear levels across hundreds of seeds. Emit balance metrics: **win rate**, **mean time-to-clear**, **damage taken**, **TTK distribution**, and flagged **"unbeatable seed" reports**.

### 8.4 Counterexample Minimization & Crash Clustering

When a bot triggers a failure at tick 4,820, Aetheria runs **delta debugging** on the input script to strip irrelevant actions while preserving the exact invariant violation signature — shrinking a 5,000-tick trace into a 30-tick deterministic reproducer committed straight to `replays/`. Failures are clustered by `(violation_rule, top_entity_prefabs, stack_or_system_phase)`.

---

## 9. Sandboxed Scripting, Content Guardrails & Multi-Agent Architecture

Full details in [ADR-0003](../adr/0003-scripting-and-declarative-specs.md).

- **Tier 1 (Declarative IR):** Weapons, abilities, loot tables, waves, rooms, and invariants compile from TOML into compact data structures interpreted deterministically inside `aetheria-sim`.
- **Tier 2 (`wasmtime` + WIT Component Model):** Custom gameplay systems implement a narrow capability-scoped interface:

```wit
package aetheria:sim@0.1.0;

interface host {
    record entity-id { index: u32, gen: u32 }
    record vec2 { x: f32, y: f32 }

    // Read-only world queries (bounded & canonical EntityId order)
    get-pos: func(id: entity-id) -> option<vec2>;
    get-hp-bp: func(id: entity-id) -> option<i64>;
    query-radius: func(center: vec2, radius: f32, tag: string, max-results: u32) -> list<entity-id>;

    // Explicit mutation intents queued for the canonical tick phase
    apply-impulse: func(id: entity-id, dx: f32, dy: f32);
    spawn-prefab: func(prefab: string, pos: vec2) -> option<entity-id>;
    emit-event: func(kind: string, payload-json: string);

    // Deterministic subsystem PRNG (maps to RngSubsystem::Script + stream)
    rng-next-u32: func(stream: u32) -> u32;
}

world gameplay-system {
    import host;
    export on-tick: func(tick: u64, dt-ticks: u32) -> result<_, string>;
}
```

- **Host-boundary & `wasm32` guardrails:** All floats passed from guest to host are validated finite and signed-zero normalized; `query-radius` clamps `max-results` (`<= 128`); `wasmtime` is gated behind native-only feature `wasmtime-host` so Tier-1 slices compile cleanly to `wasm32-unknown-unknown` ([ADR-0003](../adr/0003-scripting-and-declarative-specs.md)).
- **Hot reload without state loss:** Scripts are **stateless systems** over host ECS state. Reloading a compiled `.wasm` module swaps the component instance atomically between ticks while leaving world memory intact.
- **Content guardrails:** Every procedural/AI asset passes budget checks (dimensions, triangle/sprite count, memory cap, collider complexity, palette distance) declared in `game.toml` and `assets/manifest.toml`.
- **Security & operational guardrails:** Daemon binds to Unix socket (`0600`) or `127.0.0.1` by default, enforces project-root path canonicalization against `..`/symlink escapes, scopes commands by capability (`read`, `mutate`, `verify`, `export`, `admin`), and routes all `tracing` logs strictly to `stderr` to preserve clean MCP `stdio` framing ([ADR-0004](../adr/0004-agent-protocol-and-session-lifecycle.md)).
- **Multi-agent studio contracts:** Specialized sub-agents (systems, level design, balance, QA) operate in isolated **Git worktrees**, each modifying strictly scoped paths and gated by the deterministic CI pipeline before merge ([CI & Quality Gates](../specs/ci-and-quality-gates.md)).

---

## 10. The Human Director Console

Taste cannot and should not be automated. The engine serves humans by making **creative steering cheap**:

- **Playable WASM slices in minutes:** Export any branch or A/B variant to a single browser-runnable bundle.
- **Director Console (`viewer/`):** Thin React/TypeScript web UI attached to `aetheriad` over WebSocket providing:
  - Live timeline scrubber backed by `world.rewind` / `world.step`.
  - Toggleable hitbox, hurtbox, navmesh, entity-ID, and invariant-violation overlays.
  - Parameter knob drawer bound directly to `tables/*.toml` schemas for instant live tuning.
  - Side-by-side **A/B variant comparison** with annotated contact-sheet clips and agent decision summaries (*"Variant A increases enemy telegraph by 6 ticks; win rate rose 38% → 61%"*).

---

## 11. Quantitative Performance & Loop-Quality Targets (The Moat)

| Metric | Horizon 1 Target | How Measured |
| :--- | :--- | :--- |
| **Headless sim throughput** | `≥ 10,000 ticks/sec` single-core | Blueprint dungeon with 200 active entities (release build) |
| **Snapshot / restore latency** | `< 0.5 ms` p95 | `postcard` round-trip of full 2D level state |
| **Save → static validation & reachability** | `< 100 ms` p95 | `aetheria spec validate` on 10-room floor |
| **Tier-0 semantic digest size** | `200 – 800 tokens` | Default `perceive.digest` JSON payload |
| **Tier-1 annotated contact sheet** | `< 150 ms` CPU-only | `tiny-skia` 8-frame sheet in headless Docker |
| **Time-to-first-playable slice** | `< 5 min` | New blueprint project → browser WASM bundle |
| **Time-to-verified-fix** | `< 60 s` | Agent edit → repro replay + invariant suite pass |
| **Cross-platform determinism** | **0 desyncs / 10,000 ticks** | macOS ARM64 vs Linux x86_64 vs `wasm32` `BLAKE3` match |

---

## 12. Phased Delivery Roadmap

Work is tracked in Linear under the parent initiative **Aetheria — AI-Native Game Engine**:

| Horizon | Project | Milestones | Target Window |
| :--- | :--- | :--- | :--- |
| **Horizon 1** | **Aetheria Core — Deterministic Simulation & Protocol** | M1.1 Workspace & ECS · M1.2 Time-Travel, Physics & Specs · M1.3 Daemon, CLI & MCP | Dec 2026 – Jan 2027 |
| **Horizon 1** | **Aetheria Eyes & Verify — Perception & Synthetic QA** | M2.1 Semantic & CPU Visual Perception · M2.2 Invariants & Solvers · M2.3 Bots & Minimizer | Jan – Feb 2027 |
| **Horizon 1** | **Aetheria Studio — Genre Blueprint & Director Console** | M3.1 2D Action-Roguelike Blueprint · M3.2 `wgpu` & Director Console · M3.3 Loop Benchmark & WASM Slice | Feb – Mar 2027 |
| **Horizon 2** | **Aetheria Scale — Wasmtime Scripting, Guardrails & Cloud QA** | M4.1 Wasmtime/WIT Hot Reload · M4.2 Content Guardrails · M4.3 Distributed Bot Farm & Contracts | Apr – Jun 2027 |
| **Horizon 3** | **Aetheria Tier-2 & Cross-Arch CI Gate** | Modern `wgpu 31.0.1` 6-pass graph ([ADR-0008](../adr/0008-wgpu-render-graph-and-2d-lighting.md)) · 3-arch determinism artifact gate (`x86_64`/`ARM64`/`wasm32`) · `gpu-lavapipe-ci` | Verified 2026-12 |

See [`docs/roadmap.md`](../roadmap.md) for live Linear IDs, issue dependencies, and weekly Cycle plans.
