# Specification: Horizons 4–7 Execution Plan, New Formats & Swarm Worktree Contracts

- **Status:** Proposed (Normative Draft v0.2)
- **Date:** 2026-12-22
- **Applies To:** Horizons 4–7 (`M5.1`–`M8.3`) — Git-native tracking (no external issue tracker)
- **Related:** [RFC-0002](../rfc/0002-production-runtime-multi-genre-and-rollback.md) · [ADR-0009](../adr/0009-live-player-runtime-2d-art-audio-and-ui.md) · [ADR-0010](../adr/0010-engine-game-decoupling-and-cross-target-scripting.md) · [ADR-0011](../adr/0011-agentic-benchmarks-asset-pipeline-and-game-feel.md) · [ADR-0012](../adr/0012-deterministic-rollback-netcode-and-release-engineering.md) · [File Formats](file-formats.md) · [Protocol & CLI](protocol-and-cli.md) · [CI & Quality Gates](ci-and-quality-gates.md)

---

## 1. New Workspace Crates & Dependency Boundaries

Continuing from the 13-crate H1–H3 baseline, Horizons 4–7 introduce **5 focused crates** plus external sample game projects under `games/`:

| Crate | Horizon | Responsibility | Allowed Internal Deps | Forbidden Dependencies |
| :--- | :--- | :--- | :--- | :--- |
| `aetheria-audio` | H4 (`M5.2`) | `AudioBackend` trait, `NullAudioBackend` (default), feature-gated `KiraBackend` (`kira-audio`), `tables/audio.toml` playback planner | `aetheria-spec`, `aetheria-sim` (read-only cues), `aetheria-math` | `aetheria-ecs` mutation, `wgpu`, `winit`, `tokio`, sockets |
| `aetheria-ui` | H4 (`M5.2`) | Declarative `ui/*.toml` layout solver, focus/gamepad navigation graph, i18n lookup, `UiDrawCmd` emitter, occlusion checks | `aetheria-spec`, `aetheria-perception`, `aetheria-math` | `aetheria-sim` mutation, `wgpu`, `winit`, `kira`, sockets |
| `aetheria-player` | H4 (`M5.3`) | Thin native desktop (`winit` + `wgpu::Surface` + `kira`) and release web player shell, fixed-step `FrameClock`, `*.save.json` store | `aetheria-sim`, `aetheria-render`, `aetheria-audio`, `aetheria-ui`, `aetheria-net` (H7), `aetheria-spec` | Director Console debug chrome in release profile |
| `aetheria-gameplay` | H5 (`M6.1`) | Opt-in reusable 2D modules (`kinematics_topdown`, `kinematics_platformer`, `combat_core`, `status_effects`, `inventory_economy`, `spatial_ai`, `world_flow`) | `aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim` | `wgpu`, `winit`, `kira`, `tiny-skia`, `aetheria-ui`, `aetheria-net`, `tokio` |
| `aetheria-net` | H7 (`M8.1`) | `RollbackSession<B>`, `NetTransport` (`SimFaultTransport`, feature-gated `UdpTransport`, browser WebRTC bridge), `ChecksumFrame`, `.netrepro.json` | `aetheria-math`, `aetheria-ecs`, `aetheria-sim` | `wgpu`, `winit`, `kira`, `aetheria-ui` |

All new crates inherit `[workspace.lints.rust] unsafe_code = "deny"` and strict `clippy` determinism bans (`clippy.toml`).

---

## 2. New File-Format Schemas (Text-Native & Diffable)

All formats are validated with `schemars` 1.0 JSON Schema 2020-12 and `#[serde(deny_unknown_fields)]`.

### 2.1 `tables/audio.toml` (`aetheria-audio` / `aetheria-spec`)

```toml
[buses]
master_gain = 1.0
bgm_gain = 0.7
sfx_gain = 0.9
ui_gain = 0.8

[cue.sfx_pulse_fire]
asset = "audio_pulse_fire"     # references assets/manifest.toml id
bus = "sfx"
gain = 0.85
pitch_jitter = 0.06            # +/- 6% presentation-only randomization
min_interval_ms = 35           # debounce rapid retriggers
max_voices = 4
spatial_falloff_radius = 240.0 # world units (0 = non-spatial)

[bgm.crypt_theme]
asset = "audio_bgm_crypt"
bus = "bgm"
gain = 0.65
looping = true
crossfade_ms = 600
```

