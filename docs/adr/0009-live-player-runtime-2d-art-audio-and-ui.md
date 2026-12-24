# ADR-0009: Live Player Runtime, 2D Art/Normal-Map Pipeline, Audio, Declarative UI & Meta Saves

- **Status:** Accepted & Implemented
- **Date:** 2026-12-22
- **Horizon:** Horizon 4 (`M5.1`–`M5.4`)
- **Context:** Horizons 1–3 delivered a deterministic simulation core and a headless `wgpu 31.0.1` 6-pass render graph ([ADR-0008](0008-wgpu-render-graph-and-2d-lighting.md)). However, players currently see `tiny-skia` CPU pixels in `viewer/`, `SpriteAtlas` contains only a 5×7 ASCII bitmap font, audio is a 4-oscillator JS placeholder, there is no in-game HUD/menu framework, `InputFrame` buttons are hardcoded for roguelike actions, and there is no desktop player shell or progression save file.
- **Related:** [RFC-0002](../rfc/0002-production-runtime-multi-genre-and-rollback.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [ADR-0005](0005-perception-pyramid-and-drawlist-ir.md) · [ADR-0008](0008-wgpu-render-graph-and-2d-lighting.md) · [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md)

---

## 1. Decision: Complete the Minimal Modern 2D Player Stack (Strictly Downstream of Sim)

Horizon 4 adds live presentation, real 2D assets, audio, declarative UI, generalized input, and meta saves **without** touching simulation determinism or pulling heavy GPU/audio crates into default `wasm32` or headless CI builds.

---

## 2. Live Surface Presentation (`aetheria-render` + `aetheria-player`)

### 2.1 `SurfacePresenter` & Graceful Fallback Chain

Extend `aetheria-render` (still behind `wgpu-backend`, plus an optional `surface-presenter` feature so headless CI avoids windowing deps) with `SurfacePresenter`:

- **Native desktop (`aetheria-player`):** Creates a `wgpu::Surface` attached to a `winit` window (Metal / Vulkan / DX12) and drives a decoupled fixed-timestep accumulator (`60 Hz` sim ticks, variable render refresh `60/120+ fps`) using the existing `interpolate.rs` snapshot interpolator (`alpha ∈ [0.0, 1.0]`).
- **Browser WebGPU (`viewer/` & web player builds):** Presents the exact same `wgpu` 6/7-pass DAG onto an HTML `<canvas>` via WebGPU, with automatic runtime fallback order:
  1. `WebGPU` (`wgpu` live surface)
  2. `WebGL2` (`wgpu` GL backend, reduced pass preset if compute/MRT unavailable)
  3. `Tier-1 CPU` (`tiny-skia` RGBA blit via `aetheria-wasm`)
- **Read-only guarantee:** `SurfacePresenter` consumes only immutable `RenderScene`, `PresentationState`, and interpolated snapshot pairs.

### 2.2 Render Loop Contract

```rust
pub struct FrameClock {
    pub accumulator_ns: u64,
    pub max_catchup_ticks: u32, // prevents spiral of death (default: 4)
}

impl FrameClock {
    /// Returns `(ticks_to_step, interpolation_alpha)` for the current frame.
    pub fn advance(&mut self, frame_dt_ns: u64) -> (u32, f32);
}
```

`frame_dt_ns` lives **strictly** inside `aetheria-player` / browser shell and never enters `aetheria-sim`.

---

## 3. 2D Art, Material & VFX Pipeline

### 3.1 Optional MRT G-Buffer Extension (6-Pass → 7-Pass/MRT DAG)

Extend ADR-0008's `scene_hdr_pass` with an **optional** `Normal2D (Rgba8Unorm)` attachment so `lighting_2d.wgsl` performs per-pixel tangent-space 2D normal-mapped diffuse/specular shading alongside analytical 2D box-SDF soft shadows:

```mermaid
flowchart LR
    SCENE["1. scene_hdr_pass\n(MRT: HdrAlbedo + Normal2D + EmissiveMask)"] --> ALBEDO["HdrAlbedo\n(Rgba16Float)"]
    SCENE --> NORM["Normal2D\n(Rgba8Unorm, optional)"]
    SCENE --> EMIS["EmissiveMask\n(Rgba16Float)"]
    ALBEDO --> LIGHT["2. lighting_2d_pass\n(Normal2D + SDF Soft Shadows)"]
    NORM --> LIGHT
    EMIS --> LIGHT
    LIGHT --> LIT["HdrLit"]
    LIT --> BLOOM["3–4. Dual-Kawase Bloom"]
    LIT --> POST["5. post_tonemap_pass (AgX/ACES)"]
    BLOOM --> POST
    POST --> LDR["LdrDisplay"]
    LDR --> PART["6. particle_pass\n(GPU Particles from PresentationCue)"]
    PART --> UI["7. ui_and_overlay_pass\n(MSDF UI + Post-Tonemap Debug)"]
```

- When normal maps are disabled or absent, `Normal2D` binds a `1×1` flat neutral texture `(0.5, 0.5, 1.0, 1.0)` — zero visual regression for SDF-only scenes.
- `PostFxConfig::crisp_debug()` continues to cull lighting, bloom, and particles down to the **3-pass** deterministic debug graph.

### 3.2 Sprite Atlases, Animation Clips & Auto-Tiling

- **External PNG/WebP loader:** Loads content-addressed textures declared in `assets/manifest.toml` (verifying `BLAKE3` digest and memory/dimension budgets from `game.toml`).
- **Declarative sprites (`assets/sprites/*.toml`):** Defines sheet dimensions, cell size, anchor/pivot, optional linked `normal_map` and `emissive_map` asset IDs, and named animation clips (`frames`, `fps`, `looping`). Animation playback time is derived deterministically from `(state_enter_tick, current_tick)` or presentation phase — never mutating authoritative hitboxes unless explicitly referenced by spec.
- **4-bit / 8-bit Auto-tiling:** `aetheria-spec` resolves cardinal (16-tile) or cardinal+diagonal (47-tile blob) bitmasks deterministically during level compilation into static tile UV indices.

### 3.3 MSDF Vector Fonts & GPU Particles

- **MSDF font atlas:** Add `PrimitiveKind::MsdfGlyph` alongside existing `GlyphMask` (5×7 fallback stays for headless Tier-1 parity). Supports Unicode/CJK glyph subsets packed into deterministic atlas pages declared in `assets/manifest.toml`, rendered razor-sharp at arbitrary camera zoom and UI scaling.
- **GPU particle buffer:** Purely presentation-side ring buffer of particle emitters triggered by `PresentationCue::ParticleBurst` (seeded with a presentation-only PRNG decoupled from `RngStream`). Zero impact on `BLAKE3` state hashes.

---

## 4. Data-Driven Audio (`aetheria-audio`)

New crate `aetheria-audio` with zero dependency on `aetheria-sim` internals (consumes `PresentationCue` + `CueEvent` + camera listener position):

```rust
pub trait AudioBackend: Send {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError>;
    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError>;
    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError>;
    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32);
    fn update_listener(&mut self, x: f32, y: f32);
    fn stop_all(&mut self);
}
```

- **Backends:**
  - `NullAudioBackend` (default, zero deps, `wasm32`-clean, records triggered cue log for CI assertions).
  - `KiraBackend` (native feature `kira-audio`): WAV/OGG/FLAC decoding, mixer buses (`master`, `bgm`, `sfx`, `ui`), crossfade transitions, polyphony caps, and 2D spatial distance attenuation + stereo pan.
  - `WebAudioBackend` (TypeScript/WebAudio adapter inside `viewer/` and web player shell) decoding real audio assets from the bundle using the identical `tables/audio.toml` schema.
- **Declarative tuning:** `tables/audio.toml` defines buses, asset mappings, random pitch/gain jitter ranges, cooldown debounce (`min_interval_ms`), and voice caps.

---

## 5. Declarative UI & HUD (`aetheria-ui`)

New crate `aetheria-ui` enabling AI agents to author and verify menus and HUDs purely as diffable text:

- **Format:** `ui/*.toml` defining anchored screens (`hud`, `title`, `pause`, `settings`, `game_over`), containers (`row`, `column`, `stack`, `anchor`), primitives (`panel`, `label`, `bar`, `icon`, `button`, `slot_grid`), data bindings (read-only paths into `SemanticDigest` / UI signals), and localization keys (`i18n/en.toml`, `i18n/zh-CN.toml`).
- **Layout engine:** Deterministic integer/pixel layout solver producing backend-agnostic `UiDrawCmd` lists consumed by both:
  - Tier-2 `ui_and_overlay_pass` (MSDF text + 9-slice panels).
  - Tier-1 `tiny-skia` perception (allowing agents to catch clipped text, overflow, and center-viewport HUD occlusion via `ui.validate` and `perceive.frame`).
- **Navigation:** First-class keyboard & gamepad focus graph (`nav_up/down/left/right/confirm/cancel`), keeping mouse optional.

---

## 6. Generalized `InputFrame` v2 & Meta Progression Persistence

### 6.1 `InputFrame` v2 + `input.toml` ActionMap

Replace roguelike-hardcoded `u16` button constants with a generalized 32-bit action mask while preserving replay v1 compatibility:

```rust
#[repr(C)]
pub struct InputFrameV2 {
    pub player_id: u8,
    pub move_x: i8,       // quantized -1..=1
    pub move_y: i8,       // quantized -1..=1
    pub aim_x: i16,       // quantized -32767..=32767
    pub aim_y: i16,       // quantized -32767..=32767
    pub action_bits: u32, // mapped from input.toml ActionMap (up to 32 actions)
}
```

- `input.toml` maps abstract action names (`jump`, `dash`, `primary`, `interact`, `pause`, etc.) to bit positions (`0..32`) and default Keyboard / Mouse / Gamepad bindings (with runtime rebinding stored in user settings, not in `.replay.json`).
- `aetheria-sim` keeps a v1→v2 reader adapter so all existing `.replay.json` regression traces continue passing untouched.

### 6.2 Separate Meta Save Files (`*.save.json`)

- Player progression (unlocked items, settings, audio bus volumes, key rebinds, best clear times, level completion flags) lives in `*.save.json` managed exclusively by `aetheria-player` / browser `localStorage`+IndexedDB.
- Explicit invariant: **Meta saves never enter `aetheria-ecs` tick snapshots or `BLAKE3` simulation hashes** (except explicitly declared deterministic unlock flags injected cleanly at `world.load` before tick 0).

---

## 7. Consequences, Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Native audio/window crates break `wasm32` or headless Linux CI | `aetheria-audio` defaults to `NullAudioBackend`; `winit` lives in `aetheria-player`, not `aetheria-render` defaults; CI tests headless builds separately. |
| Normal maps bloat memory / break existing SDF scenes | Optional `Normal2D` attachment with `1×1` neutral fallback; budget-checked via `assets/manifest.toml` and `spec.guardrails`. |
| CJK MSDF atlas exceeds texture budgets | Bake only declared glyph subsets per project (`i18n/*.toml` character scan) into paged atlases validated against `max_texture_px`. |
| WebGPU unavailable on older browsers | Runtime fallback chain `WebGPU → WebGL2 → Tier-1 tiny-skia` reporting active backend badge. |
| `InputFrame` v2 breaks existing replays | Tagged replay version (`format_version: 2`) with lossless v1→v2 upcast on load. |
| UI layout overlaps gameplay focal area | `ui.validate` reports center-safe-zone coverage %, clipped strings, and out-of-bounds widgets deterministically. |

---

## 8. Verification Criteria

1. `cargo check --target wasm32-unknown-unknown -p aetheria-render -p aetheria-audio -p aetheria-ui` passes with default features (zero `wgpu`/`winit`/`kira`).
2. `aetheria-player` opens a live `winit` + `wgpu` window on macOS/Linux, renders the roguelike slice at `>= 60 fps` with normal-mapped lighting, Bloom, AgX, MSDF text, GPU particles, real SFX/BGM, declarative HUD, and gamepad support.
3. Browser `viewer/` renders live WebGPU (with verified WebGL2/Tier-1 fallback) without CPU PNG round-trips when WebGPU is available.
4. `ui.validate` and `audio.inspect` run deterministically in headless CI with zero GPU/audio hardware.
5. Modifying `*.save.json` or triggering particles/audio cues leaves 10,000-tick `BLAKE3` hashes byte-identical.
6. All legacy v1 `.replay.json` regression traces pass unchanged under the v1→v2 input adapter.
