# RFC-0002: Aetheria v0.2–v0.5 — Production Player Runtime, Multi-Genre Architecture, Agentic Benchmarks & Deterministic Rollback Netcode

- **Status:** Proposed
- **Date:** 2026-12-22
- **Tracking:** Git-native documentation & execution spec ([Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md)) — no external issue tracker
- **Supersedes / Extends:** Extends [RFC-0001](0001-aetheria-architecture.md) (Baseline v0.1, Horizons 1–3)
- **Related ADRs:**
  - Existing: [ADR-0001](../adr/0001-tech-stack.md)–[ADR-0008](../adr/0008-wgpu-render-graph-and-2d-lighting.md)
  - New: [ADR-0009](../adr/0009-live-player-runtime-2d-art-audio-and-ui.md) · [ADR-0010](../adr/0010-engine-game-decoupling-and-cross-target-scripting.md) · [ADR-0011](../adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md) · [ADR-0012](../adr/0012-deterministic-rollback-netcode-and-release-engineering.md)
- **Related Specifications:**
  - [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md) · [File Formats](../specs/file-formats.md) · [Protocol & CLI](../specs/protocol-and-cli.md) · [CI & Quality Gates](../specs/ci-and-quality-gates.md)

---

## 1. Executive Summary & Strategic Framing

> **"Horizons 1–3 proved the iteration loop. Horizons 4–7 prove the loop ships real, commercial-grade 2D games."**

Aetheria's baseline implementation (Horizons 1–3) delivered a rare foundation: a 13-crate deterministic Rust engine with a 10,000-tick cross-architecture `BLAKE3` parity gate (`x86_64`, `ARM64`, `wasm32`), a 9-namespace / 36-command typed protocol (CLI, `aetheriad` JSON-RPC 2.0, clean-`stdio` `rmcp` MCP), a three-tier perception pyramid (Tier-0 JSON digest, Tier-1 `tiny-skia`, Tier-2 headless `wgpu 31.0.1` 6-pass DAG), invariant monitors, key-lock reachability solvers, `rayon` playtest bots, `ddmin` counterexample minimization, parameter sweeps, and sandboxed Wasmtime/WIT scripting.

Yet a brutally honest audit shows why Aetheria is currently a **simulation and QA powerhouse** rather than a **shippable game engine**:

1. **Headless-only Tier-2 rendering:** The `wgpu` 6-pass DAG renders offscreen PNGs, while the browser `viewer/` still blits `tiny-skia` CPU RGBA frames (`480×320`).
2. **No production 2D art, audio, or UI pipeline:** `SpriteAtlas` only contains a `96×48` 5×7 ASCII font; there is no external PNG/WebP sprite loader, animation state machine, auto-tiling, 2D normal-mapped lighting, MSDF fonts, GPU particles, real audio mixing, declarative HUD/menus, gamepad mapping, or meta-progression save files.
3. **Blueprint coupling & scripting asymmetry:** Reusable gameplay mechanics live inside `aetheria-blueprint/src/hooks.rs` (1,334 lines) with roguelike-specific `InputFrame` buttons; `aetheria:sim@0.1.0` exposes only 7 host calls; and `wasmtime-host` is native-only, creating a dev-vs-browser parity gap.
4. **Unmeasured agentic throughput & manual asset prep:** We have deterministic replay gates, but no standardized benchmark measuring how reliably and cheaply an agent completes real edit → perceive → verify → rewind/diff → ship tasks, and no automated ingestion pipeline turning raw AI-generated art/audio into palette-locked, normal-mapped, content-addressed assets.
5. **Unclaimed determinism dividend:** The engine already possesses every prerequisite for GGPO/GGRS-style rollback multiplayer, yet has no networking crate or fault-injection CI fuzzing.

**Dogfooding Thesis:** Aetheria will **not** grow by cloning Unity or Godot feature checklists in a vacuum. Every horizon from Horizon 4 onward is anchored to a **real playable game artifact** or **measurable end-to-end production loop**.

### Architectural Invariants Carried Forward (Non-Negotiable)

All Horizons 4–7 work preserves RFC-0001's hard invariants:

