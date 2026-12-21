# Specification: `aetheria-blueprint` — 2D Action-Roguelike Reference

- **Status:** Normative (Horizon 1 Wedge, Baseline v0.1)
- **Applies To:** `aetheria-blueprint`, `aetheria-sim`, `aetheria-verify`, `aetheria-determinism-check`
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0002](../adr/0002-determinism-and-snapshotting.md) · [ADR-0005](../adr/0005-perception-pyramid-and-drawlist-ir.md) · [ADR-0006](../adr/0006-verification-harness-and-synthetic-qa.md) · [ADR-0007](../adr/0007-ecs-memory-model-and-schema-evolution.md)

`aetheria-blueprint` is the proving-ground genre skeleton that exercises every layer of Aetheria: hybrid continuous/discrete physics, fixed-point economy, hierarchical RNG, key-lock progression, Tier-0/1/2 perception, invariants, bots, and cross-platform determinism.

---

## 1. Coordinate, Time & Unit Contract

- **World coordinates:** Y-down screen-aligned 2D space (`(0,0)` top-left, `+X` East, `+Y` South, `1 tile = 16.0` world units).
- **Fixed timestep:** `TICK_HZ = 60` (`dt = 1/60 s` logical constant).
- **Numeric split:**
  - **Exact integer / fixed-point (`i64` basis points `*_bp`, `u32`/`u64` ticks):** HP, max HP, stamina, currency, damage, drop weights, cooldowns, timers, i-frames, hitstop.
  - **Deterministic `f32` (`rapier2d enhanced-determinism` + `libm`):** positions, velocities, impulses, collider shapes, knockback vectors, raycasts. All floats are normalized (`-0.0` → `+0.0`) before hashing/snapshotting.

---

## 2. Quantized `InputFrame`

```rust
#[repr(C)]
#[derive(Copy, Clone, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InputFrame {
    pub player_id: u8,
    pub move_x: i8,      // clamped to -1..=1
    pub move_y: i8,      // clamped to -1..=1
    pub aim_x: i16,      // fixed-point unit vector X (-32767..=32767)
    pub aim_y: i16,      // fixed-point unit vector Y (-32767..=32767)
    pub buttons: u16,    // bitflags below
}
```

| Bit | Flag | Action |
| :--- | :--- | :--- |
| `0` (`0x0001`) | `PRIMARY` | Fire weapon / primary melee attack |
| `1` (`0x0002`) | `SECONDARY` | Secondary / charged skill |
| `2` (`0x0004`) | `DASH` | Dash with i-frames (consumes stamina) |
| `3` (`0x0008`) | `INTERACT` | Open door / chest / trigger switch |
| `4` (`0x0010`) | `USE_ITEM` | Consume active pickup (e.g., potion) |

Quantizing inputs to integers eliminates controller-rounding and float-formatting drift across native, browser, and replay logs.

---

## 3. Core ECS Component Catalog

| Canonical Name | Key Fields | Persisted | Diffed |
| :--- | :--- | :--- | :--- |
| `core.transform2d` | `x: f32, y: f32, rot: f32` | Yes | Yes |
| `core.velocity` | `vx: f32, vy: f32` | Yes | Yes |
| `core.collider2d` | `shape, radius/half_extents, layer, mask, is_sensor` | Yes | Yes |
| `core.tags` | `BTreeSet<String>` | Yes | Yes |
| `core.prefab_ref` | `prefab_id: String` | Yes | Yes |
| `combat.health` | `hp_bp: i64, max_hp_bp: i64, invuln_ticks: u32` | Yes | Yes |
| `combat.stamina` | `stamina_bp: i64, max_stamina_bp: i64, regen_per_tick_bp: i64` | Yes | Yes |
| `combat.weapon_loadout` | `weapon_id: String, burst_remaining: u8` | Yes | Yes |
| `combat.cooldowns` | `primary_ticks: u32, secondary_ticks: u32, dash_ticks: u32, burst_ticks: u32` | Yes | Yes |
| `combat.status_effects` | `Vec<StatusInstance>` (sorted by `(kind, source_entity)`) | Yes | Yes |
| `combat.projectile` | `owner: EntityId, damage_bp: i64, ttl_ticks: u32, pierce_left: u8` | Yes | Yes |
| `core.inventory` | `gold_bp: i64, keys: BTreeSet<String>, items: BTreeMap<String, u32>` | Yes | Yes |
| `ai.brain` | `state: AiState, state_ticks: u32, target: Option<EntityId>` | Yes | Yes |
| `world.door` | `door_id: String, required_key: Option<String>, is_open: bool, target_level: Option<String>` | Yes | Yes |
| `world.key_item` | `key_id: String` | Yes | Yes |
| `world.room_bounds` | `room_id: String, x, y, w, h, state: RoomState` | Yes | Yes |

