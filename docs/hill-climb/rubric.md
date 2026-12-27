# Aetheria Hill-Climbing Evaluation Rubric (100 Points)

> **Purpose:** Turn engine polishing into an objective, repeatable, multi-agent **hill-climbing loop** — focused on modern 2D engine craft and AI-native superpowers, independent of shipping playable games.

---

## Rubric v1 (100 Points — Completed at 100.00 / 100.00 in Spin 3)

Rubric v1 tracked the initial engine foundation, decomposition of all `> 800` LOC monoliths, unidirectional simulation dependency boundaries, and CI/docs parity. It reached **`100.00 / 100.00`** in **Spin 3** (`2026-12-26T13:50:32.932Z`) and remains runnable via `node scripts/hill_climb_audit.mjs --rubric 1`.

| Pillar | Weight | Focus | Scoring Mode |
| :--- | ---: | :--- | :--- |
| **1. Codebase Elegance & Project QA** | **20 pts** | File modularity (`<= 600` target, `<= 800` max, no `> 1,000` monoliths), no single-file monolith crates, unidirectional dep boundaries, clean workspace manifest | Automated (`scripts/hill_climb_audit.mjs --rubric 1`) |
| **2. Core Engine Architecture & Modern Primitives** | **20 pts** | Deterministic Sparse-Set ECS, 2D Scene Graph / Transform hierarchy, Component Change Tracking (`changed_since`), `EventBus`/`ObserverRegistry`, `rapier2d` physics queries/shapecasts/joints, fixed-step runner & hot-reloadable specs | Automated evidence checks |
| **3. Modern 2D Presentation, Audio & UI Engine** | **20 pts** | 7-pass `wgpu` DAG, Normal2D G-buffer, SDF shadows, Bloom/AgX, Material FX, CameraRig, Parallax, Trail VFX, Particles, AnimStateMachine, live `winit` + WebGPU parity, DSP mixer, adaptive music, `symphonia` codecs, `cpal` + WebAudio, declarative UI | Automated evidence checks |
| **4. AI-Native Superpowers & Agent Ergonomics** | **20 pts** | Bit-exact 3-arch 10k-tick determinism, O(1) rewind & structural tick diffs, 3-tier perception pyramid, single-source-of-truth Protocol/CLI/Daemon/MCP + JSON Schema 2020-12, invariants/reachability/bots/`ddmin`/`FeelReport`/`bench.agent`/`verify.net_fuzz` | Automated evidence checks |
| **5. Cross-Target Scripting, Rollback Netcode & Packaging** | **10 pts** | WIT `aetheria:sim@0.2.0` (`Wasmtime` / JS bridge / `StaticGuestPlugin`), fuel & NaN canonicalization, `aetheria-net` GGPO rollback + `SimFaultTransport` + UDP + WebRTC, `build.package` + WASM gzip budget + `profile.capture` | Automated evidence checks |
| **6. CI, Verification Hygiene & Documentation Accuracy** | **10 pts** | `.cargo/config.toml` `wasm-check` covers all 14 wasm-compatible crates, `.github/workflows/ci.yml` gates Project QA + `native-desktop`/`audio-codecs` + H5-H7 crates, `justfile` recipes, accurate status markers in `docs/README.md` | Automated evidence checks |

### Rubric v1 Pillar 1 Breakdown — Project QA & Modularity (20 pts)

Production source scope: `crates/*/src/**/*.rs` and `viewer/src/**/*.{ts,tsx}`, excluding test files (`tests.rs`, `tests_*.rs`, `*.test.ts`, `*.test.tsx`).

File-size tiers:
- **Target:** `<= 600` LOC
- **Warning:** `601–800` LOC
- **Violation:** `> 800` LOC
- **Severe Monolith:** `> 1,000` LOC

