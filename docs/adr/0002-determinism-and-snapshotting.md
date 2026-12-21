# ADR-0002: Determinism, Snapshotting & Structural Diffing

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Aetheria's core property is **bit-exact cross-platform determinism**: identical initial state + seed + input script must produce identical `BLAKE3` state hashes on macOS ARM64, Linux x86_64, and `wasm32-unknown-unknown`.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0003](0003-scripting-and-declarative-specs.md) · [ADR-0007](0007-ecs-memory-model-and-schema-evolution.md) · [CI & Quality Gates](../specs/ci-and-quality-gates.md)

---

## 1. Sources of Non-Determinism & Concrete Mitigations

| Hazard | Root Cause | Aetheria Mitigation |
| :--- | :--- | :--- |
| **Wall-clock deltas** | Variable `dt` or `Instant::now()` entering gameplay. | Forbidden in simulation crates via `clippy::disallowed_types` and `clippy::disallowed_methods`. Fixed integer `TICK_HZ = 60`. |
| **Ambient entropy** | `rand::thread_rng()`, `rand::rng()`, or `HashMap`/`HashSet` randomized SipHash iteration. | Only `ChaCha8Rng` seeded from `H(world_seed, subsystem_id, tick)`. Only `BTreeMap`/`BTreeSet`, or `IndexMap<K, V, FxBuildHasher>` when insertion-order iteration is explicitly specified and independent of hashing. |
| **Unordered ECS iteration** | Archetype swap-remove or parallel system mutation reordering. | All mutation phases run sequentially in a fixed topological DAG; queries expose canonical `EntityId(index, gen)` order. |
| **Unstable `std::any::TypeId`** | Rust `TypeId` hashes vary across compiler versions and platforms. | Persistence, hashing, and wire protocols use deterministic `ComponentTypeId (u32)` derived via `BLAKE3` over canonical names ([ADR-0007](0007-ecs-memory-model-and-schema-evolution.md)). |
| **Floating-point & FMA drift** | Platform-specific FMA contraction, differing C `libm` implementations, SIMD lane width reductions. | Strict IEEE 754 flags (no `-C target-cpu=native`, no `-C target-feature=+fma`), pure-software `libm` crate transcendentals (std float methods disallowed via Clippy), `rapier2d` with `enhanced-determinism` and **none** of `simd-stable`, `simd-nightly`, or `simd8`. |
| **Signed zero (`-0.0` vs `+0.0`)** | Equal under `==`, yet distinct IEEE 754 bit patterns (`0x8000_0000` vs `0x0000_0000`) break `BLAKE3` hashes. | Normalize every float written to snapshots or hashers via `if x == 0.0 { 0.0 } else { x }` (`canonicalize_f32` / `canonicalize_f64` in `aetheria-math`). |
| **NaN payload divergence** | IEEE 754 allows CPU-dependent quiet NaN bit patterns. | Wasmtime `cranelift_nan_canonicalization(true)` and `relaxed_simd_deterministic(true)`; host-boundary `is_finite()` checks; runtime invariant `finite_transforms` catches any `NaN`/`Inf` entering state. |
| **`postcard` `deserialize_any` traps** | Non-self-describing format fails or diverges on `#[serde(flatten)]`, untagged enums, or internally tagged enums. | Ban `#[serde(flatten)]` and untagged/internally-tagged enums on all snapshot/ECS types; mandate round-trip `postcard` CI tests including full `Rapier2dBackend` state. |
| **Event ordering jitter** | Hash-bucket or thread-completion event emission. | Collision/sensor/script events buffered per tick and canonically sorted by `(phase, source_entity, target_entity, event_kind, sequence)` before processing or logging. |
| **Ambient OS/network I/O** | Reading filesystem, env vars, sockets, or spawning threads inside sim crates. | Forbidden via `clippy::disallowed_methods`; all inputs enter as immutable `RunRequest` / `InputFrame` data. |

---

## 2. Hierarchical Deterministic RNG Streams

A single global RNG creates brittle coupling: adding a decorative loot roll shifts enemy AI decisions. Aetheria derives independent PRNG streams per subsystem using fixed domain separation and little-endian encoding:

```text
stream_seed = blake3(
    b"aetheria:rng:v1"       // 15-byte domain tag
    || world_seed.to_le_bytes()   // 8 bytes (u64)
    || subsystem_id.to_le_bytes() // 4 bytes (u32)
    || tick.to_le_bytes()         // 8 bytes (u64)
)
```

Canonical subsystem IDs (`enum RngSubsystem: u32`):