---

## 4. Authoritative State Machines

### Player State Machine
```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Move : move != (0,0)
    Move --> Idle : move == (0,0)
    Idle --> Dash : DASH & stamina >= cost & cd == 0
    Move --> Dash : DASH & stamina >= cost & cd == 0
    Dash --> Move : dash_ticks == 0 & move != (0,0)
    Dash --> Idle : dash_ticks == 0 & move == (0,0)
    Idle --> Attack : PRIMARY & cd == 0
    Move --> Attack : PRIMARY & cd == 0
    Attack --> Idle : attack_ticks == 0
    Idle --> Dead : hp_bp <= 0
    Move --> Dead : hp_bp <= 0
    Dash --> Dead : hp_bp <= 0
    Attack --> Dead : hp_bp <= 0
```
- `Dash` grants `invuln_ticks` (i-frames) against enemy contact/projectiles while still colliding against solid walls (`no_wall_tunneling`).

### Enemy AI State Machine
`Idle` → `Patrol` → `Chase` (player in `aggro_radius` with LOS) → `Telegraph` (`telegraph_ticks`, clear visual warning in Tier-1/Tier-2) → `Attack` → `Recover` (`attack_cooldown_ticks`) → `Chase` / `Dead`. Hit reactions can briefly enter `Stagger`.

### Room Progression State Machine
`Unvisited` → `LockedCombat` (when enemy count > 0 and player enters) → `Cleared` (all room enemies defeated) → `ExitOpen`.

---

## 5. Simulation vs Presentation Boundary

| Concern | Owner | Inside `BLAKE3` State Hash? |
| :--- | :--- | :--- |
| **`hitstop_ticks`** (freeze-frames affecting input/timing feel) | `aetheria-sim` | **Yes** (authoritative gameplay timing) |
| **Hurt/invulnerability frames (`invuln_ticks`)** | `aetheria-sim` | **Yes** |
| **Audio SFX triggers** (e.g., `sfx_pulse_fire`, `sfx_slime_hit`) | `PresentationCue` event → `viewer/` / audio backend | **No** (emitted deterministically, consumed downstream) |
| **Screen shake amplitude & camera smoothing** | `aetheria-render` / `viewer/` | **No** |
| **Cosmetic hit sparks, dust, floating damage text** | `aetheria-render` / `viewer/` | **No** |
| **Render interpolation factor (`alpha ∈ [0, 1]`)** | `aetheria-render` / `viewer/` | **No** |

This ensures tweaking audio volume, particle counts, or shader juice **never** invalidates a replay hash or triggers false determinism failures.

---

## 6. Reference Invariant Pack

`aetheria-blueprint` ships with these default invariants enabled in `verify` and `playtest` modes:

1. `finite_transforms` (`fatal`) — no `NaN`/`Inf` in `Transform2D` or `Velocity`.
2. `no_wall_tunneling` (`error`) — penetration depth against `wall_solid` `<= 1.0` unit.
3. `no_out_of_bounds` (`error`) — all active actors/projectiles inside active room bounds `+ margin`.
4. `hp_within_bounds` (`error`) — `0 <= hp_bp <= max_hp_bp`.
5. `non_negative_currency` (`error`) — `gold_bp >= 0`.
6. `cooldowns_monotonic` (`error`) — active cooldowns decrement by exactly 1 tick unless explicitly reset by ability trigger.
7. `no_orphan_projectiles` (`error`) — every projectile decrements `ttl_ticks` and despawns on expiry/wall impact.
8. `entity_cap_respected` (`error`) — live entities `<= game.toml` `entity_cap`.
9. `tick_budget_us` (`warn` / perf gate `error`) — p95 tick time `<= 2000 us`.

---

## 7. Canonical 10,000-Tick Determinism Benchmark Scenario

Executed by `aetheria-determinism-check` in CI across **macOS ARM64**, **Linux x86_64**, and **`wasm32-unknown-unknown`**:

- **Floor:** `floor_01_benchmark` (4 interconnected rooms, locked door + key, 18 enemies, destructible crates, spike hazards, exit portal).
- **Seed:** `0xAE74_E21A_0000_0001`.
- **Duration:** `10,000` ticks (~166.7 seconds of gameplay at 60 Hz).
- **Deterministic input script:** Exercises diagonal movement, wall sliding, CCD dashes across corridors, burst-weapon projectiles, melee arcs, enemy aggro/telegraph/attack loops, damage + `hitstop_ticks`, loot table RNG rolls, key pickup, door unlock, and room transitions.
- **Checkpoints verified:** Every `1,000` ticks plus final tick `10,000` — all 11 `BLAKE3` hashes must match byte-for-byte across all three targets.
- **Throughput benchmark:** Same scenario in release mode with 200 active entities must achieve `≥ 10,000 ticks/sec` single-core.
