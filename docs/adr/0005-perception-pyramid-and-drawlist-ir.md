# ADR-0005: Three-Tier Perception Pyramid & Shared `DrawList` IR

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Raw 1080p screenshots consume thousands of LLM tokens while obscuring exact entity IDs, velocities, hitbox intersections, and frame-to-frame deltas. Conversely, pure JSON hides spatial composition and visual readability. Maintaining separate overlay logic for CPU (`tiny-skia`) and GPU (`wgpu`) renderers would cause debug-view drift.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [Blueprint Specification](../specs/blueprint-roguelike.md)

---

## 1. Decision: Three-Tier Perception Pyramid Over One `DrawList` IR

All visual and semantic inspection flows downward from immutable `WorldSnapshot`s and event streams through `aetheria-perception`:

1. **Tier 0 — Semantic Digest (default, ~200–800 tokens)**
2. **Tier 1 — CPU Annotated Raster & Contact Sheets (`tiny-skia` + embedded deterministic font, zero GPU)**
3. **Tier 2 — GPU Full Visual Renderer (`wgpu`, native + WebGPU/WebGL2 + Lavapipe/WARP CI)**

Both Tier 1 and Tier 2 consume the **exact same `DrawList` IR** produced from an immutable `WorldSnapshot`. Neither renderer may ever mutate simulation state.

---

## 2. Coordinate System Contract

To eliminate Y-flip bugs between ASCII tilemaps, physics, CPU rasterization, and browser canvases:

- **Single world coordinate convention:** **Y-down, right-handed screen-aligned 2D space**
  - Origin `(0.0, 0.0)` is the **top-left corner** of the level.
  - `+X` points **East** (right).
  - `+Y` points **South** (down).
  - Tile scale: `1 tile = 16.0 world units` (`tile_size = 16` default, configurable per level).
  - Angle `0` points along `+X`; positive rotation is **clockwise** on screen.
- ASCII tilemap row `r`, column `c` maps directly to world AABB `[c * tile_size, (c + 1) * tile_size] × [r * tile_size, (r + 1) * tile_size]` with zero axis inversion.

---

## 3. Tier 0 — Semantic Digest Specification

`perceive.digest` emits compact, deterministically ordered JSON targeting **200–800 tokens** by default.

### Priority-Ranked Spatial Culling
When entity count exceeds the token budget, entities are ranked strictly by deterministic priority tuple:
1. Active player entity (`player_id` order)
2. Entities referenced by active `InvariantViolation`s this tick
3. Colliding/overlapping entities & active projectiles within `focus_radius` (default `12 * tile_size`)
4. Active enemies & interactive objects (keys, doors, chests, exits) sorted by `(distance_sq_quantized, EntityId)`
5. Static walls/floor omitted individually unless overlapping or explicitly requested (`include_static = true`)

### Digest Modes
- **`full`:** Snapshot view for the requested tick (`player`, `nearby_entities`, `events_this_tick`, `violations`, `diff_summary`).
- **`delta`:** Compact incremental update relative to `since_tick` (only changed fields, new events, new violations).
- **Explicit truncation metadata:** Whenever entities or events are culled to fit `max_tokens`, the digest includes `omitted_entities` and `omitted_events` counts so agents never mistake truncation for absence.
- **Explicit unit suffixes:** Fields match canonical spec units (`hp_bp`, `max_hp_bp`, `damage_bp`, `cooldown_ticks`).

---

## 4. Shared `DrawList` IR

`aetheria-perception` lowers a `WorldSnapshot` + `LayerMask` into a sorted, backend-agnostic `DrawList`:

```rust
pub struct DrawList {
    pub viewport: RectF32,          // world-space bounds (Y-down)
    pub background: Rgba8,
    pub commands: Vec<DrawCmd>,     // sorted by (layer, z_order, entity_id, seq)
    pub legend: Vec<LegendEntry>,   // color/glyph -> semantic meaning mapping
}
```

Toggleable semantic layers (`LayerMask` bitflags):
- `TILES` — floor, walls, hazards, doors
- `SPRITES` — flat color silhouettes (Tier 1) or textured sprites (Tier 2)
- `HITBOXES` — active attack/projectile shapes (crimson)
- `HURTBOXES` — vulnerable body shapes (cyan)
- `VELOCITIES` — scaled velocity/knockback vectors
- `NAVGRID` — walkable vs blocked tiles & solver reachability tint
- `IDS` — compact `e1`, `e14` entity ID labels
- `VIOLATIONS` — highlighted pulsing/double rings around entities failing invariants