### 2.2 `assets/sprites/*.toml` (`aetheria-spec` / `aetheria-render`)

```toml
[sprite]
id = "hero_knight"
texture = "tex_hero_albedo"        # assets/manifest.toml id
normal_map = "tex_hero_normal"     # optional 2D tangent-space normal map
emissive_map = "tex_hero_emissive" # optional HDR emissive mask
cell_w = 16
cell_h = 16
pivot_x = 8.0
pivot_y = 14.0

[clips.idle]
frames = [0, 1, 2, 3]
fps = 6.0
looping = true

[clips.run]
frames = [8, 9, 10, 11, 12, 13]
fps = 12.0
looping = true

[clips.dash]
frames = [16, 17]
fps = 18.0
looping = false
```

### 2.3 `ui/*.toml` (`aetheria-ui`)

```toml
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 12
blocks_gameplay_input = false

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [12, 12]
size = [160, 16]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"

[[widget]]
id = "pause_hint"
kind = "label"
anchor = "top_right"
offset = [-12, 12]
text_key = "hud.pause_hint"
font_size_px = 12
```

### 2.4 `input.toml` (`aetheria-sim` ActionMap + `aetheria-player`)

```toml
version = 2

[actions]
primary   = { bit = 0, keys = ["J", "MouseLeft"],  gamepad = ["South", "RightTrigger"] }
secondary = { bit = 1, keys = ["K", "MouseRight"], gamepad = ["West", "LeftTrigger"] }
dash      = { bit = 2, keys = ["Space", "Shift"],  gamepad = ["East", "LeftShoulder"] }
jump      = { bit = 3, keys = ["Space", "W"],      gamepad = ["South"] }
interact  = { bit = 4, keys = ["E"],               gamepad = ["North"] }
use_item  = { bit = 5, keys = ["Q"],               gamepad = ["RightShoulder"] }
pause     = { bit = 31, keys = ["Escape"],         gamepad = ["Start"] }
```

### 2.5 `*.save.json` (Meta Persistence — Excluded from Sim `BLAKE3`)

```json
{
  "schema_version": 1,
  "game_id": "crypt_roguelike",
  "unlocked_ids": ["weapon_pulse_carbine"],
  "completed_levels": ["floor_01_hub"],
  "best_clear_ticks": { "floor_01_hub": 4120 },
  "settings": {
    "master_gain": 0.9,
    "bgm_gain": 0.6,
    "sfx_gain": 0.95,
    "locale": "en",
    "bindings_override": {}
  }
}
```

### 2.6 `*.netrepro.json` (`aetheria-net` / `aetheria-verify`)

```json
{
  "format_version": 1,
  "seed": 424242,
  "spec_hash": "0000000000000000000000000000000000000000000000000000000000000000",
  "num_players": 2,
  "rollback_config": {
    "max_rollback_ticks": 8,
    "input_delay_ticks": 2,
    "sync_check_interval_ticks": 30
  },
  "fault_profile": {
    "rtt_ms": 150,
    "jitter_ms": 30,
    "drop_pct": 5.0,
    "reorder_pct": 2.0,
    "duplicate_pct": 1.0
  },
  "mismatch_tick": 180,
  "inputs": [],
  "local_hash": "...",
  "remote_hash": "..."
}
```

---

## 3. Protocol & CLI Extensions (`aetheria-protocol` / `aetheria-cli`)

All new commands follow the single-source-of-truth contract in [Protocol & CLI Spec](protocol-and-cli.md):

