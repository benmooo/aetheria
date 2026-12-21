# Specification: Project File Formats & Binary Snapshot Layout

- **Status:** Normative (Baseline v0.1)
- **Applies To:** `aetheria-spec`, `aetheria-ecs`, `aetheria-sim`, `aetheria-verify`, `aetheria-cli`
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0002](../adr/0002-determinism-and-snapshotting.md) · [ADR-0003](../adr/0003-scripting-and-declarative-specs.md) · [ADR-0007](../adr/0007-ecs-memory-model-and-schema-evolution.md)

Every authoring file in an Aetheria project is **UTF-8, diffable text** validated strictly against JSON Schema 2020-12 (`deny_unknown_fields` enabled by default). Unknown fields fail validation with exact `file:line:column` diagnostics and `fix_hint` suggestions.

---

## 1. Explicit Unit Conventions

| Suffix | Type | Meaning |
| :--- | :--- | :--- |
| `_ticks` | `u32` / `u64` | Discrete simulation ticks at `tick_hz` (default `60` Hz; `1 tick = 16.67 ms`) |
| `_bp` | `i64` / `u32` | Fixed-point basis points (`100 bp = 1.00` unit; loot weights sum to `10000`) |
| `_px` / `_units` | `f32` (finite) | Y-down world units (`1 tile = 16.0` world units by default) |
| `_us` | `u64` | Microseconds (telemetry/budget metrics only; never enters gameplay math) |
| `_bytes` | `u64` | Memory / payload byte caps |

---

## 2. Project Manifest — `game.toml`

Root configuration required in every Aetheria project directory.

```toml
[project]
id = "crypt-delver"
name = "Crypt Delver"
format_version = 1
blueprint = "aetheria-blueprint@0.1"

[simulation]
tick_hz = 60
entity_cap = 16384
tick_budget_us = 2000
checkpoint_every = 60
max_retained_checkpoints = 600   # 10 minutes at 1 checkpoint/sec

[paths]
tables = "tables"
prefabs = "prefabs"
levels = "levels"
invariants = "invariants"
assets = "assets/manifest.toml"
scripts = "scripts"
replays = "replays"

[budgets]
max_texture_px = 2048
max_asset_memory_bytes = 67108864 # 64 MiB
max_collider_vertices = 32
max_rooms_per_floor = 64

[scripts.boss_phase2]
path = "scripts/boss_phase2.wasm"
fuel_per_tick = 500000
capabilities = ["read_world", "apply_impulse", "spawn_prefab", "emit_event", "rng"]
```

**Validation rules:**
- `format_version` must be supported by the loaded engine binary.
- `tick_hz` must be `>= 1` and `<= 240` (default `60`).
- All paths must resolve strictly within the project root (no `..` or escaping symlinks).
- Script `capabilities` must come from the allowlist: `read_world`, `apply_impulse`, `spawn_prefab`, `emit_event`, `rng`.

---

## 3. Prefabs — `prefabs/*.toml`

Flat component composition with optional single inheritance (`extends`).

```toml
[prefab.actor_base]
components."core.tags" = ["actor"]

[prefab.actor_base.components."combat.health"]
hp_bp = 10000
max_hp_bp = 10000

[prefab.player]
extends = "actor_base"

[prefab.player.components."core.tags"]
# Child list overrides parent unless merge policy is explicit
value = ["actor", "player"]

[prefab.player.components."core.collider2d"]
shape = "circle"
radius = 6.0
layer = "player"
mask = ["world", "enemy", "pickup", "door"]

[prefab.player.components."combat.stamina"]
stamina_bp = 10000
max_stamina_bp = 10000
regen_per_tick_bp = 120
```

**Validation rules:**
- Inheritance cycles fail immediately (`ERR_PREFAB_CYCLE`).
- Max inheritance depth: `8`.
- Every component key must match a registered `ComponentMeta::canonical_name`, and its fields must validate against `ComponentMeta::json_schema`.
- No non-finite floats (`NaN`, `Inf`).