Sub-scores:
- **No severe monoliths (`> 1,000` LOC)** — `6.0 pts` (deduct `0.5` per file `> 1,000` LOC, floor `0`)
- **No warning/violation bloat (`> 800` LOC)** — `4.0 pts` (deduct `0.2` per file `> 800` LOC, floor `0`)
- **No single-file monolith crates** (`src/` with exactly 1 `.rs` file `> 800` LOC) — `2.0 pts` (deduct `1.0` per crate, floor `0`)
- **Excess LOC budget above 800** — `2.0 pts` (linear penalty vs `15,000` excess LOC ceiling, floor `0`)
- **Unidirectional dependency boundaries** — `4.0 pts` (binary gate; sim crates `aetheria-math`, `aetheria-ecs`, `aetheria-physics`, `aetheria-spec`, `aetheria-script`, `aetheria-sim`, `aetheria-gameplay` MUST NOT depend on `wgpu`, `winit`, `cpal`, `gilrs`, `tiny-skia`, `tokio`, `aetheria-ui`, `aetheria-audio`, `aetheria-render`, or `aetheria-net`)
- **Clean workspace manifest** — `2.0 pts` (every `[workspace.dependencies]` key in root `Cargo.toml` is referenced by at least one member crate)

---

## Rubric v2 (100 Points — Completed at 100.00 / 100.00 in Spin 7)

Promoted once Rubric v1 reached `100.00 / 100.00` via `node scripts/hill_climb_audit.mjs --promote-v2`. Evaluates strict `<= 600` LOC modularity, modern 2D engine primitives, presentation/audio parity, AI-native observability and batching, WIT query/event parity, and deterministic WASM budget gates. Completed at **`100.00 / 100.00`** in **Spin 7** (`2026-12-26T16:29:50.939Z`) and remains runnable via `node scripts/hill_climb_audit.mjs --rubric 2`.

| Pillar | Weight | Checks & Automated Evidence Targets |
| :--- | ---: | :--- |
| **P1. Strict `<= 600` LOC Modularity & Doc Hygiene** | **15 pts** | `qa2.target_600_cap` (`8.0` pts: `max(0, 8.0 - overTargetCount * 0.5)`, pass when 0 prod files `> 600` LOC), `qa2.v1_clean` (`4.0` pts: 0 `> 800` LOC, 0 single-file monolith crates, 0 dep boundary violations, 0 unused workspace deps), `qa2.crate_docs` (`3.0` pts: crate-level `//!` docs on every `crates/*/src/lib.rs`) |
| **P2. Modern 2D Engine Architecture** | **20 pts** | `core2.ecs_query2` (`5.0` pts: deterministic `World::query2` / `Query2` multi-component join in `aetheria-ecs`), `core2.char_controller` (`5.0` pts: `KinematicCharacterController2D` + `move_and_slide` using `cast_shape` in `aetheria-physics`), `core2.joint_motors_limits` (`5.0` pts: `JointMotorDesc` + `set_joint_motor` + motor snapshot parity in `aetheria-physics`), `core2.hierarchy_blueprint` (`5.0` pts: opt-in `propagate_scene_hierarchy` + `SceneHierarchy` wired in `aetheria-sim`/`aetheria-blueprint`, keeping `blueprint_schema_registry()` at 16 components and preserving all 11 canonical determinism hashes) |
| **P3. Modern 2D Presentation, Lighting & Audio** | **20 pts** | `pres2.normal2d_lighting_parity` (`6.0` pts: `NormalPointLight2D` diffuse/specular point-light shading in both `aetheria-render` and `viewer`), `pres2.tilemap_batcher` (`5.0` pts: `TilemapBatcher` + `cull_tile_chunks` in `aetheria-render`), `pres2.camera_framing` (`4.0` pts: `CameraRig::frame_targets`, `screen_to_world`, and `world_to_screen` in `aetheria-render`), `pres2.audio_priority_occlusion` (`5.0` pts: `VoicePriority` + `occlusion` filter parity in `aetheria-audio` and `viewer`) |
| **P4. AI-Native Superpowers & Agent Ergonomics** | **25 pts** | `ai2.causal_tick_trace` (`7.0` pts: `CausalTrace` + `TickTraceReport` in `aetheria-sim` + `world.trace` in `aetheria-protocol`), `ai2.spatial_nav_perception` (`6.0` pts: `SpatialNavHint` + `compute_spatial_nav_hints` in `aetheria-perception`), `ai2.invariant_bisector` (`6.0` pts: `bisect_first_violation` + `BisectReport` in `aetheria-verify`), `ai2.mcp_batch_atomic` (`6.0` pts: `world.batch` + `BatchCommandResult` atomic multi-command transaction/dry-run in `aetheria-protocol`) |
| **P5. Cross-Target Determinism & Netcode** | **10 pts** | `xtarget2.wit_queries_events` (`5.0` pts: `query_raycast`, `query_shapecast`, and `read_bus_events` across `aetheria-script` and `viewer`), `xtarget2.net_telemetry` (`5.0` pts: `NetTelemetry` + `frame_checksum_delta` in `aetheria-net`) |
| **P6. Continuous Verification & Docs Sync** | **10 pts** | `ci2.wasm_budget_gate` (`5.0` pts: `MAX_WASM_GZIP_BYTES` deterministic WASM gzip size gate in `scripts/verify_wasm_determinism.mjs` + `wasm-budget` recipe in `justfile`), `ci2.rubric_v2_docs` (`5.0` pts: `docs/hill-climb/rubric.md` documents `Rubric v2` and `docs/specs/protocol-and-cli.md` documents `world.trace` and `world.batch`) |