- **Strict unidirectional dependencies:** Simulation crates (`aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim`, `aetheria-gameplay`) never depend on rendering, windowing, audio, UI, or networking transports.
- **Zero `unsafe` workspace-wide:** `unsafe_code = "deny"` across all existing and new crates.
- **`wasm32-unknown-unknown`-clean defaults:** Native-only backends (`winit`, `kira`, `wasmtime`, UDP) are strictly feature-gated or trait-separated.
- **Bit-exact 60 Hz simulation:** Discrete ticks (`u64`), `i64` basis points (`_bp`), `libm`, `ChaCha8Rng`, `postcard` checkpoints, `BLAKE3` hashes, and zero `-0.0`/`NaN` drift.
- **Purely downstream presentation & meta state:** Rendering, normal-mapped lighting, particles, interpolation, audio SFX/BGM, screen shake, UI animation, and player progression saves (`*.save.json`) never mutate or enter simulation `BLAKE3` hashes.
- **Single-source-of-truth protocol:** Every new engine capability is defined once in `aetheria-protocol` (`schemars` 1.0 JSON Schema 2020-12) and exposed uniformly through CLI, `aetheriad`, and `rmcp` MCP.

---

## 2. Comparison with Modern Game Engines

| Dimension | Unity / UE5 | Godot 4 | Bevy (Rust) | Aetheria Baseline (H1–H3) | **Aetheria Target (H4–H7)** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Primary User / Paradigm** | GUI-first (human editors) | Lightweight GUI-first | Code-first (Rust devs) | **Text/CLI/MCP-first (Agent + Director)** | Same — deepened with E2E agentic benchmarks & asset ingest |
| **Cross-Arch Determinism & Time-Travel** | Very weak (opaque physics/float drift) | Weak | Weak (parallel ECS default) | **S-tier:** 60 Hz integer ticks, `BLAKE3`, 3-arch 10k-tick parity, O(1) rewind & diff | Maintained across live gameplay, multi-genre scripts & rollback |
| **AI Observability & Automated QA** | Add-on screenshot/MCP plugins | Add-on plugins | Add-on plugins | **Category-defining:** Tier-0 digest, Tier-1 CPU sheets, solvers, invariants, bots, `ddmin` | Extended with Game-Feel telemetry, UI occlusion checks, net fuzzer & agent bench |
| **Live 2D Rendering & Art Pipeline** | Mature | Mature (2D benchmark) | Strong (`wgpu` + 2D crates) | Headless-only 6-pass `wgpu` SDF graph; 5×7 font only | **Modern indie-ready:** live WebGPU + `winit` desktop, sprite sheets, auto-tiling, 2D normal+emissive G-buffer, MSDF text, GPU particles |
| **Audio System** | Full DSP + Wwise/FMOD | Built-in buses + 2D/3D | `kira` / `bevy_audio` | Browser 4-oscillator placeholder | Declarative `tables/audio.toml` + `kira` native / WebAudio web / `NullAudioBackend` CI |
| **In-Game UI, Input & Saves** | Mature | Excellent (`Control` tree) | Evolving | Dev-only React console; roguelike button bits | Declarative `ui/*.toml`, `ActionMap` (KBM + Gamepad), separate `*.save.json` |
| **Scripting & Multi-Genre Generalization** | C# / C++ / Blueprint | GDScript / C# | Rust ECS | Narrow WIT (`@0.1.0`, 7 funcs); native-only `wasmtime`; roguelike-coupled | `aetheria-gameplay` + WIT `@0.2.0` + cross-target parity (`Wasmtime` / JS bridge / `StaticGuestPlugin`) + 2 distinct games |
| **Rollback Multiplayer** | Complex / costly add-ons | High-level RPC (non-deterministic) | Third-party (`bevy_ggrs`) | Not implemented (all prereqs ready) | **Native advantage:** `aetheria-net` GGPO-style rollback, `SimFaultTransport`, `verify.net_fuzz`, `.netrepro.json` |
| **Distribution & Packaging** | All platforms | Desktop / Mobile / Web | Desktop / Web | CLI daemon + dev WASM slice | `aetheria build --target web\|macos\|windows\|linux --profile release`, `<= 2.5 MiB` gzipped WASM |
| **3D Capabilities** | Industry leader | Good indie 3D | Growing PBR/RenderGraph | None (trait seam reserved) | **Explicitly deferred (H8+)** until 2D games ship |

**Strategic Takeaway:** Aetheria wins by pairing **minimal, modern, indie-grade 2D presentation** with an **unmatched deterministic AI-native iteration loop** and **zero-friction rollback multiplayer**.

---

## 3. Multi-Horizon Stage Overview (Horizons 4–7 & Deferred Horizon 8+)

