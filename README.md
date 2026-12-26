# Aetheria

> **An AI-native game engine whose best player is an agent: deterministic, text-driven, observable, and machine-verifiable.**

*The product is not the renderer. The product is the iteration loop.*

---

## Core Thesis

Traditional game engines are GUI-first. Aetheria inverts the stack into a **programmable, observable, deterministic simulation server** designed for coding agents as primary users — while humans sit in the creative director's chair steering taste via playable slices, A/B variants, and annotated clips.

1. **Deterministic World Model** — fixed 60 Hz integer ticks, hierarchical seeded RNG (`ChaCha8Rng`), replayable input logs, `postcard` snapshots, `BLAKE3` state checksums, and structural tick-to-tick diffs.
2. **Eyes & Hands (Token-Efficient Perception)** — Tier-0 semantic JSON digests (~200–800 tokens), Tier-1 CPU-rendered annotated contact sheets (`tiny-skia`, zero GPU), and Tier-2 `wgpu` rendering.
3. **Verification Harness** — save-time schema & BFS/A* reachability solvers, runtime invariant monitors, `rayon`-parallel synthetic playtest bots (scripted, fuzzer, search), and delta-debugging counterexample minimization.
4. **Text-Native Authoring** — diffable TOML specs + ASCII tilemaps in Git; every action exposed through one typed command registry across `aetheria` CLI, `aetheriad` JSON-RPC daemon, and `rmcp` MCP server.

---

## Architecture Overview

```mermaid
flowchart TD
    CLI["aetheria-cli\n(CLI + aetheriad + rmcp MCP)"] --> PROTO["aetheria-protocol\n(Commands + JSON Schema)"]
    VIEWER["viewer/\n(TS/React Director Console)"] -. WebSocket / HTTP .-> CLI
    PROTO --> VERIFY["aetheria-verify\n(Invariants, Solvers, Bots)"]
    PROTO --> PERC["aetheria-perception\n(Semantic Digest + tiny-skia)"]
    PROTO --> RENDER["aetheria-render\n(wgpu 31 6-Pass Graph + PostFX)"]
    PROTO --> BP["aetheria-blueprint\n(2D Action-Roguelike)"]
    RENDER --> SIM["aetheria-sim\n(Fixed-step Runner + Replay)"]
    PERC --> SIM
    VERIFY --> SIM
    BP --> SIM
    SIM --> SCRIPT["aetheria-script\n(Behavior IR + Wasmtime/WIT)"]
    SIM --> SPEC["aetheria-spec\n(TOML + ASCII Tilemaps)"]
    SIM --> PHYS["aetheria-physics\n(rapier2d enhanced-determinism)"]
    SIM --> ECS["aetheria-ecs\n(Deterministic World + Diff)"]
    SCRIPT --> ECS
    SPEC --> ECS
    PHYS --> MATH["aetheria-math\n(Fixed-Point, libm, RNG, BLAKE3)"]
    ECS --> MATH
```

## Tech Stack (2026)

| Layer | Technology |
| :--- | :--- |
| **Core** | Rust (Edition 2024, MSRV `1.98+`, pinned `1.100.x`), native + `wasm32-unknown-unknown` |
| **ECS & State** | Custom deterministic Sparse-Set `aetheria-ecs`, `postcard` snapshots, `blake3` checksums |
| **Math & Physics** | Fixed-point discrete economy (`i64` bp), `libm`, `ChaCha8Rng`, `rapier2d` (`enhanced-determinism`, no SIMD features) |
| **Authoring** | TOML specs & tables + embedded ASCII/RLE tilemaps + `schemars` 1.0 JSON Schema 2020-12 |
| **Scripting** | Tier-1 declarative Behavior IR · Tier-2 `wasmtime` + WIT (native-only `wasmtime-host`, fuel, NaN canonicalization) |
| **Agent Surface** | `aetheria` CLI · `aetheriad` JSON-RPC 2.0 daemon · `rmcp` MCP server |
| **Perception & Viewer** | Tier-0 JSON digest · Tier-1 `tiny-skia` PNG (bundled font) · Tier-2 `wgpu 31.0.1` (6-pass DAG, AgX, 2D SDF shadows) · TS/Vite/React `viewer/` |

---

## Status

> **Phase:** Implementation Complete — Horizons 1 through 7 + Path 1 Standalone 2D Engine delivered (2026-12-25; legacy WebGL v0 prototype purged on 2026-12-21).

Delivered baseline:
- Deterministic Rust workspace targeting native and `wasm32-unknown-unknown`, with a 10,000-tick cross-architecture determinism gate (`x86_64`, `ARM64`, `wasm32`).
- Typed command registry exposed through `aetheria` CLI, `aetheriad` JSON-RPC daemon, and clean-`stdio` MCP server (covering H1–H7 workflows including `asset.ingest`, `bench.agent`, `verify.feel`, `net.session`, `verify.net_fuzz`, `build.package`, and `profile.capture`).
- Tier-0 semantic perception, Tier-1 `tiny-skia` rendering, Tier-2 `wgpu` live surface & six-pass render graph with headless readback, `Normal2D` G-buffer, `aetheria-player`, `aetheria-audio`, and `aetheria-ui`.
- Invariant monitors, reachability solvers, synthetic playtests, counterexample minimization, parameter sweeps, distributed bot-farm sharding, worktree contracts, 12-task `bench.agent` suite, and `verify.feel` telemetry.
- Engine/game decoupling (`aetheria-gameplay`, `games/crypt_roguelike/`, `games/skybound_platformer/`), Wasmtime/WIT `aetheria:sim@0.2.0` cross-target scripting, `aetheria-net` rollback netcode with `net_fuzz`, `aetheria build` release packaging, opt-in profiling, and the TS/React Director Console.