---

## 5. Tier 1 — CPU Rasterizer (`tiny-skia`), Font Policy & Golden Diffs

### Deterministic Text Rendering (Font Bundling)
`tiny-skia` is a pure 2D path/pixmap rasterizer with **no built-in text layout or font engine**. To guarantee deterministic entity ID tags (`e1`), tick headers (`t=413`), and violation badges across macOS, Linux, and headless Docker:

- **Never** query host OS font paths (`/System/Library/Fonts`, `fontconfig`).
- Bundle either a crisp embedded **5×7 / 6×8 bitmap pixel font atlas** (preferred for tiny labels & ultra-fast rendering) or `fontdue` with an **OFL-licensed monospace font embedded via `include_bytes!`**.
- Glyph positioning uses integer pixel coordinates for deterministic, crisp cross-OS PNG output.

### Contact Sheets
- Stitches `4–12` keyframes (e.g., evenly sampled or centered around an invariant violation tick `t-2..t+2`) into one PNG grid.
- Always emits a structured **sidecar legend JSON** describing each panel's `tick`, `state_hash`, `violations`, and overlay colors so multimodal agents can correlate pixels with exact entity IDs.

### Golden Visual Diffing
When comparing a rendered PNG against a committed baseline:
1. Per-pixel channel delta check: pixel differs if `max(|ΔR|, |ΔG|, |ΔB|, |ΔA|) > channel_tolerance` (default `2` for Tier-1 exactness, configurable for Tier-2 GPU drivers).
2. Output metrics: `diff_pixel_count`, `diff_pct`, `changed_bbox: [x, y, w, h]`, and optional diff heatmap PNG highlighting changed pixels in magenta over dimmed baseline.
3. CI fails when `diff_pct > max_diff_pct` (default `0.0%` for Tier 1 CPU frames; small driver tolerance such as `0.5%` for Tier 2 Lavapipe/WARP).

---

## 6. Tier 2 — `wgpu` Renderer & Presentation Boundary

- `aetheria-render` consumes immutable pairs of `(prev_snapshot, curr_snapshot)` plus a purely visual interpolation factor `alpha ∈ [0.0, 1.0]` and deterministic `PresentationCue` events (audio SFX IDs, screen shake amplitude, cosmetic particles).
- **Zero write-back:** Interpolation, camera smoothing, particle lifetimes, audio playback, and animation phase blending **never** enter simulation state or affect `BLAKE3` hashes.
- **CI GPU parity:** When Tier-2 headless rendering checks are requested, Linux CI uses Mesa **Lavapipe** (Vulkan software rasterizer) and Windows CI uses **WARP** (DX12 software rasterizer).
- **Browser target:** Compiles to `wasm32-unknown-unknown` targeting WebGPU with WebGL2 fallback for the Director Console and playable slices.

---

## 7. Consequences, Risks & Mitigations

### Positive Consequences
- Agents spend ~200–800 tokens on Tier-0 digests for 90% of iterations and inspect Tier-1 contact sheets only when spatial judgment matters.
- Headless Docker/CI runs full visual annotation and golden diffs in `< 150 ms` without GPU hardware.
- Single `DrawList` IR eliminates drift between debug overlays seen by agents (Tier 1) and humans (Tier 2).

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Contact sheets become illegible on dense rooms | Support configurable `focus_entity` / `viewport` crop, layer masks, and non-overlapping label placement fallback. |
| Subtle font rasterization differences across OS builds | Prefer integer-aligned bitmap glyph atlas for Tier-1 overlays; keep `channel_tolerance` configurable. |
| Agents over-fetch Tier-1 PNGs unnecessarily | Default MCP/CLI perception calls to Tier-0 `perceive.digest`; document escalation workflow in tool descriptions. |

---

## 8. Verification Criteria

1. `perceive.digest` on the 200-entity blueprint scenario produces valid JSON within `200–800` tokens (default settings) and reports accurate `omitted_entities` when capped.
2. `perceive.frame` renders an 8-frame annotated contact sheet with entity IDs and tick headers in `< 150 ms` on a single CPU core with zero GPU devices.
3. Same snapshot rendered twice on macOS ARM64 and Linux x86_64 produces `diff_pct == 0.0%` against the committed golden PNG.
4. `aetheria-render` has no mutable handle or dependency allowing it to mutate `aetheria-ecs::World`.