---

## Rubric v3 (100 Points — Completed at 100.00 / 100.00 in Spin 10)

Promoted once Rubric v1 and Rubric v2 both reached `100.00 / 100.00` via `node scripts/hill_climb_audit.mjs --promote-v3`. Extends strict `<= 600` LOC discipline to `scripts/**/*.mjs`, adds native `qa.audit`, deepens core 2D engine systems (Query3/Schedule, prefab inheritance, sensor volumes/layer matrices, timers/HSM), presentation/animation/audio craft (Z/Y-sort batcher, color grading/transitions, animation tracks, mixer snapshots), AI-native debugging (`spec.diff`, `world.query_filtered`, annotated visual diffs, counterfactual replay branch compare), cross-target script KV store, spectator catch-up netcode, and perf/snapshot budget CI gates. Completed at **`100.00 / 100.00`** in **Spin 10** (`2026-12-26T17:23:05.613Z`) and remains runnable via `node scripts/hill_climb_audit.mjs --rubric 3`.

| Pillar | Weight | Checks & Automated Evidence Targets |
| :--- | ---: | :--- |
| **P1. Strict Craft Across Rust, TS & Scripts** | **15 pts** | `qa3.scripts_modular` (`5.0` pts: all Rust prod, TS prod & `scripts/**/*.mjs` `<= 600` LOC), `qa3.v2_clean` (`5.0` pts: 0 boundary violations, 0 unused ws deps, crate `//!` docs on all 18 crates, 0 prod `> 600` LOC), `qa3.protocol_qa_audit` (`5.0` pts: `qa.audit` exposed across `aetheria-protocol` & `aetheria-cli`) |
| **P2. Modern 2D Engine Core Systems** | **20 pts** | `core3.ecs_query3_and_schedule` (`5.0` pts: `World::query3`/`Query3` + deterministic `SystemSchedule`/`SystemStage` DAG), `core3.prefab_inheritance` (`5.0` pts: `extends` + `resolve_prefab_inheritance` with cycle detection), `core3.trigger_volumes_and_layers` (`5.0` pts: `CollisionLayerMatrix` + `SensorZone` enter/stay/exit tracker), `core3.fixed_timer_and_hsm` (`5.0` pts: `SimTimer`/`CooldownBank` + `Hsm`/`HsmState`) |
| **P3. Modern 2D Presentation, Animation & Audio Craft** | **20 pts** | `pres3.sprite_batch_sort` (`5.0` pts: `RenderSortKey` + `sort_and_batch_draws`), `pres3.postfx_pipeline_parity` (`5.0` pts: `ColorGradingConfig` + `ScreenTransition` parity across Rust & `viewer`), `pres3.animation_tracks` (`5.0` pts: `AnimationTrack` + `Keyframe` + `TimelinePlayer`), `pres3.audio_snapshots` (`5.0` pts: `MixerSnapshot` + `AudioBusSnapshotBlend`) |
| **P4. AI-Native Superpowers & Autonomous Debugging** | **25 pts** | `ai3.hot_reload_diff` (`7.0` pts: `SpecHotReloader`/`SpecDiffReport` + `spec.diff`), `ai3.state_query_dsl` (`6.0` pts: `WorldQueryFilter` + `world.query_filtered`), `ai3.visual_diff_annotated` (`6.0` pts: `VisualDiffReport` + `diff_frames_with_regions`), `ai3.replay_branch_compare` (`6.0` pts: `ReplayBranchReport` + `compare_replay_branches`) |
| **P5. Cross-Target Scripting & Rollback Robustness** | **10 pts** | `xtarget3.script_kv_store` (`5.0` pts: bounded `ScriptKvStore` `script_kv_get`/`script_kv_set` across Rust & JS bridge), `xtarget3.net_spectator_catchup` (`5.0` pts: `SpectatorSession` + `SnapshotCatchupFrame` in `aetheria-net`) |
| **P6. Release Hygiene, Perf Budgets & CI Gates** | **10 pts** | `ci3.rubric_v3_docs_and_ci` (`5.0` pts: `rubric.md` v3, `protocol-and-cli.md` docs for `qa.audit`/`spec.diff`/`world.query_filtered`, CI runs `--rubric 3 --strict-boundaries`), `ci3.perf_budget_gate` (`5.0` pts: `SNAPSHOT_MAX_BYTES` perf_budget test in `aetheria-blueprint` + `perf-budget` recipe in `justfile`) |