| Command | Horizon | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `audio.inspect` | H4 | `read` | No | Validate `tables/audio.toml`, asset refs, buses, voice caps, and playback dry-run log | `ok`, `buses`, `cues[]`, `diagnostics[]` |
| `ui.validate` | H4 | `read` | No | Validate `ui/*.toml` layout bounds, i18n keys, focus graph, and gameplay safe-zone occlusion | `ok`, `screens[]`, `center_occlusion_pct`, `diagnostics[]` |
| `asset.ingest` | H6 | `mutate` | Yes | Deterministic PNG/WAV ingestion: alpha-trim, slice, palette quantize, Sobel normal map, auto-colliders, manifest update | `processed[]`, `diagnostics[]`, `manifest_hash` |
| `bench.agent` | H6 | `verify` | No | Run/list the 12-task E2E agent iteration benchmark against isolated grading oracles | `tasks[]`, `pass_rate`, `median_wall_ms`, `median_tokens` |
| `verify.feel` | H6 | `verify` | No | Compute quantitative game-feel, pacing, stuck-time, and WCAG contrast telemetry | `FeelReport` |
| `net.session` | H7 | `mutate` | Yes | Start, step, inspect, or tear down a multi-peer rollback session (local fault mesh or UDP) | `session_id`, `tick`, `rollback_stats`, `events[]` |
| `verify.net_fuzz` | H7 | `verify` | No | Run multi-peer `SimFaultTransport` fuzzing + `ddmin` minimization into `.netrepro.json` | `passed`, `peer_ticks`, `desyncs[]`, `repro_paths[]` |
| `build.package` | H7 | `export` | Yes | Build clean release bundle (`web`/`macos`/`linux`/`windows`) with WASM size budget check | `output_dir`, `release_manifest`, `runtime_gzip_bytes` |
| `profile.capture` | H7 | `verify` | No | Capture opt-in tick/render/audio/rollback spans to Perfetto/speedscope `*.trace.json` | `trace_path`, `phase_percentiles` |

---

## 4. Wave-by-Wave Multi-Agent Swarm Execution Plan

Within every **Wave**, all workers own **strictly disjoint crates and paths** so they can run concurrently in `share` workspaces (authors) or `inherit` (verifiers/integrators). A wave merges and passes its gate command before the next wave starts.

### Horizon 4 — Live Player Runtime & 2D Production Pipeline (`M5.1`–`M5.4`)

| Wave | Milestone | Worker Name | Workspace | Owned Crates / Paths | Deliverables |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **H4-W1** | `M5.1` | `h4-spec-input` | `share` | `crates/aetheria-spec/`, `crates/aetheria-sim/src/input.rs` | `tables/audio.toml`, `assets/sprites/*.toml`, `ui/*.toml`, `input.toml` parsers & schemas; 4-bit/8-bit auto-tiler; `InputFrame` v2 + lossless v1→v2 replay adapter |
| **H4-W1** | `M5.2` | `h4-audio-crate` | `share` | `crates/aetheria-audio/` (new) | `AudioBackend` trait, `NullAudioBackend`, feature-gated `KiraBackend` (`kira-audio`), debounce/polyphony/spatial planner |
| **H4-W1** | `M5.2` | `h4-ui-crate` | `share` | `crates/aetheria-ui/` (new) | Declarative `ui/*.toml` layout solver, focus graph, i18n lookup, `UiDrawCmd`, safe-zone occlusion validator |
| **H4-W2** | `M5.1` | `h4-render-2d` | `share` | `crates/aetheria-render/` | Optional `Normal2D` MRT G-buffer + normal-mapped `lighting_2d.wgsl`, external PNG/WebP atlas loader, sprite anim evaluator, `MsdfGlyph`, GPU particle pass, `SurfacePresenter` (`surface-presenter` feature) |
| **H4-W2** | `M5.2` | `h4-proto-wire` | `share` | `crates/aetheria-protocol/`, `crates/aetheria-cli/` | Wire `audio.inspect` & `ui.validate` commands across CLI/JSON-RPC/MCP |
| **H4-W3** | `M5.3` | `h4-player-shell` | `share` | `crates/aetheria-player/` (new), `Cargo.toml` | Native `winit` + `wgpu::Surface` + `kira` player shell, `FrameClock` accumulator, gamepad input adapter, `*.save.json` persistence |
| **H4-W3** | `M5.3` | `h4-viewer-webgpu` | `share` | `viewer/`, `crates/aetheria-wasm/` | Live WebGPU Canvas presentation with `WebGPU → WebGL2 → Tier-1` fallback, `WebAudioBackend`, MSDF/sprite HUD rendering |
| **H4-W4** | `M5.4` | `h4-verifier` | `inherit` | Verification only | Run full workspace tests, `wasm32` checks, `verify_wasm_determinism.mjs`, `viewer` build, `ui.validate` / `audio.inspect`, and `*.save.json` isolation test |

