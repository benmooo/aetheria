# Skybound Platformer (`games/skybound_platformer`)

External 2D precision side-scrolling platformer built purely from declarative TOML specs, `aetheria-gameplay` modules (`kinematics_platformer`, `combat_core`, `world_flow`), and an `aetheria:sim@0.2.0` script — **zero edits to core engine crates** per `ADR-0010` §5.

## Controls (`input.toml` — `InputFrameV2`)

| Action | Bit | Keyboard | Gamepad |
| :--- | :---: | :--- | :--- |
| `jump` | `0` | `Space`, `W`, `ArrowUp`, `Z` | `South` |
| `dash` | `1` | `Shift`, `K`, `X` | `East`, `RightShoulder` |
| `interact` | `2` | `E`, `F` | `North`, `West` |
| `pause` | `31` | `Escape`, `P` | `Start` |

Horizontal movement uses the quantized `InputFrameV2::move_x` axis (`A`/`D` or `ArrowLeft`/`ArrowRight`). Holding Down (`S`/`ArrowDown`) on a one-way ledge (`=` / `-`) requests drop-through.

## Core Mechanics (`aetheria-gameplay::kinematics_platformer`)

Uses default `PlatformerConfig` tuning at 60 Hz (`tile_size = 16`):

- **Coyote time:** `6 ticks` (100 ms forgiveness window after stepping off a ledge).
- **Jump buffer:** `6 ticks` (100 ms pre-landing input buffer).
- **Variable jump height:** Releasing jump while ascending multiplies upward `vy` by `0.45`.
- **Jump envelope:** `max_run_speed = 135.0`, `gravity = 620.0`, `jump_speed = 245.0` → apex ≈ `48.4 px` (`3.02 tiles`), flat horizontal span ≈ `106.7 px` (`6.67 tiles`).
- **Wall-slide / wall-jump:** `wall_slide_max_speed = 75.0`, `wall_jump_vx = 165.0`, `wall_jump_vy = 230.0`, `wall_jump_lock_ticks = 8`.
- **One-way ledges & moving platforms:** Supports both `one_way_platform` (`=`) and `one_way:up` (`-`), plus deterministic waypoint ping-pong platforms via `scripts/moving_platform_hazard.wat`.

## Stages

1. **`levels/stage_01_ascent.toml`** (`32×10`, `skybound_dawn`)
   - Solid ground gaps within jump arc, `one_way_platform` (`=`) & `one_way:up` (`-`) ledges, `spike_hazard` (`^`), checkpoint flag (`C`), azure key (`K`) unlocking `door_locked:key_azure` (`D`), optional shard (`S` = `shard:sky_01`), and `door_exit` (`X`) transitioning to `stage_02_sky_citadel`.
   - Solvable under default `PlatformerReachConfig` (`max_jump_height_tiles = 3.0`, `max_jump_distance_tiles = 5.0`).
2. **`levels/stage_02_sky_citadel.toml`** (`36×11`, `skybound_citadel`)
   - Features a 2-tile-wide vertical **wall-jump chimney**, spike pit, elevated `one_way_platform` / `one_way:up` sky bridges, checkpoint (`C`), azure key (`K`) & locked door (`D`), optional shard (`S` = `shard:sky_02`), and `door_exit` (`X`).
   - Solvable with `allow_wall_jump = true`, `wall_jump_height_tiles = 2.5`, `wall_jump_distance_tiles = 3.0`.

## Directory Layout

- `game.toml` — Project manifest (`id = "skybound-platformer"`, 60 Hz, budgets, relative paths).
- `input.toml` — `InputFrameV2` action-map bindings.
- `invariants/core.toml` — Runtime invariants (anti-tunneling, finite transforms, HP/stamina bounds, tick budget).
- `tables/` — `weapons.toml`, `enemies.toml`, `loot.toml` (all `weight_bp` sums `== 10000`), and `audio.toml` (jump, land, wall_jump, dash, shard_pickup, checkpoint, goal, BGM).
- `prefabs/actors.toml` — Player runner, shard pickup, azure key, moving platform, checkpoint flag, spike hazard, goal gate, sky drone, spike sentry, and wind gust projectile.
- `levels/` — `stage_01_ascent.toml` and `stage_02_sky_citadel.toml`.
- `assets/manifest.toml` — 16-color palette and placeholder content-addressed metadata (`blake3`, `bytes = 0`).
- `assets/sprites/runner.toml` — Sprite sheet spec (`16×16` cells on `128×32` sheet) with `idle`, `run`, `jump`, `fall`, and `wall_slide` clips.
- `ui/hud.toml` — Gameplay HUD with `0.0%` center safe-zone occlusion.
- `i18n/en.toml`, `i18n/zh-CN.toml` — Full localization coverage with zero missing keys.
- `scripts/moving_platform_hazard.wat` — Tier-2 WAT script targeting `aetheria:sim@0.2.0` (`aetheria_host` ABI).

## Verification Commands

```sh
# Audio table & manifest validation
cargo +stable run --offline -p aetheria-cli -- --project games/skybound_platformer --json audio inspect --dry-run

# UI layout, i18n, and safe-zone occlusion validation (en + zh-CN)
cargo +stable run --offline -p aetheria-cli -- --project games/skybound_platformer --json ui validate --locale i18n/en.toml
cargo +stable run --offline -p aetheria-cli -- --project games/skybound_platformer --json ui validate --locale i18n/zh-CN.toml

# Spec validation via inline TOML file map (`aetheria spec validate`)
python3 -c '
import json, pathlib
root = pathlib.Path("games/skybound_platformer")
files = {str(p.relative_to(root)): p.read_text() for p in sorted(root.rglob("*.toml"))}
print(json.dumps({"files": files}))
' | xargs -0 -I{} cargo +stable run --offline -p aetheria-cli -- --json spec validate --params '{}'
```