---

## Rubric v4 (100 Points — Completed at 100.00 / 100.00 in Spin 15)

Promoted once Rubrics v1, v2, and v3 all reached `100.00 / 100.00` via `node scripts/hill_climb_audit.mjs --promote-v4`. Verifies zero-orphan production wiring across `wgpu_backend`, `webgpuPresenter`, `PlayerRuntime`, `aetheria-sim`, and `aetheria-physics`, adds `EngineApp`/`EnginePlugin`, deterministic `NavMesh2D`, runtime physics CCD toggle, `aetheria-guest-sdk`, Unicode/BiDi/CJK text shaping fallback, chunked ring-buffered audio streaming, polling `SpecWatcher` hot-reload daemon, live `McpAgentEvalHarness`, structured counterfactual trace UI, `< 70%` WASM gzip headroom, loopback UDP/WebRTC multi-peer & late-join spectator soak tests, CPU/GPU benchmarks, turnkey `runtime.js` web bundles without dev chrome, and Rubric v4 CI/docs parity. Completed at **`100.00 / 100.00`** in **Spin 15** (`2026-12-27T07:54:44.669Z`) and remains runnable via `node scripts/hill_climb_audit.mjs --rubric 4`.

| Pillar | Weight | Checks & Automated Evidence Targets |
| :--- | ---: | :--- |
| **P1. Lightweight Modularity & Runtime Reachability** | **15 pts** | `qa4.modular_clean` (`5.0` pts: 0 Rust/TS/script files `> 600` LOC, 0 boundary violations, 0 unused ws deps, 0 missing crate `//!` docs), `qa4.wasm_check_sync` (`3.0` pts: `.cargo/config.toml` `wasm-check` covers all `EXPECTED_WASM_CHECK_CRATES` including `aetheria-guest-sdk`), `qa4.runtime_wiring_no_orphans` (`7.0` pts: production wiring for `RenderSortKey`/`sort_and_batch_draws`, `ColorGradingConfig`/`ScreenTransition`, `TilemapBatcher`, `MixerSnapshot`/`AudioBusSnapshotBlend`, `SystemSchedule`/`SceneHierarchy`, and `SensorZone`) |
| **P2. Unified Runtime & 2D Authoring DX** | **20 pts** | `core4.engine_app_lifecycle` (`6.0` pts: `EngineApp`/`EnginePlugin`/`EngineAppBuilder` integrating `SystemSchedule`, `SceneHierarchy`, `SensorZone`, `EventBus`), `core4.navmesh_2d` (`5.0` pts: deterministic `NavMesh2D`/`NavPolygon`/`find_navmesh_path` + funnel smoothing in `aetheria-gameplay`), `core4.physics_ccd_toggle` (`4.0` pts: `set_ccd_enabled`/`is_ccd_enabled` on `PhysicsBackend`/`Rapier2dBackend` + `ccd_toggle.rs`), `core4.guest_sdk` (`5.0` pts: `crates/aetheria-guest-sdk` `GuestPlugin`/`GuestHost`/`define_guest_plugin!` + `ScriptHostApi` `kv_get`/`kv_set`) |
| **P3. Live Presentation, Text Shaping & Audio Streaming** | **20 pts** | `pres4.render_pipeline_wired` (`7.0` pts: `ColorGradingConfig`, `ScreenTransition`, `RenderSortKey`/`sort_and_batch_draws`, `TilemapBatcher` wired in `WgpuRenderBackend`, `WebGpuPresenter`, `PlayerRuntime`), `pres4.audio_snapshots_wired` (`4.0` pts: `MixerSnapshot` & `AudioBusSnapshotBlend` wired in `PlayerRuntime` and `aetheria-audio`), `pres4.text_shaping_fallback` (`5.0` pts: `TextShaper`/`ShapedText`/`GlyphAtlas`/`FontFallbackChain` in `aetheria-ui`), `pres4.audio_streaming` (`4.0` pts: `StreamingAudioTrack`/`RingBufferedBgmStream` in `aetheria-audio`) |
| **P4. Live AI-Native Loop & Hot-Reload Daemon** | **25 pts** | `ai4.hot_reload_watcher` (`8.0` pts: `SpecWatcher` + `run_daemon_with_watcher` wired with `SpecHotReloader` in `aetheria-cli`), `ai4.mcp_agent_eval` (`9.0` pts: `McpAgentEvalHarness`/`run_mcp_agent_eval`/`McpEvalReport` `pass_at_1`/`total_tokens` in `aetheria-verify` + CLI `mcp-eval`), `ai4.counterfactual_trace_ui` (`8.0` pts: `CounterfactualTracePanel` consuming `worldTrace`/`compareReplayBranches` in `viewer` + `ReplayBranchReport` in `aetheria-protocol`) |
| **P5. Real-World Networking & WASM Headroom** | **10 pts** | `xtarget4.wasm_headroom_70pct` (`5.0` pts: `< 70%` `MAX_WASM_GZIP_BUDGET_PCT` in `verify_wasm_determinism.mjs`, release LTO in `Cargo.toml`, `aetheria-verify` `default-features = false` in `aetheria-wasm`), `xtarget4.udp_webrtc_soak` (`5.0` pts: `crates/aetheria-net/tests/udp_webrtc_soak.rs` + `viewer/src/engine/__tests__/webrtcSoak.test.ts` multi-peer + spectator catch-up soak) |
| **P6. Benchmarks, Turnkey Packaging & Native CI** | **10 pts** | `ci4.cpu_gpu_benchmarks` (`4.0` pts: `percentile_sorted_us`/`p95`/`p99` in `perf_budget.rs`, `gpu_bench.rs` with `WgpuRenderBackend` + `RenderProfiler`, `bench-cpu:`/`gpu-bench:` in `justfile`), `ci4.turnkey_web_bundle` (`3.0` pts: `build_package.rs` emits `runtime.js` + `aetheria_create_world` + `aetheria_step` without dev chrome + test), `ci4.rubric_v4_ci_docs` (`3.0` pts: CI runs `--rubric 4`, `--rubric 3`, `gpu_bench`; docs synced with Rubric v4, `mcp-eval`, `--watch`) |