### Horizon 4 — Live Player Runtime & 2D Production Pipeline ([ADR-0009](../adr/0009-live-player-runtime-2d-art-audio-and-ui.md))
*Goal: Turn Aetheria into a real engine capable of rendering, sounding, controlling, and shipping a polished 2D indie game.*

- **Live Tier-2 `wgpu` presentation:** `SurfacePresenter` driving both browser WebGPU Canvas (with automatic WebGL2 / Tier-1 fallback) and a lightweight native desktop shell (`aetheria-player` using `winit` + `wgpu`), running an interpolated render loop decoupled from fixed 60 Hz simulation.
- **2D art & material pipeline:** Optional MRT G-buffer extension (`HdrAlbedo`, `Normal2D`, `EmissiveMask`) so `lighting_2d.wgsl` evaluates per-pixel 2D normal-mapped lighting with analytical SDF soft shadows (`crisp_debug()` still culls to 3 passes). External PNG/WebP atlas loading, `assets/sprites/*.toml` animation clips, 4-bit/8-bit auto-tiling, MSDF font atlas, and GPU particle bursts driven exclusively by `PresentationCue`.
- **Data-driven audio (`aetheria-audio`):** `AudioBackend` trait with `KiraBackend` (feature `kira-audio`), `WebAudioBackend` (Web shell), and `NullAudioBackend` (headless CI), driven by `tables/audio.toml` (buses, polyphony caps, pitch/volume jitter, 2D spatial falloff).
- **Declarative UI/HUD (`aetheria-ui`):** Text-native `ui/*.toml` layout schema rendered in a post-tonemap UI pass with gamepad/keyboard focus traversal, localization string keys, and Tier-0/Tier-1 occlusion/overlap inspection.
- **Generalized input & meta persistence:** `InputFrame` v2 (`action_bits: u32` mapped via `input.toml` supporting KBM + Gamepad, backward-compatible replay v1→v2 reader) and separate non-deterministic `*.save.json` player progression persistence.
- **Clean player packaging:** Release builds stripping Director Console debug chrome.
- **Dogfooding Anchor:** Upgrade the roguelike vertical slice into a playable, normal-mapped, audio-backed, HUD-complete experience runnable directly in browser WebGPU and native `aetheria-player`.

### Horizon 5 — Engine/Game Decoupling, Cross-Target Scripting & Multi-Genre Proof ([ADR-0010](../adr/0010-engine-game-decoupling-and-cross-target-scripting.md))
*Goal: Prove Aetheria is a general-purpose 2D engine, not a single-genre roguelike framework.*

- **Extract `aetheria-gameplay`:** Move reusable primitives (top-down & side-scroller kinematic controllers, coyote-time/jump-buffer helpers, hurtbox/hitbox/projectile solver, status effects, inventory/economy, grid/nav steering, room/door/dialogue FSM) out of `aetheria-blueprint`. Keep `aetheria-blueprint` as a thin compatibility facade/starter template and relocate the full roguelike to `games/crypt_roguelike/`.
- **Upgrade WIT contract (`aetheria:sim@0.2.0`):** Expand host imports to typed component get/patch (schema-validated), spawn/despawn, tag/radius/AABB queries, action input reads, level transition requests, `PresentationCue` and UI signal emission, and deterministic RNG streams — all strictly guarded by finite-float canonicalization, payload caps, capability scopes, and fuel budgets.
- **Cross-target script execution parity:**
  - Native dev/CI: `WasmtimeScriptHost` with atomic tick-boundary hot reload.
  - Browser dev slices: `WebAssembly.Instance` host bridge matching the identical `ScriptHost` ABI with host-side float/step guardrails.
  - Release builds: `StaticGuestPlugin` trait linking guest Rust scripts statically into native or `wasm32` release binaries with zero VM overhead and byte-identical `BLAKE3` parity.
- **Multi-genre proof:** Ship `games/skybound_platformer/` (2D precision platformer with gravity, variable jump, coyote time, jump buffering, moving platforms, and one-way tiles) authored using TOML specs + `aetheria-gameplay` + `aetheria:sim@0.2.0` scripts with **zero edits to core engine crates**.

### Horizon 6 — E2E Agentic Production Loop, AI Asset Pipeline & Game-Feel QA ([ADR-0011](../adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md))
*Goal: Quantify and accelerate Aetheria's core moat — real AI-driven game iteration and cohesive asset production.*