**H4 Gate Commands:**
- `cargo test --offline --workspace`
- `cargo clippy --offline --workspace --all-targets -- -D warnings`
- `cargo check --offline --target wasm32-unknown-unknown -p aetheria-render -p aetheria-audio -p aetheria-ui -p aetheria-wasm`
- `node scripts/verify_wasm_determinism.mjs`
- `cd viewer && npm run build && npm test` (or `bun`)

---

### Horizon 5 — Engine/Game Decoupling, Cross-Target Scripting & Multi-Genre Proof (`M6.1`–`M6.3`)

| Wave | Milestone | Worker Name | Workspace | Owned Crates / Paths | Deliverables |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **H5-W1** | `M6.1` | `h5-gameplay-lib` | `share` | `crates/aetheria-gameplay/` (new), `Cargo.toml` | Reusable opt-in modules: `kinematics_topdown`, `kinematics_platformer` (coyote time, jump buffer, one-way/moving platforms), `combat_core`, `status_effects`, `inventory_economy`, `spatial_ai`, `world_flow` |
| **H5-W1** | `M6.2` | `h5-wit-v02` | `share` | `crates/aetheria-script/` | `aetheria:sim@0.2.0` WIT contract, `ScriptHostApi` validation/queue layer, `StaticGuestPlugin` trait, capability scopes, `@0.1.0` shim |
| **H5-W2** | `M6.1` | `h5-roguelike-ext` | `share` | `crates/aetheria-blueprint/`, `games/crypt_roguelike/` (new) | Slim `aetheria-blueprint` to compat facade over `aetheria-gameplay`; externalize roguelike project under `games/crypt_roguelike/` |
| **H5-W2** | `M6.2` | `h5-web-script-bridge` | `share` | `crates/aetheria-wasm/`, `viewer/src/engine/` | Browser `WebAssembly.Instance` host bridge matching `ScriptHostApi` with float canonicalization & step caps; cross-runtime parity tests |
| **H5-W2** | `M6.3` | `h5-reach-platformer` | `share` | `crates/aetheria-verify/src/reachability.rs` | Optional platformer jump-arc connectivity edges in BFS/A* reachability solver |
| **H5-W3** | `M6.3` | `h5-platformer-game` | `share` | `games/skybound_platformer/` (new) | Complete 2D precision platformer authored purely via specs + `aetheria-gameplay` + `@0.2.0` script (zero core engine edits!) |
| **H5-W3** | `M6.3` | `h5-verifier` | `inherit` | Verification only | Verify zero core-crate diffs for `skybound_platformer`, 3-runtime script parity over 10,000 ticks, and canonical benchmark hash parity |

**H5 Gate Commands:**
- `cargo test --offline --workspace`
- `cargo test --offline -p aetheria-script --features wasmtime-host`
- `node scripts/verify_wasm_determinism.mjs` (extended with `Wasmtime` vs JS Bridge vs `StaticGuestPlugin` parity)
- `aetheria spec validate --project games/skybound_platformer` & `aetheria verify reachability --project games/skybound_platformer`

---

### Horizon 6 — E2E Agentic Benchmarks, AI Asset Pipeline & Game-Feel QA (`M7.1`–`M7.3`)

| Wave | Milestone | Worker Name | Workspace | Owned Crates / Paths | Deliverables |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **H6-W1** | `M7.2` | `h6-asset-ingest` | `share` | `crates/aetheria-spec/src/ingest.rs`, `crates/aetheria-spec/src/assets.rs` | Deterministic alpha-trim, grid slicing, `libm` CIE76 palette quantization, Sobel 2D normal-map synthesis, auto-colliders, WAV loudness normalization, atomic manifest updater |
| **H6-W1** | `M7.3` | `h6-feel-telemetry` | `share` | `crates/aetheria-verify/src/feel.rs` | `FeelReport` calculator: input-to-cue latency, TTK percentiles, hitstop/shake density, coverage %, stuck-time ratio, pacing curve, WCAG contrast score |
| **H6-W1** | `M7.1` | `h6-agent-bench` | `share` | `benchmarks/agent_tasks/` (new), `crates/aetheria-verify/src/agent_bench.rs` | 12 deterministic tasks (4 categories), isolated worktree oracle runner, token/time metrics collector, `baseline.json` |
| **H6-W2** | `M7.1–M7.3` | `h6-proto-cli` | `share` | `crates/aetheria-protocol/`, `crates/aetheria-cli/` | Expose `asset.ingest`, `bench.agent`, `verify.feel` across CLI/JSON-RPC/MCP |
| **H6-W2** | `M7.3` | `h6-viewer-feel` | `share` | `viewer/src/components/ABCompareView.tsx` | Display `FeelReport` deltas & pacing curve alongside existing A/B variant metrics |
| **H6-W3** | `M7.1–M7.3` | `h6-verifier` | `inherit` | Verification only | Verify 12/12 reference task oracles pass, `asset.ingest` byte-identical idempotence, and deterministic `FeelReport` on both games |