---

## Rubric v5 (100 Points — Completed at 100.00 / 100.00 in Spin 19)

Promoted once Rubrics v1–v4 all reached `100.00 / 100.00` via `node scripts/hill_climb_audit.mjs --promote-v5`. All 14 checks were completed in **Spin 19** (`2026-12-27T13:32:42.506Z`) and hardened in commit `598f1a6` (fixing multiplayer `ReplayDeltaCodec` `player_id` encoding, `runtime.js` 7-arg WASM ABI + `assets.apkg` check + `vm.Script` boot harness, compiled allocation-free `MixPlan` audio graph, `O(N)` `AssetPack::from_entries`, CI release `perf_budget` & boot smoke, BSP doors, WFC initial AC-3 propagation, and P3 runtime wiring). Remains runnable via `node scripts/hill_climb_audit.mjs --rubric 5` (implemented in `scripts/hill_climb/rubric_v5.mjs`).

| Pillar | Weight | Checks & Automated Evidence Targets |
| :--- | ---: | :--- |
| **P1. Lightweight Modularity & Runtime Hygiene** | **10 pts** | `qa5.v4_invariants` (`10.0` pts: preserve v4 summit hygiene — 0 Rust/TS/script files `> 600` LOC, 0 boundary violations, 0 unused ws deps, 0 missing crate `//!` docs, `.cargo/config.toml` `wasm-check` synced across `EXPECTED_WASM_CHECK_CRATES`) |
| **P2. Production Asset Packs, Compound Physics & Crowd Steering** | **20 pts** | `core5.asset_pack_vfs` (`7.0` pts: deterministic content-addressed `AssetPack` (`.apkg`), `AssetServer`, `AssetHandle` with hot-reload invalidation in `aetheria-spec` + integration tests), `core5.physics_compound_slopes` (`7.0` pts: `Compound` collider shape + `max_slope`/`one_way` platform handling in `KinematicCharacterController2D` in `aetheria-physics` + tests), `core5.crowd_steering_rvo` (`6.0` pts: deterministic `CrowdAgent2D`, `RvoSolver2D`, `step_crowd_avoidance` integrated with `NavMesh2D` in `aetheria-gameplay` + tests) |
| **P3. 2D Skeletal Animation, Custom Materials, Interactive UI & Audio Graph** | **25 pts** | `pres5.skeletal_2d_ik` (`7.0` pts: deterministic `Skeleton2D`, `Bone2D`, `TwoBoneIk2D`, `evaluate_skeleton_2d` in `aetheria-render` + tests), `pres5.material_asset_registry` (`6.0` pts: data-driven `MaterialAsset` & `ShaderUniformBlock` in `aetheria-spec` + `MaterialRegistry` in `aetheria-render` + tests), `pres5.interactive_ui_widgets` (`6.0` pts: stateful `ScrollView`, `TextInput`, `Slider` in `aetheria-ui` + live `ui.inspect` command in `aetheria-protocol` + tests), `pres5.audio_bus_graph_synth` (`6.0` pts: `AudioBusGraph` submix/send routing & zero-asset deterministic `ProceduralSynth` in `aetheria-audio` + integration tests) |
| **P4. AI-Native PCG, Autonomous Root-Cause MCP & Semantic Scene Patching** | **25 pts** | `ai5.deterministic_pcg` (`9.0` pts: deterministic `Wfc2D` & `BspDungeonGenerator` in `aetheria-spec`/`aetheria-gameplay` + `pcg.generate` in protocol/CLI + tests), `ai5.mcp_root_cause_tools` (`8.0` pts: first-class `verify.bisect` & `verify.branch_compare` commands in `aetheria-protocol`/CLI + tests), `ai5.semantic_scene_patch` (`8.0` pts: semantic `scene.patch` with `ScenePatchParams`/`ScenePatchResult`, dry-run diff preview & invariant preflight in `aetheria-protocol` + tests) |
| **P5. Multi-Peer Determinism, Replay Compression & WASM Headroom** | **10 pts** | `xtarget5.replay_delta_codec` (`5.0` pts: lossless `ReplayDeltaCodec` with `encode_replay_delta`/`decode_replay_delta` in `aetheria-sim` + round-trip tests), `xtarget5.wasm_headroom_68pct` (`5.0` pts: `MAX_WASM_GZIP_BUDGET_PCT` `<= 0.68` in `scripts/verify_wasm_determinism.mjs` + `reconnect_resync_soak` test in `aetheria-net/tests`) |
| **P6. Turnkey `.apkg` Packaging, Headless Boot Smoke & Perf Floor** | **10 pts** | `ci5.turnkey_apkg_boot_smoke` (`6.0` pts: `build_package.rs` embeds `assets.apkg` + `scripts/verify_web_bundle_boot.mjs` instantiates packaged WASM and calls `aetheria_step`), `ci5.rubric_v5_ci_docs_perf` (`4.0` pts: `MIN_RELEASE_TICKS_PER_SEC` in `perf_budget.rs`, CI runs `--rubric 5 --strict-boundaries`, and `rubric.md`, `protocol-and-cli.md`, `docs/README.md` synced) |