- **E2E Agent Iteration Benchmark (`bench.agent` / `aetheria bench agent`):** 12 deterministic game-dev tasks across 4 categories (Bugfix from Replay, Balance Tuning, Level Authoring, Feature/UI Addition) with strict machine-gradable oracles (determinism hash/invariants, reachability, bot win-rate band, visual diff bounds) measuring `pass@1`, wall latency, MCP call count, and Tier-0/Tier-1 token budgets.
- **Automated AI Asset Ingestion (`asset.ingest` / `aetheria asset ingest`):** Deterministic offline CPU pipeline taking raw PNG/WAV sources and producing alpha-trimmed sprite sheets, palette-quantized textures locked to `assets/manifest.toml [palette]`, Sobel-synthesized 2D normal maps, auto-colliders, loudness-normalized audio, and atomic `BLAKE3` manifest updates.
- **Game-Feel & Pacing Telemetry (`verify.feel`):** Quantitative `FeelReport` covering TTK distributions, input-to-cue latency, hitstop/shake density, movement coverage & stuck-time ratio, combat pacing waves, and WCAG-style luminance contrast checks on rendered frames.

### Horizon 7 — Deterministic Rollback Multiplayer & Commercial Release Engineering ([ADR-0012](../adr/0012-deterministic-rollback-netcode-and-release-engineering.md))
*Goal: Harvest the determinism dividend with GGPO-class rollback netcode and harden shipping workflows.*

- **Rollback runtime (`aetheria-net`):** `RollbackSession<B>` wrapping `SimRunner<B>` with existing `InputFrame`, `SnapshotRingBuffer` (`postcard`), and `StateHash` (`BLAKE3`). Supports configurable `max_rollback_ticks` (default `8`), `input_delay_ticks` (default `0–2`), repeat-last-input prediction, deterministic resimulation, and periodic checksum verification (`sync_check_interval_ticks = 30`) with instant `DesyncDetected` dumps.
- **Pluggable transports (`NetTransport`):** `UdpTransport` (native), `WebRtcTransport` (browser DataChannel via thin JS signaling bridge), and `SimFaultTransport` (100% deterministic in-memory network simulator injecting seeded latency, jitter, drop, duplication, and reordering).
- **Network fuzzing & minimization (`verify.net_fuzz`):** Multi-peer fault-injection fuzzing in CI plus `ddmin` minimization into standalone `.netrepro.json` bundles.
- **Commercial release engineering & profiling:** `aetheria build --target web|macos|windows|linux --profile release` with WASM size budget gate (`<= 2.5 MiB` gzipped), and `aetheria profile` (`profile.capture`) exporting Chrome Trace / speedscope-compatible tick & render-pass flamegraphs.

### Horizon 8+ — Explicitly Deferred
- **Stylized 2.5D / 3D (`rapier3d` + 3D `wgpu` pipeline):** Strictly deferred until Horizons 4–6 ship complete, cohesive, enjoyable 2D games. The existing `PhysicsBackend`, `SpatialIndex`, `RenderBackend`, and `ProjectionMode::Perspective3D` seams stay intact without premature 3D bloat.

---

## 4. Updated Workspace Crate & Project Architecture

```mermaid
flowchart TD
    CLI["aetheria-cli\n(CLI + aetheriad + rmcp + build/bench/profile)"] --> PROTO["aetheria-protocol\n(Commands + JSON Schema 2020-12)"]
    CLI --> PLAYER["aetheria-player\n(winit + wgpu + kira Player Shell)"]
    VIEWER["viewer/\n(Director Console: WebGPU / WebGL2 / Tier-1)"] -. WebSocket / HTTP .-> CLI
    VIEWER -. WASM Slice .-> WASM["aetheria-wasm"]

    GAMES["games/\n(crypt_roguelike, skybound_platformer)"] -. Specs + WIT/Static Plugins .-> PROTO
    GAMES -. Build Input .-> PLAYER

    PROTO --> NET["aetheria-net\n(RollbackSession + FaultTransport)"]
    PROTO --> VERIFY["aetheria-verify\n(Invariants, Solvers, Bots, Feel, AgentBench)"]
    PROTO --> PERC["aetheria-perception\n(Tier-0 Digest + Tier-1 tiny-skia)"]
    PROTO --> RENDER["aetheria-render\n(wgpu 6/7-Pass DAG + Surface + Particles)"]
    PROTO --> AUDIO["aetheria-audio\n(AudioBackend + tables/audio.toml)"]
    PROTO --> UI["aetheria-ui\n(Declarative ui/*.toml + Focus + i18n)"]
    PROTO --> GAMEPLAY["aetheria-gameplay\n(Reusable 2D Controllers, Combat, FSM)"]
    PROTO --> BP["aetheria-blueprint\n(Thin Compat Facade / Template)"]

    PLAYER --> RENDER
    PLAYER --> AUDIO
    PLAYER --> UI
    PLAYER --> NET
    PLAYER --> SIM["aetheria-sim\n(Fixed-step Runner + Replay v1/v2)"]

    NET --> SIM
    RENDER --> PERC
    RENDER --> SIM
    AUDIO --> SIM
    UI --> PERC
    UI --> SIM
    VERIFY --> SIM
    VERIFY --> NET
    GAMEPLAY --> SIM
    BP --> GAMEPLAY
    PERC --> SIM

    SIM --> SCRIPT["aetheria-script\n(Behavior IR + WIT v0.2 + Wasmtime/Static)"]
    SIM --> SPEC["aetheria-spec\n(TOML, Assets, Auto-Tile, UI/Audio/Input)"]
    SIM --> PHYS["aetheria-physics\n(rapier2d enhanced-determinism)"]
    SIM --> ECS["aetheria-ecs\n(Deterministic World + Diff)"]
    SCRIPT --> ECS
    SPEC --> ECS
    PHYS --> MATH["aetheria-math\n(Fixed-Point, libm, RNG, BLAKE3)"]
    ECS --> MATH
```

