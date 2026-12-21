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
    VIEWER["viewer/\n(TS/React Director Console)"] -. WebSocket .-> PROTO
    PROTO --> VERIFY["aetheria-verify\n(Invariants, Solvers, Bots)"]
    PROTO --> PERC["aetheria-perception\n(Semantic Digest + tiny-skia)"]
    PROTO --> RENDER["aetheria-render\n(wgpu 2D Pipeline)"]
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
| **Core** | Rust (Edition 2024, `rustc 1.100+`), native + `wasm32-unknown-unknown` |
| **ECS & State** | Custom deterministic `aetheria-ecs`, `postcard` snapshots, `blake3` checksums |
| **Math & Physics** | Fixed-point discrete economy (`i64`), `libm`, `ChaCha8Rng`, `rapier2d` (`enhanced-determinism`) |
| **Authoring** | TOML specs & tables + embedded ASCII/RLE tilemaps + `schemars` JSON Schema 2020-12 |
| **Scripting** | Tier-1 declarative Behavior IR · Tier-2 `wasmtime` + WIT (`nan_canonicalization`, fuel) |
| **Agent Surface** | `aetheria` CLI · `aetheriad` JSON-RPC 2.0 daemon · `rmcp` MCP server |
| **Perception & Viewer** | Tier-0 JSON digest · Tier-1 `tiny-skia` PNG · Tier-2 `wgpu` · TS/Vite/React `viewer/` |

---

## Status

> **Phase:** Architecture & Foundation (Legacy WebGL v0 prototype purged on 2026-12-21).

- **RFC:** [RFC-0001: Aetheria Architecture & Tech Stack Blueprint](docs/rfc/0001-aetheria-architecture.md)
- **ADRs:**
  - [ADR-0001: Core Tech Stack Selection](docs/adr/0001-tech-stack.md)
  - [ADR-0002: Determinism, Snapshotting & Structural Diffing](docs/adr/0002-determinism-and-snapshotting.md)
  - [ADR-0003: Two-Tier Scripting & Declarative Specs](docs/adr/0003-scripting-and-declarative-specs.md)
- **Roadmap & Linear Tracking:** [docs/roadmap.md](docs/roadmap.md)

## License

See [LICENSE](LICENSE).