**H6 Gate Commands:**
- `cargo test --offline -p aetheria-spec -p aetheria-verify -p aetheria-protocol -p aetheria-cli`
- `aetheria bench agent --list` & reference oracle self-check (12/12 pass)
- Double-run `aetheria asset ingest` fixture test asserting identical `BLAKE3` hashes

---

### Horizon 7 — Deterministic Rollback Multiplayer & Commercial Release Engineering (`M8.1`–`M8.3`)

| Wave | Milestone | Worker Name | Workspace | Owned Crates / Paths | Deliverables |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **H7-W1** | `M8.1` | `h7-net-core` | `share` | `crates/aetheria-net/` (new), `Cargo.toml` | `RollbackSession<B>`, `RollbackConfig`, cue deduplication, `ChecksumFrame` / `DesyncDetected`, `SimFaultTransport`, feature-gated `UdpTransport`, `.netrepro.json` |
| **H7-W1** | `M8.3` | `h7-profiler` | `share` | `crates/aetheria-sim/src/profiler.rs`, `crates/aetheria-render/src/profile.rs` | Zero-overhead opt-in span collector exporting Perfetto/speedscope `*.trace.json` + percentile summary |
| **H7-W2** | `M8.1` | `h7-net-fuzz` | `share` | `crates/aetheria-verify/src/net_fuzz.rs` | Multi-peer `SimFaultTransport` fuzzer (`lan_clean`, `broadband_jitter`, `mobile_poor`) + `ddmin` minimizer emitting `.netrepro.json` |
| **H7-W2** | `M8.2` | `h7-webrtc-bridge` | `share` | `crates/aetheria-wasm/`, `viewer/src/engine/webrtcTransport.ts` | Thin browser `RTCDataChannel` transport adapter + JSON signaling helper |
| **H7-W2** | `M8.3` | `h7-build-cli` | `share` | `crates/aetheria-protocol/`, `crates/aetheria-cli/` | Expose `net.session`, `verify.net_fuzz`, `build.package` (`<= 2.5 MiB` gzipped WASM gate), and `profile.capture` |
| **H7-W3** | `M8.1–M8.3` | `h7-verifier` | `inherit` | Verification only | 50k peer-tick rollback fuzz gate, intentional 1-bit desync detection + `.netrepro.json` repro, release web bundle size gate (`<= 2.5 MiB` gzip), `*.trace.json` validation |

**H7 Gate Commands:**
- `cargo test --offline -p aetheria-net -p aetheria-verify -p aetheria-cli`
- `cargo test --offline -p aetheria-net --features udp-transport`
- `aetheria verify net_fuzz --profile mobile_poor --ticks 50000`
- `aetheria build --project games/crypt_roguelike --target web --profile release --out dist/web` (assert runtime WASM `<= 2.5 MiB` gzipped)

---

## 5. Multi-Agent Hygiene & Merge Policy

1. **Disjoint ownership per wave:** No two concurrent workers may edit the same crate or file. `Cargo.toml` / `Cargo.lock` edits are assigned to exactly one worker per wave.
2. **Determinism gate on every merge:** Any wave touching `aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-sim`, `aetheria-script`, `aetheria-gameplay`, or `aetheria-blueprint` must keep `scripts/canonical_determinism_hashes.json` green across native + `wasm32`.
3. **Commit discipline:** Keep each horizon's commits small, reviewable, and gated by `cargo clippy --offline --workspace --all-targets -- -D warnings`.
