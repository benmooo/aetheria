# ADR-0002: Determinism, Snapshotting & Structural Diffing

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Aetheria's core property is **bit-exact cross-platform determinism**: identical initial state + seed + input script must produce identical `BLAKE3` state hashes on macOS ARM64, Linux x86_64, and `wasm32-unknown-unknown`.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md), [ADR-0001](0001-tech-stack.md)

---

## 1. Sources of Non-Determinism & Concrete Mitigations

| Hazard | Root Cause | Aetheria Mitigation |
| :--- | :--- | :--- |
| **Wall-clock deltas** | Variable `dt` or `Instant::now()` entering gameplay. | Forbidden in simulation crates (`clippy` disallowed methods). Fixed integer `TICK_HZ = 60`. |
| **Ambient entropy** | `rand::thread_rng()` or `HashMap` randomized SipHash iteration. | Only `ChaCha8Rng` seeded from `H(world_seed, subsystem_id, tick)`. Only `BTreeMap`/`BTreeSet` or `IndexMap` with fixed hasher (`FxBuildHasher`) — iteration order is always explicitly keyed by `EntityId`. |
| **Unordered ECS iteration** | Archetype swap-remove or parallel system mutation reordering. | All mutation phases run sequentially in a fixed topological DAG; queries expose canonical `EntityId(index, gen)` order. |
| **Floating-point drift** | Platform-specific FMA contraction, differing `libm` implementations, SIMD lane width reductions. | Strict IEEE 754 flags (no `-C target-cpu=native`), `libm` pure-software transcendentals for simulation math, `rapier2d` with `enhanced-determinism` and **no `simd8`**. |
| **NaN payload divergence** | IEEE 754 allows CPU-dependent quiet NaN bit patterns. | Wasmtime Cranelift `nan_canonicalization = true`; invariant check `finite_transforms` catches any `NaN`/`Inf` entering state. |
| **Event ordering jitter** | Hash-bucket or thread-completion event emission. | Collision/sensor/script events buffered per tick and canonically sorted by `(phase, source_entity, target_entity, event_kind, sequence)` before processing or logging. |

---

## 2. Hierarchical Deterministic RNG Streams

A single global RNG creates brittle coupling: adding a decorative loot roll shifts enemy AI decisions. Aetheria derives independent PRNG streams per subsystem:

```text
stream_seed = blake3("aetheria:rng:v1" || world_seed_le || subsystem_id_le || tick_le)
```

- Adding a new particle/cosmetic stream never mutates combat or level-generation streams.
- Rewinding to tick `T` automatically reconstructs identical stream states without storing RNG arrays per entity.

---

## 3. Compiler & Workspace Build Policy

In workspace Cargo configuration (`.cargo/config.toml` and CI):

- **Never** pass `-C target-cpu=native` to simulation builds or release artifacts.
- Enforce deterministic dependency locking via tracked `Cargo.lock`.
- Enable `enhanced-determinism` and `serde-serialize` on `rapier2d`; statically prohibit `simd8` via feature-unification checks in CI.
- Enforce `clippy::disallowed_methods` on simulation crates for `std::time::SystemTime::now`, `std::time::Instant::now`, `std::collections::HashMap::new` (use `BTreeMap` or canonical wrappers), and `rand::thread_rng`.

---

## 4. Canonical Binary Snapshotting (`postcard`)

Each `WorldSnapshot` encodes:

1. Header: `format_version (u16)`, `tick (u64)`, `world_seed (u64)`, `entity_allocator_state`.
2. Components: sorted by stable `ComponentTypeId (u32)`; inside each column, entries ordered strictly by `EntityId(index, gen)`.
3. Physics state: `rapier2d` serialized rigid bodies, colliders, islands, and broad-phase (`serde-serialize`).
4. Event cursor & deferred command queue.
5. `BLAKE3` checksum (`[u8; 32]`) over bytes `1..4`.

**Target:** `< 0.5 ms` p95 snapshot or restore for a typical 2D action-roguelike floor (~200–500 entities).

---

## 5. Structural Tick-to-Tick Diffing

Comparing raw binary snapshots tells you *that* state changed; agents need to know *what* changed in minimal tokens. `world.diff(snapshot_a, snapshot_b)` computes:

- Set difference on active `EntityId`s → `spawned[]`, `despawned[]`.
- Per-entity component equality check → only changed components are serialized to JSON and diffed field-by-field (`{ path, from, to }`).
- Summary counts + event stream slice for `[tick_a + 1 ..= tick_b]`.

---

## 6. Cross-Platform Verification Gate

A dedicated test binary (`aetheria-determinism-check`) runs the canonical 10,000-tick `aetheria-blueprint` benchmark scenario (movement, combat, projectiles, collisions, RNG loot, room transitions) and prints the final `BLAKE3` hash. CI executes this on:

1. `aarch64-apple-darwin` (macOS ARM64)
2. `x86_64-unknown-linux-gnu` (Linux x86_64)
3. `wasm32-unknown-unknown` (Node/Wasmtime runner)

All three hashes must match byte-for-byte on every pull request touching simulation crates.