---

## Rubric v6 (100 Points — Completed at 100.00 / 100.00 in Spin 23)

Promoted once Rubrics v1–v5 all reached `100.00 / 100.00` via `node scripts/hill_climb_audit.mjs --promote-v6`. All 14 checks were completed in **Spin 23** (`World Streaming, Blended Animation, Live Runtime Craft & Autonomous AI Repair`) and remain runnable via `node scripts/hill_climb_audit.mjs --rubric 6` (implemented in `scripts/hill_climb/rubric_v6.mjs`). Keeps Pillar 1 intentionally lightweight (`10 pts` preserving Rubric v5 summit invariants) while concentrating `90 pts` on deterministic world streaming and chunking, 2D visibility polygon/LOS, responsive input buffering with coyote time and action gestures, skeletal clip blend trees, sprite atlas packing, TOML UI widgets and event routing, live audio bus graph with FX, semantic world graphs, behavior trees/GOAP, autonomous AI repair loops, snapshot delta rollback with 4-peer soak, in-WASM `.apkg` loading, desktop turnkey launcher smoke verification, and a stricter `2_000` ticks/s release performance floor.

| Pillar | Weight | Checks & Automated Evidence Targets |
| :--- | ---: | :--- |
| **P1. Lightweight Modularity & Runtime Hygiene** | **10 pts** | `qa6.v5_invariants` (`10.0` pts: preserve v5 summit hygiene — 0 Rust/TS/script files `> 600` LOC, 0 boundary violations, 0 unused ws deps, 0 missing crate `//!` docs, `.cargo/config.toml` `wasm-check` synced across `EXPECTED_WASM_CHECK_CRATES`) |
| **P2. World Streaming, 2D Visibility/LOS & Responsive Input Buffering** | **20 pts** | `core6.world_streaming_chunks` (`7.0` pts: deterministic `WorldStreamingRegion`, `SceneChunk`, `ChunkStreamer` in `aetheria-sim` + tests), `core6.visibility_polygon_2d` (`7.0` pts: deterministic `VisibilityPolygon2D`, `OccluderSegment2D`, `compute_visibility_2d` in `aetheria-physics` + tests), `core6.input_buffer_coyote` (`6.0` pts: responsive `InputBuffer`, `CoyoteTimer`, `ActionGesture` in `aetheria-gameplay` + tests) |
| **P3. Skeletal Pose Blending, Sprite Atlas Packing, Live UI Router & Audio FX** | **25 pts** | `pres6.skeletal_blend_tree` (`7.0` pts: deterministic `SkeletonClip2D`, `SkeletonBlendTree`, `blend_skeleton_poses` in `aetheria-render` + tests), `pres6.sprite_atlas_packer` (`6.0` pts: deterministic `SpriteAtlasPacker`, `AtlasRect`, `AtlasPage` in `aetheria-render` + tests), `pres6.ui_event_router_toml` (`6.0` pts: `UiEventRouter` + `UiWidgetKind::{ScrollView,TextInput,Slider}` TOML support in `aetheria-ui` + tests), `pres6.audio_live_graph_fx` (`6.0` pts: live `SoftwareMixerBackend::set_bus_graph` + `AudioEffectChain` with `ParametricEq` & `DelayLine` in `aetheria-audio` + tests) |
| **P4. Semantic World Graph, Behavior Trees/GOAP & Autonomous Repair Loop** | **25 pts** | `ai6.semantic_world_graph` (`9.0` pts: `SemanticWorldGraph` & `WorldGraphEdge` in `aetheria-perception` + `perceive.graph` in protocol/CLI + tests), `ai6.behavior_tree_goap` (`8.0` pts: deterministic `BehaviorTree`/`BtNode`/`BtTrace` & `GoapPlanner` in `aetheria-gameplay` + tests), `ai6.autonomous_repair_loop` (`8.0` pts: `AutoRepairEngine` & `RepairProposal` in `aetheria-verify` + `verify.auto_repair` in protocol/CLI + tests) |
| **P5. 4-Peer Rollback Delta Snapshots & In-WASM `.apkg` Loading** | **10 pts** | `xtarget6.net_delta_and_4peer` (`5.0` pts: `NetSnapshotDelta` with `encode_snapshot_delta`/`decode_snapshot_delta` + `four_peer_rollback_soak` test in `aetheria-net`), `xtarget6.wasm_apkg_loader` (`5.0` pts: in-WASM `aetheria_load_apkg` export wired in `build_package.rs` `runtime.js` & verified in `scripts/verify_web_bundle_boot.mjs` under `<= 68%` gzip budget) |
| **P6. Desktop Turnkey Smoke, Stricter Perf Floor & Rubric v6 CI/Docs** | **10 pts** | `ci6.desktop_bundle_smoke` (`5.0` pts: desktop `launcher` artifact in `build_package.rs` + CLI test + `scripts/verify_desktop_bundle.mjs` checking `assets.apkg` & `release_manifest.json`), `ci6.rubric_v6_ci_docs_perf` (`5.0` pts: `MIN_RELEASE_TICKS_PER_SEC` raised to `2_000.0`, CI runs `--rubric 6 --strict-boundaries` & `verify_desktop_bundle.mjs`, and `rubric.md`, `protocol-and-cli.md`, `docs/README.md` synced) |