---

## 4. Tuning Tables — `tables/*.toml`

### Weapons (`tables/weapons.toml`)
```toml
[weapon.pulse_carbine]
display_name = "Pulse Carbine"
rarity = "rare"
pattern = "burst"            # single | burst | spread | melee_arc
burst_count = 3
burst_spacing_ticks = 4
cooldown_ticks = 24
projectile_prefab = "bolt_energy"
damage_bp = 1200             # 12.00 HP
stamina_cost_bp = 800
knockback_impulse = 140.0
```

### Enemies (`tables/enemies.toml`)
```toml
[enemy.slime_basic]
prefab = "slime_basic"
hp_bp = 3000
move_speed = 48.0
aggro_radius = 128.0
telegraph_ticks = 18
attack_cooldown_ticks = 45
damage_bp = 1000
loot_table = "enemy_common"
```

### Loot Tables (`tables/loot.toml`)
```toml
[loot.enemy_common]
rolls = 1

[[loot.enemy_common.entries]]
item = "none"
weight_bp = 5500

[[loot.enemy_common.entries]]
item = "coin_bronze"
weight_bp = 3500

[[loot.enemy_common.entries]]
item = "potion_small"
weight_bp = 1000
```

**Validation rules:**
- All `projectile_prefab`, `prefab`, and `loot_table` references must resolve.
- Every `[loot.<id>]` table's `entries[*].weight_bp` **must sum to exactly `10000`** (`loot_weights_sum_10000`).

---

## 5. Levels & Tilemaps — `levels/*.toml`

Y-down screen-aligned grid ([ADR-0005 §2](../adr/0005-perception-pyramid-and-drawlist-ir.md)).

### ASCII Encoding (Default)
```toml
[level]
id = "floor_01_hub"
tile_size = 16
theme = "crypt_slate"
encoding = "ascii"          # ascii | rle
entry = "spawn_main"
exit = "door_exit"
player_clearance_margin = 1.25

[legend]
"#" = "wall_solid"
"." = "floor_stone"
"P" = "spawn:player"
"E" = "spawn:slime_basic"
"K" = "spawn:key_bronze"
"D" = "door_locked:key_bronze"
"X" = "door_exit"

layout = """
################
#P...#....E....#
#....D...###...#
#..K.#....#....#
#....#....#...X#
################
"""

[[connections]]
door_id = "door_exit"
target_level = "floor_01_boss"
target_entry = "spawn_main"
```

### RLE Encoding (Large Rooms)
For large maps (>64×64), `encoding = "rle"` encodes rows as `<count><glyph>` runs separated by newlines (e.g., `16#\n1#1P3.1#4.1E4.1#\n...`).

**Validation rules:**
- Every row must have identical decoded width (rectangular grid).
- Every glyph in `layout` must appear in `[legend]`.
- Exactly one `entry` marker must exist (or matching named spawn override).
- All `target_level` / `target_entry` references must resolve across the project.
- Static reachability solver checks corridor clearance, exit reachability, and key-lock solvability ([ADR-0006 §3](../adr/0006-verification-harness-and-synthetic-qa.md)).

---

## 6. Declarative Invariants — `invariants/*.toml`

```toml
[[invariant]]
id = "no_wall_tunneling"
kind = "max_penetration"
severity = "error"
max_depth = 1.0

[[invariant]]
id = "finite_transforms"
kind = "finite_components"
severity = "fatal"
components = ["core.transform2d", "core.velocity"]

[[invariant]]
id = "hp_within_bounds"
kind = "field_range"
severity = "error"
component = "combat.health"
field = "hp_bp"
min = 0
max_field = "max_hp_bp"

[[invariant]]
id = "non_negative_currency"
kind = "field_range"
severity = "error"
component = "core.inventory"
field = "gold_bp"
min = 0

[[invariant]]
id = "tick_budget_us"
kind = "tick_duration_max"
severity = "warn"
max_us = 2000
```

