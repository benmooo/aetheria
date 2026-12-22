# Crypt Roguelike (`games/crypt_roguelike`)

Externalized 2D action-roguelike project directory extracted from the embedded `aetheria-blueprint` template per `ADR-0010` §2.

## Directory Layout

- `game.toml` — Root project manifest (`id = "crypt-roguelike"`, 60 Hz simulation, budgets, relative paths).
- `tables/`
  - `weapons.toml` — Weapon definitions (`pulse_carbine`, `blade_arc`).
  - `enemies.toml` — Enemy archetypes (`slime_basic`, `dasher_mite`, `turret_orb`).
  - `loot.toml` — Weighted loot tables (`sum(weight_bp) == 10000`).
  - `audio.toml` — Mixer buses, SFX cues (`sfx_pulse_fire`, `sfx_dash`, `sfx_slime_hit`, `sfx_door_open`, `sfx_key_pickup`), and BGM (`crypt_theme`).
- `prefabs/actors.toml` — Inheritance-resolved prefabs for player, enemies, projectiles, crates, hazards, and pickups.
- `levels/`
  - `floor_01_hub.toml` — Starter hub floor.
  - `floor_01_benchmark.toml` — Canonical 4-room, 10,000-tick determinism benchmark floor.
- `invariants/core.toml` — Declarative simulation invariants.
- `ui/hud.toml` — Declarative gameplay HUD (zero center occlusion).
- `i18n/{en,zh-CN}.toml` — Localization tables for English and Simplified Chinese.
- `input.toml` — Action-map v2 bindings aligned with `InputFrameV2::action_bits`.
- `assets/manifest.toml` — Palette and content-addressed asset manifest stubs referenced by `tables/audio.toml` (placeholder zero-byte stubs; replace `blake3` and `bytes` when bundling real WAV/OGG files).

## Validation Commands

```sh
# Audio table & manifest validation
cargo +stable run --offline -p aetheria-cli -- --project games/crypt_roguelike --json audio inspect --dry-run

# Declarative UI layout, i18n, and safe-zone occlusion validation
cargo +stable run --offline -p aetheria-cli -- --project games/crypt_roguelike --json ui validate --locale i18n/en.toml
cargo +stable run --offline -p aetheria-cli -- --project games/crypt_roguelike --json ui validate --locale i18n/zh-CN.toml

# Integration test verifying spec compilation, audio, UI, and blueprint parity
cargo +stable test --offline -p aetheria-blueprint --test external_project_tests
```

## Notes

- `aetheria-blueprint` remains a backward-compatible facade/template delegating reusable gameplay primitives (`slide_velocity_against_walls`, `apply_damage_bp`, `roll_loot`) to `aetheria-gameplay`.
- All 11 canonical 10,000-tick benchmark BLAKE3 hashes in `scripts/canonical_determinism_hashes.json` are preserved byte-for-byte.
