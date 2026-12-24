# ADR-0012: Deterministic Rollback Netcode (`aetheria-net`) & Commercial Release Engineering

- **Status:** Accepted & Implemented
- **Date:** 2026-12-22
- **Horizon:** Horizon 7 (`M8.1`–`M8.3`)
- **Context:** Traditional engines treat multiplayer rollback as a painful rewrite because they lack cross-platform determinism, fast state snapshots, and cheap input replay. Aetheria already satisfies **every hard prerequisite** for GGPO/GGRS-style rollback multiplayer (`60 Hz` fixed ticks, quantized `InputFrame`, `postcard` `SnapshotRingBuffer`, `BLAKE3` state hashing, 3-arch parity). Horizon 7 converts that architectural moat into a plug-and-play `aetheria-net` crate and finishes commercial release engineering (`aetheria build`, WASM size gates, and flamegraph profiling).
- **Related:** [RFC-0002](../rfc/0002-production-runtime-multi-genre-and-rollback.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [ADR-0009](0009-live-player-runtime-2d-art-audio-and-ui.md) · [ADR-0010](0010-engine-game-decoupling-and-cross-target-scripting.md) · [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md)

---

## 1. Decision: Native Rollback Netcode + Deterministic Fault-Injection CI + Release Packaging

---

## 2. `aetheria-net` Architecture (`RollbackSession<B>`)

### 2.1 Rollback State Machine

`RollbackSession<B>` wraps `aetheria-sim::SimRunner<B>` directly without modifying simulation code:

```mermaid
sequenceDiagram
    participant P0 as Peer 0 (Local)
    participant P1 as Peer 1 (Remote)
    P0->>P0: Sample InputFrame (tick T + input_delay)
    P0-->>P1: Send redundant InputPacket [T-k..T]
    Note over P0: Predict P1 input = last confirmed (repeat)
    P0->>P0: Advance SimRunner to tick T (push postcard checkpoint)
    P1-->>P0: Receive confirmed P1 input for tick T-3 (differs from prediction)
    P0->>P0: Rewind to checkpoint T-3
    P0->>P0: Replay ticks T-3..T with confirmed inputs (0 render/audio spam)
    Note over P0,P1: Every 30 ticks exchange BLAKE3 StateHash
    P0-->>P1: ChecksumFrame { tick, blake3_hash }
```

### 2.2 Core Configuration & API

```rust
pub struct RollbackConfig {
    pub num_players: u8,                 // 2..=4 in H7
    pub local_player_id: u8,
    pub max_rollback_ticks: u32,         // default: 8 (133 ms @ 60 Hz)
    pub input_delay_ticks: u32,          // default: 2 (33 ms @ 60 Hz)
    pub input_redundancy_frames: u8,     // resend last N frames per UDP/DC packet (default: 4)
    pub sync_check_interval_ticks: u32,  // default: 30 (every 0.5 s)
    pub max_prediction_stall_ticks: u32, // pause advancement if remote lags past window (default: 12)
}

pub enum RollbackEvent {
    RollbackExecuted { from_tick: u64, to_tick: u64, depth: u32 },
    ChecksumOk { tick: u64, hash: StateHash },
    DesyncDetected {
        tick: u64,
        local_hash: StateHash,
        remote_hash: StateHash,
        repro_bundle: NetReproBundle, // auto-captured snapshot + input window
    },
    PeerStalled { player_id: u8, missing_ticks: u32 },
    PeerReconnected { player_id: u8 },
}
```

- **Presentation side-effect suppression during resimulation:** `PresentationCue` emissions triggered during rollback replay are buffered and deduplicated by `(tick, cue_id, entity_id)` so players never hear doubled gunshot SFX or see flickering screen shake.
- **Instant desync diagnostics:** The first mismatched `BLAKE3` checksum emits `DesyncDetected` with both hashes, automatic `world.diff` against the last confirmed tick (when snapshots are retained), and a serialized `.netrepro.json` bundle.

### 2.3 Pluggable `NetTransport` Trait

```rust
pub trait NetTransport: Send {
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError>;
    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)>;
    fn estimated_rtt_ms(&self, peer_id: u8) -> u32;
}
```

| Implementation | Feature / Target | Purpose |
| :--- | :--- | :--- |
| `SimFaultTransport` | Default (all targets, zero I/O) | 100% deterministic in-memory mesh with seeded `ChaCha8Rng` latency, jitter, packet drop, duplication, and reordering |
| `UdpTransport` | Native feature `udp-transport` | Low-latency UDP sockets for desktop LAN / direct / relay play |
| `WebRtcTransport` | Browser shell bridge (`wasm32`) | Unreliable/unordered WebRTC `RTCDataChannel` via thin JS bridge + minimal JSON signaling handshake |

---

## 3. Deterministic Network Fuzzing (`verify.net_fuzz` & `.netrepro.json`)

- **Fault-injection fuzzing:** Spawns 2–4 local `RollbackSession` instances connected via `SimFaultTransport` under adversarial presets (`lan_clean`, `broadband_jitter`, `mobile_poor` = `150 ms` RTT / `±30 ms` jitter / `5%` loss / `2%` reorder / `1%` duplicate).
- **Mandatory assertion:** Every peer's confirmed tick `BLAKE3` hash MUST match every other peer byte-for-byte — even after arbitrary rollbacks and prediction stalls.
- **Auto-minimization:** When any divergence or stall invariant triggers, `aetheria-verify` runs `ddmin` over the seeded fault schedule + input script to shrink the failure into a compact, deterministic `*.netrepro.json` file re-runnable in `< 1 s`.

---

## 4. Commercial Release Engineering & Profiling

### 4.1 Unified Release Packaging (`aetheria build` / `build.package`)

```bash
aetheria build --project games/crypt_roguelike --target web --profile release --out dist/web
aetheria build --project games/crypt_roguelike --target macos --profile release --out dist/macos
aetheria build --project games/crypt_roguelike --target linux --profile release --out dist/linux
aetheria build --project games/crypt_roguelike --target windows --profile release --out dist/windows
```

- **Zero dev chrome:** Excludes Director Console inspector panels, debug overlays (unless explicitly toggled via `--dev-flags`), and `wasmtime` JIT runtime (links `StaticGuestPlugin` per [ADR-0010](0010-engine-game-decoupling-and-cross-target-scripting.md)).
- **Hard WASM size budget gate:** Compresses player `aetheria_player.wasm` with gzip/brotli and fails the release build gate if the engine runtime payload exceeds **`2.5 MiB` gzipped** (game art/audio assets measured separately against `game.toml` budgets).
- **Manifest & integrity:** Emits `release_manifest.json` containing target triple, engine version, `spec_hash`, `schema_hash`, `BLAKE3` asset hashes, and license notices ready for Itch.io / Steam upload.

### 4.2 Flamegraph Profiler (`aetheria profile` / `profile.capture`)

- Records lightweight, opt-in per-phase spans across the 7 canonical simulation ticks (`InputIngest` → `HashAndCheckpoint`), `aetheria-render` DAG passes, `aetheria-audio` mixer callbacks, and `RollbackSession` resimulation depth.
- Outputs **Chrome Trace Event Format** (`*.trace.json`, compatible with Perfetto and `speedscope`) plus a concise JSON percentile summary (`p50`/`p95`/`p99`/`max` microseconds per phase) for agent inspection.
- Zero overhead when disabled (compiled/gated cleanly without affecting `BLAKE3` hashes).

---

## 5. Consequences, Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Long rollback windows (`> 8` ticks) spike frame time on low-end CPUs | Enforce `max_rollback_ticks` + `max_prediction_stall_ticks`; profile worst-case resimulation cost with `aetheria profile`. |
| Audio/shake flickers on frequent mispredictions | Buffer/deduplicate `PresentationCue`s across rollback frames; optionally delay purely disruptive cues by 1–2 ticks for smooth feel. |
| Browser WebRTC NAT traversal requires ICE/STUN/TURN | Keep `NetTransport` signaling-agnostic with pluggable ICE server config; document LAN/TURN fallback without hardcoding cloud vendors. |
| WASM release binary creeps past `2.5 MiB` gzipped | CI budget gate runs `wasm-opt -Oz` (when installed) + gzip measurement on every release build; keep unused codecs/debug strings feature-gated out. |
| `unsafe` creep in socket/WebRTC wrappers | All networking stays pure safe Rust (`std::net::UdpSocket` / `wasm_bindgen`/JS message bridge); `unsafe_code = "deny"` remains enforced. |

---

## 6. Verification Criteria

1. Two-peer and four-peer `RollbackSession` tests over `SimFaultTransport` (`150 ms` RTT, `±30 ms` jitter, `5%` loss, reordering) run 50,000+ combined peer-ticks with **0** uncaught desyncs and byte-identical confirmed `BLAKE3` hashes.
2. Intentionally injecting a 1-bit divergence on Peer 1 reliably triggers `DesyncDetected` within `<= 30` ticks and produces a valid `.netrepro.json` bundle that reproduces the exact mismatch offline.
3. `aetheria build --target web --profile release` produces a standalone playable bundle with no Director Console chrome and engine runtime WASM `<= 2.5 MiB` gzipped.
4. `aetheria profile` emits a valid Perfetto/speedscope `*.trace.json` containing simulation phase spans and render-pass timings with zero impact on simulation `BLAKE3` hashes.