| ID | Name | Scope |
| :--- | :--- | :--- |
| `1` | `LevelGen` | Procedural room/prop generation |
| `2` | `Loot` | Drop table rolls |
| `3` | `Ai` | Enemy decision & patrol jitter |
| `4` | `Combat` | Crit, spread, proc rolls |
| `5` | `Script` | Tier-2 Wasm guest `rng-next-u32(stream)` (offset by `0x1000 + stream`) |
| `99` | `Cosmetic` | Non-authoritative cue hints (excluded from gameplay streams) |

- Adding a new stream never mutates combat or level-generation streams.
- Rewinding to tick `T` automatically reconstructs identical stream states without storing per-entity RNG arrays.
- Within a single `(subsystem_id, tick)`, callers **must** iterate entities in canonical `EntityId` order before drawing from the stream.

---

## 3. Compiler & Workspace Build Policy

In workspace configuration (`rust-toolchain.toml`, `.cargo/config.toml`, `clippy.toml`, and CI — full template in [CI & Quality Gates](../specs/ci-and-quality-gates.md)):

- **Pin compiler version:** Track `rust-toolchain.toml` (`1.100.x` for CI/release determinism; MSRV `1.98+`, Edition 2024).
- **Ban non-portable codegen:** **Never** pass `-C target-cpu=native` or `-C target-feature=+fma` to simulation builds or release artifacts.
- **Lock dependencies:** Track `Cargo.lock` in Git.
- **Guard `rapier2d` features:** Enable `enhanced-determinism` and `serde-serialize` on `rapier2d`; CI fails if feature unification enables any of **`simd-stable`**, **`simd-nightly`**, or **`simd8`**.
- **Enforce `clippy::disallowed_types` AND `clippy::disallowed_methods`** on all simulation crates (`aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim`, `aetheria-blueprint`). Checking `HashMap::new` alone is insufficient because `Default::default()`, `with_capacity()`, and `.collect()` bypass it:
  - **Disallowed types:** `std::collections::HashMap`, `std::collections::HashSet`, `std::time::Instant`, `std::time::SystemTime`.
  - **Disallowed methods:** `rand::thread_rng`, `rand::rng`, `std::env::var`, `std::env::args`, `std::fs::read`, `std::fs::write`, `std::net::TcpStream::connect`, `std::thread::spawn`, and platform-dependent `f32`/`f64` transcendentals (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `ln`, `log2`, `log10`, `powf`, `hypot`) — route through `aetheria-math` wrappers backed by `libm`.
- **Map policy:** Prefer `BTreeMap`/`BTreeSet`. `IndexMap<K, V, FxBuildHasher>` is allowed only for non-ordered lookup tables or when canonical sort order is explicitly enforced before hashing/iteration.

---

## 4. Canonical Binary Snapshotting (`postcard`)

### 4.1 Wire Layout & Integrity Framing

Each `WorldSnapshot` is encoded as a deterministic binary envelope:

| Offset / Section | Type | Notes |
| :--- | :--- | :--- |
| Magic | `[u8; 4]` | ASCII `b"AETH"` |
| `format_version` | `u16` (LE) | Incremented on breaking snapshot envelope changes |
| `schema_hash` | `[u8; 32]` | `BLAKE3` over sorted `(ComponentTypeId, canonical_json_schema)` ([ADR-0007](0007-ecs-memory-model-and-schema-evolution.md)) |
| Header | `postcard` | `tick (u64)`, `world_seed (u64)`, `tick_hz (u32)`, entity allocator state (generations + min-index free list) |
| ECS Components | `postcard` | Columns sorted by deterministic `ComponentTypeId (u32)`; entries inside each column sorted by `EntityId(index, gen)`. All floats signed-zero normalized. |
| Physics State (`rapier2d`) | `postcard` | **Complete solver graph:** `RigidBodySet`, `ColliderSet`, `IslandManager`, `DefaultBroadPhase`, **`NarrowPhase`** (persistent contact manifolds & warm-start impulses), `ImpulseJointSet`, `MultibodyJointSet`, `CCDSolver`, and `IntegrationParameters`. |
| Event & Command State | `postcard` | Event cursor, deferred `Commands` queue, pending sorted collision/script events, active `RngSubsystem` counters |
| Checksum | `[u8; 32]` | `BLAKE3` MAC over bytes `0..len-32` |

> **Why `NarrowPhase` and joint/island sets are mandatory:** Omitting `NarrowPhase` wipes persistent contact manifolds and warm-start impulses; omitting `IslandManager` corrupts sleep states. Rewinding and resuming without them causes impulse spikes, jitter, and immediate hash divergence.

### 4.2 `postcard` Compatibility Rules

Because `postcard` is a **non-self-describing** binary format:

