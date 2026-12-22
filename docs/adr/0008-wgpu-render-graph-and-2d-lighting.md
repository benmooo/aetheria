# ADR-0008: Modern `wgpu` Tier-2 Render Graph, Analytical 2D SDF Lighting & PostFX

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Aetheria's Tier-0 semantic JSON digest and Tier-1 `tiny-skia` CPU rasterizer guarantee zero-GPU CI determinism ([ADR-0005](0005-perception-pyramid-and-drawlist-ir.md)). Tier-2 (`aetheria-render`) needs modern visual fidelity — dynamic 2D soft shadows, HDR Dual-Kawase bloom, AgX/ACES tonemapping, and crisp instanced debug overlays — **without** pulling heavy GPU dependencies into simulation/`wasm32` default builds, using any `unsafe` code, or breaking read-only separation from simulation state.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [ADR-0005](0005-perception-pyramid-and-drawlist-ir.md) · [CI & Quality Gates](../specs/ci-and-quality-gates.md)

---

## 1. Decision: Feature-Gated `wgpu 31.0.1` 6-Pass Render Graph DAG

`aetheria-render` keeps `default = []` completely free of GPU crates (`wasm32-unknown-unknown`-clean, backed by `SoftwareDrawListBackend`) and gates the native/WebGPU hardware pipeline behind `wgpu-backend = ["dep:wgpu", "dep:bytemuck", "dep:pollster"]` using:

- `wgpu = "31"` (`31.0.1`)
- `bytemuck = { version = "1", features = ["derive"] }` (`1.25.2`)
- `pollster = "0.4"` (`0.4.0`)
- `png = "0.17"` (`0.17.16`)
- **`unsafe_code = "deny"`** workspace-wide (all GPU structs derive `bytemuck::Pod + Zeroable`).

### 1.1 Canonical 6-Pass Render Graph DAG (`src/graph.rs`)

`RenderGraphBuilder` validates pass dependencies with **Kahn's topological sort** (rejecting cycles via `RenderError::GraphCycle`), performs **dead-pass culling** (omitting disabled lighting/bloom passes — e.g., `PostFxConfig::crisp_debug()` culls the graph from 6 passes down to 3), and computes **interval lifetime aliasing** (`TransientTextureSpec`) for the runtime GPU texture pool.

```mermaid
flowchart LR
    SCENE["1. scene_hdr_pass\n(sdf_primitives.wgsl)"] --> HDR["HdrScene\n(Rgba16Float)"]
    SCENE --> EMIS["EmissiveMask\n(Rgba16Float)"]
    HDR --> LIGHT["2. lighting_2d_pass\n(lighting_2d.wgsl)"]
    EMIS --> LIGHT
    LIGHT --> LIT["HdrLit\n(Rgba16Float)"]
    LIT --> BDOWN["3. bloom_downsample_pass\n(kawase_bloom.wgsl: 1/2, 1/4, 1/8)"]
    EMIS --> BDOWN
    BDOWN --> BUP["4. bloom_upsample_pass\n(kawase_bloom.wgsl: tent combine)"]
    LIT --> POST["5. post_tonemap_pass\n(post_agx.wgsl: AgX / ACES / Vignette)"]
    BUP --> POST
    POST --> LDR["LdrDisplay\n(Rgba8Unorm)"]
    LDR --> OVL["6. overlay_debug_pass\n(sdf_primitives.wgsl: post-tonemap)"]
    OVL --> OUT["Offscreen Readback\n(256-byte row aligned PNG)"]
```

| Pass | WGSL Shader | Inputs → Outputs | Purpose |
| :--- | :--- | :--- | :--- |
| `scene_hdr_pass` | `sdf_primitives.wgsl` | `scene_instances` → MRT `HdrScene` + `EmissiveMask` | Instanced world geometry & emissive sprites in linear HDR |
| `lighting_2d_pass` | `lighting_2d.wgsl` | `HdrScene`, `EmissiveMask`, `GpuLight2D[]`, `GpuOccluder2D[]` → `HdrLit` | Point/spot lighting + analytical 2D box-SDF soft-shadow raymarching + indirect bounce |
| `bloom_downsample_pass` | `kawase_bloom.wgsl` | `HdrLit`, `EmissiveMask` → mip chain `1/2`, `1/4`, `1/8` | Dual-Kawase prefilter & downsample |
| `bloom_upsample_pass` | `kawase_bloom.wgsl` | mip chain → bloom texture | Dual-Kawase tent upsample & additive combine |
| `post_tonemap_pass` | `post_agx.wgsl` | `HdrLit`, bloom → `LdrDisplay (Rgba8Unorm)` | AgX / ACES Filmic / Reinhard / Linear tonemap, vignette, shake-modulated CA, scanlines, deterministic grain |
| `overlay_debug_pass` | `sdf_primitives.wgsl` | `LdrDisplay`, `overlay_instances`, font atlas → `LdrDisplay` | Razor-sharp post-tonemap hitboxes, hurtboxes, velocities, navgrid, violation rings, and 5×7 entity IDs |

---

## 2. Unified Instanced Uber-SDF & GPU 5×7 Bitmap Font Atlas