---

## 7. Asset Manifest — `assets/manifest.toml`

Content-addressed registry enforcing Horizon 1/2 asset guardrails before content enters a level.

```toml
[palette]
max_colors = 32
allowed_hex = ["#0f172a", "#1e293b", "#38bdf8", "#f43f5e", "#facc15"]

[[asset]]
id = "sprite_player_idle"
path = "assets/sprites/player_idle.png"
kind = "spritesheet"
blake3 = "e3b0c44298fc1c149afbf4c8996fb924..."
width_px = 64
height_px = 16
frame_count = 4
bytes = 2048
```

**Validation rules:** `blake3` digest matches file contents; `width_px`, `height_px`, total `bytes`, and palette distance stay within `game.toml` `[budgets]`.

---

## 8. Replay Log — `replays/*.replay.json`

Self-describing canonical JSON (UTF-8, sorted keys) suitable for Git commits and CI regression gates.

```json
{
  "format_version": 1,
  "engine_version": "0.1.0",
  "blueprint": "aetheria-blueprint@0.1",
  "spec_hash": "ab12cd34...",
  "script_hashes": {
    "boss_phase2": "99887766..."
  },
  "level_id": "floor_01_hub",
  "seed": 42,
  "tick_hz": 60,
  "total_ticks": 600,
  "inputs": [
    { "tick": 0, "player_id": 0, "move_x": 1, "move_y": 0, "aim_x": 32767, "aim_y": 0, "buttons": 0 },
    { "tick": 18, "player_id": 0, "move_x": 1, "move_y": 0, "aim_x": 32767, "aim_y": 0, "buttons": 4 }
  ],
  "expected_checkpoints": [
    { "tick": 300, "hash": "11223344..." },
    { "tick": 600, "hash": "55667788..." }
  ],
  "expected_violations": []
}
```

- `inputs` is **sparse** (stores frames where input changes; omitted ticks hold the previous frame or neutral depending on `hold_mode`, default `hold_last`).
- `spec_hash` is `BLAKE3` over all compiled TOML specs. If a replay runs with mismatched `spec_hash` or `script_hashes`, `replay.verify` warns (or fails in `--strict` CI mode).

---

## 9. Binary `WorldSnapshot` Format (`*.snap.bin`)

Exact wire layout specified in [ADR-0002 §4](../adr/0002-determinism-and-snapshotting.md):

```text
+---------------+-------------------+------------------+----------------------+-------------------+
| Magic "AETH"  | format_version    | schema_hash      | postcard payload     | BLAKE3 MAC        |
| 4 bytes ASCII | 2 bytes (u16 LE)  | 32 bytes         | variable length      | 32 bytes          |
+---------------+-------------------+------------------+----------------------+-------------------+
                                                                                ^ covers bytes 0..len-32
```

Inside `postcard payload` (strictly no `deserialize_any`, no `#[serde(flatten)]`, no untagged enums):
1. Header (`tick`, `world_seed`, `tick_hz`, `generations`, `free_list`)
2. Sorted component columns keyed by `ComponentTypeId (u32)`, entries sorted by `EntityId`
3. Complete `rapier2d` state (`RigidBodySet`, `ColliderSet`, `IslandManager`, `DefaultBroadPhase`, `NarrowPhase`, `ImpulseJointSet`, `MultibodyJointSet`, `CCDSolver`, `IntegrationParameters`)
4. Event cursor, deferred `Commands` queue, sorted pending events, active RNG counters

> **Standalone physics envelope (`AEPH`):** `aetheria-physics::Rapier2dBackend` serializes its self-contained state using the same integrity pattern with magic `b"AEPH"`, `format_version: u16` (LE), `postcard` payload, and trailing 32-byte `BLAKE3` MAC. `aetheria-sim::SimSnapshot` composes both `AETH` (ECS) and `AEPH` (physics) envelopes into the combined simulation hash.