**Unidirectional Rule Enforcement:** `aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim`, and `aetheria-gameplay` MUST remain completely free of `wgpu`, `winit`, `kira`, `tiny-skia`, `tokio`, and socket/WebRTC crates.

---

## 5. Quantitative Targets & Exit Gates

| Horizon | Metric | Target | Verification Gate |
| :--- | :--- | :--- | :--- |
| **H4** | Live Tier-2 frame time (`1280×720`, 7-pass DAG, 2k instances) | `<= 8.3 ms` p95 (120 fps desktop) / `<= 16.6 ms` p95 (60 fps WebGPU) | `aetheria-render` GPU bench + live viewer smoke |
| **H4** | Headless CI fallback | 0 GPU required; `crisp_debug()` culls to 3 passes | `cargo test --offline -p aetheria-render` + `tiny-skia` parity |
| **H4** | Audio trigger-to-output latency | `<= 25 ms` native (`kira`) / `<= 40 ms` WebAudio | `aetheria-audio` unit + `NullAudioBackend` CI tests |
| **H4** | MSDF glyph sharpness | Crisp readable edges at `0.5x–4.0x` zoom (zero bitmap blur) | Tier-2 golden visual diff |
| **H4** | Save isolation | `*.save.json` mutations produce **0** change in sim `BLAKE3` hash | Protocol/player determinism test |
| **H5** | Core-edit isolation for 2nd genre | **0** edits to engine crates for `skybound_platformer` | Git diff check + full CI suite |
| **H5** | Cross-target script parity | 0 desyncs over 10,000 ticks (`Wasmtime` vs JS Bridge vs `StaticGuestPlugin`) | Cross-arch determinism script + CI |
| **H6** | E2E Agent Benchmark (`12` tasks) | `>= 75%` `pass@1`, median task wall time `<= 120 s`, median Tier-0 digest `<= 800` tokens | `aetheria bench agent` deterministic harness |
| **H6** | Asset ingestion determinism | Byte-identical outputs & `BLAKE3` digests across repeated runs | `aetheria asset ingest` golden fixture test |
| **H7** | Rollback stability (`150 ms` RTT, `±30 ms` jitter, `5%` loss) | `0` uncaught desyncs across 50,000 fuzzed peer-ticks (`max_rollback_ticks = 8`) | `verify.net_fuzz` with `SimFaultTransport` |
| **H7** | Release web bundle size | `<= 2.5 MiB` gzipped (`aetheria_player` WASM + glue, excluding game assets) | `aetheria build --target web --profile release` budget check |
| **All** | Cross-architecture simulation parity | `0` desyncs / 10,000 ticks (`x86_64`, `ARM64`, `wasm32`) | Existing 3-arch `BLAKE3` artifact gate |

---

## 6. Swarm-Ready Governance

Each horizon decomposes into **3–4 sequential waves** of strictly disjoint, parallelizable worker scopes (crates and file paths never overlap within the same wave). Concrete file formats, protocol command extensions, worker rosters, workspace modes (`share` vs `inherit`), deliverables, milestones (`M5.1`–`M8.3`), and acceptance commands are specified in [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md).

All Horizon 4–7 planning and status tracking lives directly in Git under `docs/` — no external issue tracker is required.
