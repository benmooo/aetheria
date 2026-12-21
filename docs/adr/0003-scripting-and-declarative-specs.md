# ADR-0003: Two-Tier Scripting & Declarative Specs

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Agents are strong at editing structured intent-level specs and weak at maintaining 2,000-line hand-rolled state machines. Meanwhile, mega-games still require custom, sandboxed procedural logic with fast hot reload and deterministic execution.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [ADR-0004](0004-agent-protocol-and-session-lifecycle.md) · [File Formats](../specs/file-formats.md)

---

## 1. Decision: Two-Tier Authoring & Execution Model

### Tier 1 — Declarative Intent Specs (TOML → Compiled Behavior IR)

~80% of game content (weapons, projectiles, status effects, enemy attack patterns, loot tables, waves, room layouts, invariants) is authored as flat, schema-validated TOML tables.

- Compiled once at `world.load` into immutable, compact Behavior IR structs inside `aetheria-sim`.
- Zero scripting VM overhead; trivially diffable, mergeable, and balance-sweepable (parameter sweeps just patch table values).
- Every numeric gameplay knob (damage, cooldown ticks, drop weights in basis points) uses explicit unit suffixes (`_ticks`, `_bp`) so agents never confuse seconds, milliseconds, and ticks.
- **Behavior IR capability scope:**
  - **Included:** event/timer triggers (`on_spawn`, `on_hit`, `on_cooldown_ready`, `on_enter_room`), pure predicates (`hp_pct_lt`, `distance_le`, `has_tag`, `has_key`), bounded action lists (`spawn_projectile`, `apply_status`, `modify_stat_bp`, `emit_cue`, `transition_state`), finite state machines (FSMs), and deterministic tick timers/cooldowns.
  - **Explicit non-goals:** no arbitrary loops, no recursion, no dynamic heap allocations, no mutable cross-entity graph traversals. When gameplay genuinely requires general computation, promote it cleanly to Tier 2.
- **Cross-target portability:** Compiles and executes identically on `aarch64`, `x86_64`, and `wasm32-unknown-unknown` with zero extra runtime dependencies.

### Tier 2 — Sandboxed WebAssembly Components (`wasmtime` + WIT)

When a game genuinely needs bespoke logic (unique boss phases, complex puzzle mechanics, custom AI heuristics), it runs as a WebAssembly Component behind the narrow `ScriptHost` trait.

#### Deterministic `wasmtime::Config` (Exact Rust API)

```rust
use wasmtime::{Config, StoreLimitsBuilder};

pub fn deterministic_engine_config() -> wasmtime::Result<Config> {
    let mut config = Config::new();
    // Component Model (WIT) support
    config.wasm_component_model(true);
    // Canonicalize f32/f64/v128 NaN bit patterns across CPU architectures
    config.cranelift_nan_canonicalization(true);
    // Force deterministic semantics for WebAssembly Relaxed SIMD
    config.relaxed_simd_deterministic(true);
    // Disable threads / shared memory (prevents non-deterministic races)
    config.wasm_threads(false);
    // Deterministic synchronous instruction metering; no async wall-clock epochs
    config.consume_fuel(true);
    config.epoch_interruption(false);
    // Disable OS-dependent CoW memory init for uniform fuel accounting
    config.memory_init_cow(false);
    Ok(config)
}

pub fn default_store_limits() -> wasmtime::StoreLimits {
    StoreLimitsBuilder::new()
        .memory_size(16 * 1024 * 1024) // 16 MiB linear memory cap per module
        .table_elements(4_096)         // bounded funcref/externref tables
        .instances(4)
        .memories(1)
        .tables(2)
        .trap_on_grow_failure(false)
        .build()
}
```

> **Implementation Note (`wasmtime 51.0.2`):** The workspace builds `wasmtime` with lean native-only features `["cranelift", "runtime", "std"]`. Because `Config::wasm_threads` is gated behind the `threads` feature, omitting `threads` compiles out WebAssembly threads completely (stronger than runtime disabling). Likewise, `Config::wasm_component_model` is gated behind the `component-model` feature when enabled. The canonical WIT contract is committed at `crates/aetheria-script/wit/aetheria-sim.wit`, and `WasmtimeScriptHost` runs with zero `unsafe` via `OwnedScriptWorld`.

- **Per-tick fuel budget:** Default `500_000` fuel units per system per tick (overridable in `game.toml` within engine maximums). Infinite loops trap cleanly and deterministically as an invariant failure (`script_fuel_exhausted`) instead of hanging headless bots.
- **Zero ambient WASI authority:** No filesystem, no network, no environment variables, no wall clock, no OS randomness. All external inputs enter via the host WIT interface.

#### `wasm32-unknown-unknown` Target Compatibility

`wasmtime` is a native JIT/AOT runtime and **cannot compile to `wasm32-unknown-unknown`**. To keep browser playable slices and CI WASM determinism checks working cleanly:

- `aetheria-script` gates `wasmtime` behind a native-only Cargo feature: `wasmtime-host`.
- **Horizon 1:** Browser `wasm32` playable slices and `aetheria-determinism-check` compile without `wasmtime-host`, executing Tier-1 Behavior IR + compiled Rust blueprint systems identically across native and `wasm32`.
- **Horizon 2:** Projects requiring Tier-2 custom scripts inside browser slices will either (a) invoke them through a browser-native `WebAssembly.Instance` host bridge matching the same `ScriptHost` contract (with deterministic software float/NaN validation at host boundaries), or (b) statically link Rust guest scripts directly into the exported `wasm32` slice bundle when building for distribution.

---

## 2. Canonical Capability-Scoped WIT Interface

This definition is the single source of truth shared with [RFC-0001](../rfc/0001-aetheria-architecture.md):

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

### Host-Boundary Guardrails
- **Finite-float validation:** Every `f32` passed from guest → host (`dx`, `dy`, `center`, `radius`, `pos`) is checked with `is_finite()` and normalized for `-0.0` → `+0.0`. Non-finite inputs are rejected and recorded as `script_invalid_float` violations.
- **Bounded queries & events:** `query-radius` clamps `max-results` to the engine ceiling (default `128`) and returns IDs strictly sorted by `EntityId`. `emit-event` enforces payload byte caps (default `4 KiB`) and per-tick event count caps.
- **Manifest capability gating:** Host imports are gated per module in `game.toml` (e.g., a telemetry-only script cannot invoke `spawn-prefab` or `apply-impulse`). Missing capabilities return a deterministic `ERR_CAPABILITY_DENIED` error at load or call time.

---

## 3. Stateless-System Hot Reload, Trap Recovery & Rollback Safety

- **No hidden mutable guest state:** Tier-2 scripts are **stateless systems** over host ECS components. Persistent per-entity script state lives in declared typed components in `aetheria-ecs`, automatically participating in `postcard` snapshots, `BLAKE3` hashing, rewind, and `world.diff`.
- **Atomic tick-boundary hot reload:** Recompiling a `.wasm` component executes a three-step swap between ticks:
  1. Compile & validate imports/capabilities + instantiate into a staging slot.
  2. Optionally dry-run `on-tick` against a cloned scratch snapshot to catch load-time traps.
  3. Swap the active instance atomically before the next `ScriptPreStep` phase; if validation fails, retain the previous working instance and return structured diagnostics.
- **Deterministic trap & fuel-exhaustion recovery:** If a script traps or exhausts fuel during `ScriptPreStep`:
  - All queued mutation intents emitted by that script *in the failing tick* are discarded atomically (no partial mutation).
  - The host emits a deterministic `InvariantViolation` (`script_trapped` or `script_fuel_exhausted`) with module ID, tick, fuel consumed, and trap reason.
  - World state remains consistent and inspectable via `perceive.digest` and `world.diff`.
- **Deterministic replay compatibility:** `.replay.json` logs record `{ module_id: blake3_hex }` for every active Tier-2 script. Replaying against a different script `BLAKE3` hash emits an explicit warning (or fails in strict CI mode).

---

## 4. Future Adapter Seam (`mlua` / Luau)

Because `aetheria-sim` depends only on the `ScriptHost` trait, a future Horizon 2+ `mlua` (Luau) backend can be added behind a Cargo feature flag for studios preferring dynamic typing — provided it enforces stripped globals, instruction-count hooks, deterministic RNG routing, and ECS-backed state.

---

## 5. Consequences, Risks & Mitigations

### Positive Consequences
- 80% of tuning and content edits never touch a scripting VM and remain cleanly diffable TOML.
- Tier-2 untrusted or agent-authored scripts cannot hang bots, escape the sandbox, or leak wall-clock/OS entropy into gameplay.

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Guest scripts stash state in module linear memory globals | Re-instantiate or reset guest state on `world.rewind`; document stateless contract; optional CI test runs `on-tick` twice with fresh instance and asserts identical mutation intents. |
| Wasmtime fuel cost shifts across Wasmtime minor upgrades | Pin `wasmtime` version in `Cargo.lock`; treat fuel budget as an invariant guardrail rather than a cross-version hash input. |
| Browser slices lack `wasmtime` | Native-only `wasmtime-host` feature gate keeps Tier-1 slices compiling cleanly to `wasm32`. |

---

## 6. Verification Criteria

1. Unit test confirms `aetheria-script` compiles for `wasm32-unknown-unknown` with `wasmtime-host` disabled.
2. Sandbox test verifies an infinite-loop `.wasm` component traps with `script_fuel_exhausted`, leaves zero partial mutations, and terminates deterministically at the exact same tick on macOS ARM64 and Linux x86_64.
3. Sandbox test verifies guest attempts to pass `NaN`/`Inf`, exceed memory caps, or invoke denied capabilities fail cleanly with structured diagnostics.
4. Hot-reload test swaps a `.wasm` module mid-run without losing ECS state or corrupting prior snapshot rewind.