- **`GpuPrimitiveInstance` (`src/batch.rs`, 112 bytes, 16-byte aligned):** Single instanced draw layout supporting 7 analytical SDF & atlas primitives (`PrimitiveKind::{Rect, RoundedRect, Circle, Line, Arrow, TexturedQuad, GlyphMask}`) with `dpdx`/`dpdy` uniform anti-aliasing inside `sdf_primitives.wgsl`.
- **`SpriteAtlas::build_font_atlas()` (`src/scene.rs`):** Deterministically packs printable ASCII `0x20..=0x7E` directly from `aetheria_perception::glyph_rows` into a `96×48` GPU texture atlas (`FONT_ATLAS_WIDTH = 96`, `FONT_ATLAS_HEIGHT = 48`), sampled with `textureSampleLevel`. Host OS font paths are **never** queried.
- **HDR vs. Post-Tonemap Split:** `RenderScene::from_draw_list(list, presentation, lighting_enabled)` separates `scene_instances` (world tiles, entities, light occluders, torch/projectile/pickup/violation lights) from `overlay_instances` (hitboxes, hurtboxes, velocities, navgrid, violation rings, entity ID labels) so tonemapping, bloom, and camera chromatic aberration **never** blur or wash out debug telemetry.

---

## 3. Analytical 2D SDF Lighting, Bloom & PostFX Presets

- **2D Lighting (`src/scene.rs` + `lighting_2d.wgsl`):** Evaluates `GpuLight2D` storage buffers (point lights, directional spot cones, attenuation falloff, shadow-casting flag) with analytical 2D box-SDF soft-shadow raymarching over `GpuOccluder2D` wall AABBs plus ambient fill and subtle indirect bounce.
- **Tonemapping & Presets (`src/postfx.rs` + `post_agx.wgsl`):** Supports `TonemapOperator::{AgX, AcesFilmic, Reinhard, Linear}`, `BloomConfig`, vignette, shake-modulated chromatic aberration (driven purely by downstream `PresentationState`), scanlines, and deterministic film grain.
  - `PostFxConfig::crisp_debug()` — linear tonemap, lighting & bloom culled (3-pass DAG) for high-clarity debugging.
  - `PostFxConfig::studio_default()` — balanced AgX tonemapping with lighting and subtle bloom.
  - `PostFxConfig::cinematic_dungeon()` — dramatic point/spot shadows, Dual-Kawase bloom, AgX, vignette, and shake-modulated CA (full 6-pass DAG).

---

## 4. 3D-Extensibility Seams & Read-Only Contract

- **`ProjectionMode::{Ortho2D, Perspective3D}` (`src/camera.rs`):** `Camera2D` produces Y-down pixel-exact NDC matching [ADR-0005 §2](0005-perception-pyramid-and-drawlist-ir.md) via a 48-byte, 16-byte-aligned `GpuCameraUniform`, preserving a clean seam for future 3D perspective cameras.
- **Backend Abstraction (`src/backend.rs` + `src/wgpu_backend.rs`):** `WgpuRenderBackend` and `SoftwareDrawListBackend` both implement the strictly read-only `RenderBackend` trait over immutable `DrawList`s. `Tier2Backend::new_with_fallback(cfg, postfx)` selects hardware `wgpu` when available and gracefully falls back to `SoftwareDrawListBackend` (reporting `backend_label()`) with zero simulation mutation paths.

---

## 5. Headless Offscreen CI Readback & Determinism Boundaries

- `WgpuRenderBackend::new_headless` initializes `wgpu::Instance::new_without_display_handle_from_env()` (honoring `WGPU_BACKEND=vulkan` for Mesa **Lavapipe** in Linux CI, **Metal** on Apple Silicon, and **WARP** on Windows CI), validates all 4 WGSL modules via `get_compilation_info()`, and copies the final `Rgba8Unorm` texture back with proper 256-byte `COPY_BYTES_PER_ROW_ALIGNMENT` padding before PNG encoding.
- **Zero simulation coupling:** All lighting, bloom, tonemapping, grain, camera shake, and interpolation operate strictly downstream of `aetheria-sim` snapshots and **never** enter `BLAKE3` gameplay state hashes.

---

## 6. Consequences, Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Heavy `wgpu` compile times on sim/`wasm32` builds | Strictly isolated behind `wgpu-backend` Cargo feature (`default = []` stays `wgpu`-free). |
| GPU driver antialiasing/FP variance across vendors | Simulation & Tier-1 golden diffs stay CPU-deterministic (`0.0%` tolerance); Tier-2 CI checks use Lavapipe with relaxed tolerance (`<= 0.5%`) and same-adapter readback `BLAKE3` parity. |
| Debug overlays washed out by bloom/AgX | Mandatory separation into post-tonemap `overlay_debug_pass`. |
| Unbounded dynamic buffer reallocations | Runtime texture aliasing pool + explicit dynamic instance buffer growth on viewport resize. |

---

## 7. Verification Criteria

1. `cargo check --target wasm32-unknown-unknown -p aetheria-render` passes with `default = []` (zero `wgpu` in graph).
2. `cargo clippy --offline -p aetheria-render --features wgpu-backend --all-targets -- -D warnings` passes with zero warnings and zero `unsafe`.
3. Pure unit tests validate `Camera2D` Y-down NDC, `RenderGraph` topological sort / cycle detection / dead-pass culling / transient aliasing, `RenderScene::from_draw_list` extraction, `GpuPrimitiveInstance` 16-byte layout, and 5×7 font atlas packing.
4. Real GPU test suite (`cargo test -p aetheria-render --features wgpu-backend`) compiles all 4 WGSL shaders, executes the 6-pass `cinematic_dungeon` DAG with byte-identical 2-frame readback `BLAKE3` hashes, confirms visual delta vs 3-pass `crisp_debug`, resizes `320×240` → `512×288`, and verifies `Tier2Backend::new_with_fallback`. Verified on **Apple M4 (Metal)** locally and **Mesa Lavapipe** in `.github/workflows/ci.yml` (`gpu-lavapipe-ci`).