- It does **not** support `Deserializer::deserialize_any`.
- All types participating in `WorldSnapshot` must **forbid** `#[serde(flatten)]`, `#[serde(untagged)]`, and internally tagged enums (`#[serde(tag = "...")]`). Use externally tagged enums and flat structs.
- CI runs a dedicated `postcard` round-trip test against a populated `Rapier2dBackend` (active contacts, sleeping islands, joints, CCD projectiles) verifying `hash(world) == hash(restore(snapshot(world)))` and identical forward evolution for 1,000 ticks.

### 4.3 Ephemeral Snapshots vs Long-Term Save Files

- **Ring-buffer `WorldSnapshot` (`postcard`):** Fast, exact, schema-locked (`schema_hash` must match exactly). Used for `world.rewind`, rollback, diffs, and fuzzing checkpoints. Never treated as a long-term backward-compatible save format.
- **Persistent project / campaign saves (versioned JSON/TOML):** Self-describing text with explicit `version` field and deterministic migration functions, used for user-visible save files and `.replay.json` logs.

**Target:** `< 0.5 ms` p95 snapshot or restore for a typical 2D action-roguelike floor (~200–500 entities).

---

## 5. Structural Tick-to-Tick Diffing

Comparing raw binary snapshots tells you *that* state changed; agents need to know *what* changed in minimal tokens. `world.diff(snapshot_a, snapshot_b)` computes:

- Set difference on active `EntityId`s → `spawned[]`, `despawned[]` (sorted by `EntityId`).
- Per-entity component equality check (byte-level or semantic) → only changed components are serialized to canonical key-sorted JSON and diffed field-by-field (`{ entity_id, component, path, from, to }`).
- **Display vs strict mode:** `mode = "display"` optionally rounds float display strings to 3 decimal places for LLM readability; `mode = "strict"` preserves exact decimal and optional IEEE-754 hex bit patterns (`0x...`) to diagnose `-0.0`/ULP drift.
- **Token-budget truncation:** Caps emitted entries deterministically (prioritizing player/violation entities) and sets `omitted_count` when truncated.
- Summary counts + event stream slice for `[tick_a + 1 ..= tick_b]`.

---

## 6. Cross-Platform Verification Gate

A dedicated test binary (`aetheria-determinism-check`) runs the canonical 10,000-tick `aetheria-blueprint` benchmark scenario (movement, combat, projectiles, collisions, CCD dashes, RNG loot, room transitions — specified in [Blueprint Specification](../specs/blueprint-roguelike.md)) and prints checkpoint `BLAKE3` hashes every 1,000 ticks plus the final hash. CI executes this on:

1. `aarch64-apple-darwin` (macOS ARM64)
2. `x86_64-unknown-linux-gnu` (Linux x86_64)
3. `wasm32-unknown-unknown` (executed in Wasmtime/Node runner)

All three targets must match byte-for-byte on every pull request touching simulation crates. Any mismatch exits with code `4` (`ERR_HASH_MISMATCH`) and emits the earliest diverging checkpoint tick.

---

## 7. Consequences, Risks & Mitigations

### Positive Consequences
- Instant rollback/rewind, deterministic bug reproduction, and lockstep-ready multiplayer foundations arise automatically from one invariant.
- Embedding `schema_hash` prevents silent corruption from mismatched `postcard` layouts.

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Upstream `rapier2d` change introduces a `deserialize_any` type or breaks cross-platform hash | Pin `rapier2d` in `Cargo.lock`; gate upgrades on `postcard` round-trip and 3-platform 10,000-tick CI tests. |
| Large ring buffer increases daemon RAM | Configurable stride (`checkpoint_every`) + max retained snapshots; replay forward from nearest retained checkpoint. |
| Clippy allowlists bypassed via third-party crates | Keep simulation dependency graph minimal and audit new crates for ambient entropy/I/O. |

---

## 8. Verification Criteria

1. `cargo clippy --workspace --all-targets -- -D warnings` enforces both `disallowed-types` and `disallowed-methods` on all simulation crates.
2. Snapshot round-trip test restores a live `Rapier2dBackend` mid-collision and matches the uninterrupted run's `BLAKE3` hash across 1,000 subsequent ticks.
3. Corrupting 1 byte in a `WorldSnapshot` fails checksum verification (`ERR_SNAPSHOT_CORRUPT`); changing 1 component field fails `schema_hash` validation (`ERR_SCHEMA_MISMATCH`).
4. Canonical 10,000-tick benchmark produces identical `BLAKE3` hashes across macOS ARM64, Linux x86_64, and `wasm32-unknown-unknown`.
