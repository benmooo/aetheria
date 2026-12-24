# ADR-0010: Engine/Game Decoupling, WIT `aetheria:sim@0.2.0` & Cross-Target Script Parity

- **Status:** Accepted & Implemented
- **Date:** 2026-12-22
- **Horizon:** Horizon 5 (`M6.1`–`M6.3`)
- **Context:** In the H1–H3 baseline, core gameplay mechanics (movement, dash, projectiles, enemy AI, combat, loot) live inside `crates/aetheria-blueprint/src/hooks.rs` (1,334 lines), making Aetheria closer to a roguelike framework than a multi-genre engine. Simultaneously, `crates/aetheria-script/wit/aetheria-sim.wit` (`@0.1.0`) exposes only 7 host calls, and `wasmtime-host` is native-only — meaning Tier-2 scripts authored for native development cannot execute inside exported browser `wasm32` slices.
- **Related:** [RFC-0002](../rfc/0002-production-runtime-multi-genre-and-rollback.md) · [ADR-0003](0003-scripting-and-declarative-specs.md) · [ADR-0007](0007-ecs-memory-model-and-schema-evolution.md) · [ADR-0009](0009-live-player-runtime-2d-art-audio-and-ui.md) · [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md)

---

## 1. Decision: Extract `aetheria-gameplay`, Upgrade WIT to `@0.2.0`, and Unify Native + Web Script Execution

---

## 2. Decoupling `aetheria-blueprint` into `aetheria-gameplay` + External `games/`

### 2.1 Reusable Module Extraction (`crates/aetheria-gameplay`)

Introduce `aetheria-gameplay` as a strictly deterministic, GPU/audio/UI-free library of opt-in 2D gameplay modules composed declaratively in `game.toml`:

| Module | Capability | Reusable Across Genres |
| :--- | :--- | :--- |
| `kinematics_topdown` | Acceleration, friction, dash w/ i-frames, knockback, wall-sliding | Roguelike, twin-stick, action RPG, stealth |
| `kinematics_platformer` | Gravity, variable jump height, **coyote time**, **jump buffering**, wall-slide/jump, one-way platforms, moving platforms | Precision platformer, metroidvania, run-and-gun |
| `combat_core` | Hitbox/hurtbox sweep & overlap, damage in `_bp`, hitstop ticks, invuln frames, projectile TTL/bounce/pierce | Action, shmup, platformer, boss rush |
| `status_effects` | Timed buffs/debuffs, DoT/HoT, stat modifiers (`_bp`), stack rules | RPG, roguelike, strategy |
| `inventory_economy` | Bounded slots, stackable currencies (`_bp`), key bitmasks, loot tables (`sum == 10000`) | All progression games |
| `spatial_ai` | Grid BFS/A* steering, line-of-sight checks, patrol/chase/telegraph FSM hooks | Top-down, stealth, platformer enemies |
| `world_flow` | Room/level transitions, doors/gates/switches, checkpoints, dialogue trigger FSM | All multi-room/multi-stage games |

- **Compatibility facade:** `aetheria-blueprint` shrinks into a thin re-export wrapper / template generator referencing `aetheria-gameplay`, preserving all existing 10,000-tick benchmark hashes and tests.
- **Externalized game project:** The full action-roguelike moves to `games/crypt_roguelike/` authored strictly as an external project directory (`game.toml`, `tables/`, `prefabs/`, `levels/`, `ui/`, `assets/`, `scripts/`, `replays/`).

---

## 3. Expanded Capability-Scoped WIT Contract (`aetheria:sim@0.2.0`)

Replace the 7-function `@0.1.0` interface with a general-purpose, deterministic, bounded `@0.2.0` contract (retaining `@0.1.0` shim compatibility during migration):

```wit
package aetheria:sim@0.2.0;

interface host {
    record entity-id { index: u32, gen: u32 }
    record vec2 { x: f32, y: f32 }
    record aabb { min-x: f32, min-y: f32, max-x: f32, max-y: f32 }
    record input-state {
        player-id: u8,
        move-x: s8,
        move-y: s8,
        aim-x: s16,
        aim-y: s16,
        action-bits: u32,
    }

    // Read-only world & input queries (canonical EntityId order, bounded caps)
    get-input: func(player-id: u8) -> option<input-state>;
    get-component-json: func(id: entity-id, component: string) -> option<string>;
    query-radius: func(center: vec2, radius: f32, tag: string, max-results: u32) -> list<entity-id>;
    query-aabb: func(bounds: aabb, tag: string, max-results: u32) -> list<entity-id>;
    query-tag: func(tag: string, max-results: u32) -> list<entity-id>;

    // Explicit mutation intents queued & applied in canonical tick order
    spawn-prefab: func(prefab: string, pos: vec2) -> option<entity-id>;
    despawn: func(id: entity-id);
    patch-component-json: func(id: entity-id, component: string, patch-json: string) -> result<_, string>;
    apply-impulse: func(id: entity-id, dx: f32, dy: f32);
    request-level-transition: func(level-id: string, entry-spawn: string);

    // Authoritative events & downstream presentation/UI signals
    emit-event: func(kind: string, payload-json: string);
    emit-cue: func(cue-id: string, pos: vec2, intensity: f32);
    emit-ui-signal: func(key: string, value-json: string);

    // Deterministic subsystem PRNG (RngSubsystem::Script + stream)
    rng-next-u32: func(stream: u32) -> u32;
}

world gameplay-system {
    import host;
    export on-load: func(level-id: string) -> result<_, string>;
    export on-tick: func(tick: u64, dt-ticks: u32) -> result<_, string>;
}
```