---

## Hard Non-Negotiable Gates (Pass/Fail)

A hill-climb Spin is **rejected** if any of these fail, even if the rubric score increases:
1. `cargo fmt --all -- --check`
2. `cargo clippy --offline --workspace --all-targets -- -D warnings`
3. `cargo wasm-check --offline`
4. `cargo test --offline --workspace`
5. `cargo test --offline -p aetheria-script --features wasmtime-host`
6. `cargo test --offline -p aetheria-audio --features audio-codecs`
7. `cargo test --offline -p aetheria-render --features wgpu-backend && cargo check --offline -p aetheria-player --features wgpu-backend` (`native-desktop` checked in online CI)
8. `cargo run --offline --release --bin aetheria-determinism-check -- --verify scripts/canonical_determinism_hashes.json` (0 mismatches)
9. `cargo build --offline --target wasm32-unknown-unknown --release -p aetheria-wasm && node scripts/verify_wasm_determinism.mjs` (exact 10k-tick parity + `<= 68%` gzip budget)
10. `cd viewer && bun run typecheck && bun test && bun run build`
11. `node scripts/hill_climb_audit.mjs --strict-boundaries` (exit 0)
12. `just feature-guard` and zero `unsafe` outside `aetheria-wasm`'s `#[unsafe(no_mangle)]` FFI boundary