Path 1 standalone 2D engine additions (on top of H1–H7):
- **Rendering & Motion (`aetheria-render`):** per-material WGSL effects, multi-layer parallax & camera rig (deadzone, lookahead, trauma shake, zoom), trail VFX, easing tweens, and sprite animation state machine.
- **Live WebGPU & WebAudio (`aetheria-wasm`, `viewer/`):** live 6-pass WebGPU canvas presenter driven by WASM render-scene exports, plus WebAudio DSP and adaptive music backend.
- **Pure-Rust Audio & Multi-Game Player (`aetheria-audio`, `aetheria-player`):** pure-Rust DSP mixer and adaptive music engine, plus multi-game `aetheria-player --project` shell.
- **Rich UI, Level Importers & Showcases (`aetheria-ui`, `aetheria-spec`, `games/`):** nine-slice panels, flex layout, UI tweens, rich text, LDtk/Tiled JSON level importers, and showcase polish across `games/crypt_roguelike` and `games/skybound_platformer` (parallax configs, feel invariants, and upgraded HUDs).
- **Native Desktop Player & Real Audio (`aetheria-player`, `aetheria-audio`):** cross-platform windowed `winit` + `wgpu::Surface` player (`--features native-desktop`), `cpal` stereo output sink, `symphonia` OGG/Vorbis/MP3/FLAC/WAV codec decoding (`--features audio-codecs`), and `gilrs` gamepad polling.

## Quickstart

```bash
# Browser Director Console (Live WebGPU 6-pass canvas + WebAudio DSP)
cd viewer && bun install && bun run sync-wasm && bun run dev

# Native Windowed Desktop Player (macOS / Windows / Linux, live wgpu + cpal + gilrs)
cargo run -p aetheria-player --features native-desktop -- --project games/skybound_platformer --windowed
cargo run -p aetheria-player --features native-desktop -- --project games/crypt_roguelike --windowed
```

- **Documentation Hub:** [docs/README.md](docs/README.md)
- **RFCs:**
  - [RFC-0001: Aetheria Architecture & Tech Stack Blueprint](docs/rfc/0001-aetheria-architecture.md)
  - [RFC-0002: Production Player Runtime, Multi-Genre Architecture, Agentic Benchmarks & Rollback Netcode](docs/rfc/0002-production-runtime-multi-genre-and-rollback.md) *(Implemented, H4–H7)*
- **ADRs:**
  - [ADR-0001: Core Tech Stack Selection](docs/adr/0001-tech-stack.md)
  - [ADR-0002: Determinism, Snapshotting & Structural Diffing](docs/adr/0002-determinism-and-snapshotting.md)
  - [ADR-0003: Two-Tier Scripting & Declarative Specs](docs/adr/0003-scripting-and-declarative-specs.md)
  - [ADR-0004: Agent Protocol, Session Lifecycle & Transport Hygiene](docs/adr/0004-agent-protocol-and-session-lifecycle.md)
  - [ADR-0005: Three-Tier Perception Pyramid & Shared `DrawList` IR](docs/adr/0005-perception-pyramid-and-drawlist-ir.md)
  - [ADR-0006: Verification Harness, Reachability Solvers & Synthetic QA](docs/adr/0006-verification-harness-and-synthetic-qa.md)
  - [ADR-0007: ECS Memory Model, `EntityId` Recycling & Schema Evolution](docs/adr/0007-ecs-memory-model-and-schema-evolution.md)
  - [ADR-0008: Modern `wgpu` Tier-2 Render Graph, Analytical 2D SDF Lighting & PostFX](docs/adr/0008-wgpu-render-graph-and-2d-lighting.md)
  - [ADR-0009: Live Player Runtime, 2D Art/Normal-Map Pipeline, Audio, Declarative UI & Meta Saves](docs/adr/0009-live-player-runtime-2d-art-audio-and-ui.md) *(Implemented, H4)*
  - [ADR-0010: Engine/Game Decoupling, WIT `aetheria:sim@0.2.0` & Cross-Target Script Parity](docs/adr/0010-engine-game-decoupling-and-cross-target-scripting.md) *(Implemented, H5)*
  - [ADR-0011: E2E Agentic Benchmarks, Automated AI Asset Ingestion & Game-Feel Telemetry](docs/adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md) *(Implemented, H6)*
  - [ADR-0012: Deterministic Rollback Netcode & Commercial Release Engineering](docs/adr/0012-deterministic-rollback-netcode-and-release-engineering.md) *(Implemented, H7)*
- **Specifications:**
  - [File Formats & Binary Snapshot Layout](docs/specs/file-formats.md)
  - [Command Protocol, CLI & Error Taxonomy](docs/specs/protocol-and-cli.md)
  - [`aetheria-blueprint` — 2D Action-Roguelike](docs/specs/blueprint-roguelike.md)
  - [CI Pipeline, Compiler Policy & Multi-Agent Studio Gates](docs/specs/ci-and-quality-gates.md)
  - [Horizons 4–7 Execution Spec (Swarm-Ready)](docs/specs/horizons-4-to-7-execution-spec.md) *(Delivered, H4–H7)*
- **Roadmap:** [docs/roadmap.md](docs/roadmap.md) *(H4–H7 Git-native, Delivered)*

## License

See [LICENSE](LICENSE).
