# ADR-0003: Two-Tier Scripting & Declarative Specs

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Agents are strong at editing structured intent-level specs and weak at maintaining 2,000-line hand-rolled state machines. Meanwhile, mega-games still require custom, sandboxed procedural logic with fast hot reload and deterministic execution.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md), [ADR-0001](0001-tech-stack.md), [ADR-0002](0002-determinism-and-snapshotting.md)

---

## 1. Decision: Two-Tier Authoring & Execution Model

### Tier 1 — Declarative Intent Specs (TOML → Compiled Behavior IR)

~80% of game content (weapons, projectiles, status effects, enemy attack patterns, loot tables, waves, room layouts, invariants) is authored as flat, schema-validated TOML tables.

- Compiled once at `world.load` into immutable, compact Behavior IR structs inside `aetheria-sim`.
- Zero scripting VM overhead; trivially diffable, mergeable, and balance-sweepable (parameter sweeps just patch table values).
- Every numeric gameplay knob (damage, cooldown ticks, drop weights in basis points) uses explicit units so agents never confuse seconds, milliseconds, and ticks.

### Tier 2 — Sandboxed WebAssembly Components (`wasmtime` + WIT)

When a game genuinely needs bespoke logic (unique boss phases, complex puzzle mechanics, custom AI heuristics), it runs as a WebAssembly Component behind the narrow `ScriptHost` trait:

- **Engine configuration:**
  - `cranelift_flag_enable("nan_canonicalization", "true")` — eliminates CPU-dependent NaN bit patterns across `f32`, `f64`, and SIMD `v128`.
  - `consume_fuel(true)` — deterministic instruction budget per tick (e.g., 500,000 fuel units/system/tick). Infinite loops trap cleanly and deterministically as an invariant failure (`script_fuel_exhausted`) instead of hanging headless bots.
  - `memory_init_cow(false)` when required for strict deterministic fuel accounting.
  - **Zero ambient WASI authority:** no filesystem, no network, no environment variables, no wall clock, no OS randomness. All external inputs enter via the host WIT interface.

---

## 2. Capability-Scoped WIT Interface Sketch

```wit
package aetheria:sim@0.1.0;

interface host {
    record entity-id { index: u32, gen: u32 }
    record vec2 { x: f32, y: f32 }

    // Read-only world queries (bounded & deterministic order)
    get-pos: func(id: entity-id) -> option<vec2>;
    get-hp: func(id: entity-id) -> option<i32>;
    query-radius: func(center: vec2, radius: f32, tag: string) -> list<entity-id>;

    // Explicit mutation intents queued for the canonical tick phase
    apply-impulse: func(id: entity-id, dx: f32, dy: f32);
    spawn-prefab: func(prefab: string, pos: vec2) -> option<entity-id>;
    emit-event: func(kind: string, payload-json: string);

    // Deterministic subsystem PRNG
    rng-next-u32: func(stream: u32) -> u32;
}

world gameplay-system {
    import host;
    export on-tick: func(tick: u64, dt-ticks: u32) -> result<_, string>;
}
```

Host imports are capability-gated by manifest declaration in `game.toml` (e.g., a UI/telemetry script cannot call `spawn-prefab`).

---

## 3. Stateless-System Hot Reload & Rollback Safety

- **No hidden mutable guest state:** Tier-2 scripts are designed as **stateless systems** over host ECS components. Any persistent per-entity script state lives in a declared typed component in `aetheria-ecs`, automatically participating in `postcard` snapshots, `BLAKE3` hashing, rewind, and `world.diff`.
- **Atomic hot reload:** Recompiling a `.wasm` component swaps the `wasmtime::Instance` cleanly at a tick boundary without tearing down the world or losing simulation history.
- **Deterministic replay compatibility:** Input logs record the active script module `BLAKE3` hash; replays warn explicitly if executed against a different script revision.

---

## 4. Future Adapter Seam (`mlua` / Luau)

Because `aetheria-sim` depends only on the `ScriptHost` trait, a future Phase-3 `mlua` (Luau) backend can be added behind a Cargo feature flag for studios preferring dynamic typing — provided it enforces stripped globals, instruction-count hooks, and ECS-backed state.