### Host-Boundary Guardrails (All Targets)

1. **Finite-float canonicalization:** Every `f32` crossing guest → host is checked via `is_finite()` and normalized (`-0.0` → `+0.0`). Invalid values trigger `script_invalid_float`.
2. **Schema-validated component patches:** `patch-component-json` validates against the ECS `ComponentMeta` schema and rejects unregistered or read-only components.
3. **Bounded queries & payloads:** `max-results <= 128`, JSON payload `<= 4 KiB`, max events/cues per tick capped in `game.toml`.
4. **Capability scopes:** Per-module allowlists in `game.toml` (`read_world`, `mutate_world`, `spawn`, `level_flow`, `cues`, `ui_signals`, `rng`). Unauthorized calls return `ERR_CAPABILITY_DENIED`.
5. **Deterministic mutation ordering:** All queued intents (`spawn`, `despawn`, `patch`, `impulse`, `level-transition`) execute in canonical `(script_priority, invocation_order, EntityId)` order at the end of `ScriptPreStep`.

---

## 4. Closing the Native vs. `wasm32` Scripting Parity Gap

Every game script written against `aetheria:sim@0.2.0` must execute identically across all three runtime modes:

| Execution Mode | Runtime Mechanism | Hot Reload | VM Overhead | Primary Use Case |
| :--- | :--- | :--- | :--- | :--- |
| **Native Dev / CLI / CI** | `WasmtimeScriptHost` (`wasmtime 51`, NaN canonicalization, fuel metering, zero WASI) | Atomic tick-boundary swap | Low | Agent iteration, headless bots, server CI |
| **Browser Dev Slice** | JS/WASM `WebAssembly.Instance` host bridge wired to `aetheria-wasm` ABI | Swap module between ticks | Low | Live browser iteration with `.wasm` scripts |
| **Release Distribution (`aetheria build`)** | `StaticGuestPlugin` trait — guest Rust scripts compiled directly into the target binary | None (AOT) | **Zero** | Shipping Web & Desktop player executables |

### `StaticGuestPlugin` Contract

```rust
pub trait StaticGuestPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn on_load(&mut self, host: &mut dyn ScriptHostApi, level_id: &str) -> Result<(), ScriptError>;
    fn on_tick(&mut self, host: &mut dyn ScriptHostApi, tick: u64, dt_ticks: u32) -> Result<(), ScriptError>;
}
```

Because `WasmtimeScriptHost`, the browser `WebAssembly.Instance` bridge, and `StaticGuestPlugin` all route every read and mutation through the **same `ScriptHostApi` validation and queuing layer**, cross-mode parity is enforced mechanically by a CI test that executes the same 10,000-tick scenario across all three modes and asserts byte-identical `BLAKE3` hashes.

---

## 5. Multi-Genre Proof: `games/skybound_platformer/`

To verify that Aetheria genuinely escaped roguelike coupling, Horizon 5 delivers a second, completely distinct playable game under `games/skybound_platformer/`:

- **Genre:** 2D precision side-scrolling platformer.
- **Mechanics:** Gravity, variable jump height, coyote time (`6 ticks`), jump buffering (`6 ticks`), wall-slide/wall-jump, moving platforms, one-way ledges, spike hazards, collectible shards, checkpoint flags, and goal gate.
- **Authoring rule:** Built **exclusively** using TOML specs, `aetheria-gameplay`'s opt-in `kinematics_platformer` / `combat_core` / `world_flow` modules, `assets/sprites/*.toml`, `tables/audio.toml`, `ui/*.toml`, and `aetheria:sim@0.2.0` scripts — **zero modifications to core engine crates** (`aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-sim`, `aetheria-render`, `aetheria-protocol`).
- **Verification:** Extended `verify.reachability` supports optional platformer jump-arc connectivity edges (max horizontal/vertical jump envelope derived from gravity & jump velocity) so agents can statically prove every platformer stage is beatable.

---

## 6. Consequences, Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Extracting `aetheria-gameplay` perturbs existing 10k-tick roguelike hashes | Keep canonical benchmark test running inside every wave; require byte-identical hashes against `scripts/canonical_determinism_hashes.json`. |
| Browser `WebAssembly.Instance` NaN bits differ from Wasmtime Cranelift NaN canonicalization | Enforce host-boundary float validation + software NaN rejection on every guest→host call; forbid raw guest float bits entering ECS. |
| JSON patch overhead slows `on-tick` scripts | Keep hot numeric paths (`apply-impulse`, `get-input`, spatial queries) typed binary; reserve JSON patching for sparse state changes and cap patches/tick. |
| Over-generalized abstractions turn `aetheria-gameplay` into bloat | Modules are opt-in in `game.toml` and strictly limited to patterns proven by `crypt_roguelike` and `skybound_platformer`. |

---

## 7. Verification Criteria

1. `games/crypt_roguelike/` passes all existing 10,000-tick determinism hashes identically to the H1–H3 baseline.
2. `games/skybound_platformer/` compiles, passes `spec.validate`, jump-arc `verify.reachability`, runtime invariants, and plays live in both `aetheria-player` and browser `viewer/` with **zero edits** to core engine crates.
3. Same `aetheria:sim@0.2.0` test script executes over `WasmtimeScriptHost`, browser `WebAssembly.Instance` bridge, and `StaticGuestPlugin` with byte-identical 10,000-tick `BLAKE3` hashes.
4. Unauthorized host calls reliably return `ERR_CAPABILITY_DENIED`; non-finite floats trigger `script_invalid_float` across all three runtimes.