---

## Autonomous Hill-Climb Spin Protocol

1. **Measure Before:** Run `node scripts/hill_climb_audit.mjs` to inspect the current scorecard, worst monoliths, failing checks, and the automatically ranked **Next Spin Queue**.
2. **Select Disjoint Parallel Work:** Assign specialist roles on strictly disjoint file paths:
   - `project-qa`: Modularity decomposition, dependency boundaries, manifest hygiene, and architecture cleanliness.
   - `engine-architect`: Core engine primitives (ECS hierarchy, queries, events/observers, physics character controller/joints/motors/shapecasts, rendering/audio/UI parity).
   - `ai-native-engineer`: Determinism, causal tracing, spatial perception, invariant bisector, protocol/MCP batching, CI gates, and docs accuracy.
3. **Verify Hard Gates:** Run the complete gate suite (all 12 gates above).
4. **Accept or Revert:** Accept the Spin **only if**:
   - Composite score strictly increases (`Δ > 0`) within the active rubric (except the Rubric v2 promotion baseline spin where `Δ = 0.0`),
   - Zero pillar regresses,
   - All hard gates pass.
5. **Record & Queue Next:** Run `node scripts/hill_climb_audit.mjs --record-spin <N> --summary "<summary>"` to append to [ledger.json](ledger.json), write `docs/hill-climb/spins/spin-<NN>.md`, and emit the updated **Next Spin Queue** for immediate continuation.
