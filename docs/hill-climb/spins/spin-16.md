# Spin 16 — Rubric v5 Baseline

- **Rubric Version:** `v5`
- **Recorded:** `2026-12-27T12:48:38.418Z`
- **Score:** **30.00 / 100.00** (baseline)
- **Summary:** Spin 16 (Rubric v5 30/100): content-addressed AssetPack VFS, compound colliders with max_slope/one-way platforms, and deterministic RVO crowd steering on NavMesh2D

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Lightweight Modularity & Runtime Hygiene | 10.00 | 10.00 | — |
| P2. Production Asset Packs, Compound Physics & Crowd Steering | 20.00 | 20.00 | — |
| P3. 2D Skeletal Animation, Custom Materials, Interactive UI & Audio Graph | 0.00 | 25.00 | — |
| P4. AI-Native PCG, Autonomous Root-Cause MCP & Semantic Scene Patching | 0.00 | 25.00 | — |
| P5. Multi-Peer Determinism, Replay Compression & WASM Headroom | 0.00 | 10.00 | — |
| P6. Turnkey .apkg Packaging, Headless Boot Smoke & Perf Floor | 0.00 | 10.00 | — |

## Project QA Snapshot

- Production files scanned: **395**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-verify/src/mcp_eval.rs` (600 LOC)

## Top Ranked Next-Spin Queue

- **+9.00 pts** `[P4] ai5.deterministic_pcg` — Implement Wfc2D and BspDungeonGenerator in aetheria-spec/aetheria-gameplay and expose pcg.generate in protocol/CLI with tests
- **+8.00 pts** `[P4] ai5.mcp_root_cause_tools` — Expose verify.bisect and verify.branch_compare in aetheria-protocol and aetheria-cli with integration tests
- **+8.00 pts** `[P4] ai5.semantic_scene_patch` — Implement scene.patch (ScenePatchParams/ScenePatchResult) with dry-run diff preview and preflight in aetheria-protocol with tests
- **+7.00 pts** `[P3] pres5.skeletal_2d_ik` — Implement Skeleton2D, Bone2D, TwoBoneIk2D, and evaluate_skeleton_2d in crates/aetheria-render with tests
- **+6.00 pts** `[P3] pres5.audio_bus_graph_synth` — Implement AudioBusGraph and zero-asset ProceduralSynth in aetheria-audio with integration tests
- **+6.00 pts** `[P3] pres5.interactive_ui_widgets` — Add ScrollView, TextInput, and Slider widget state/actions in aetheria-ui and expose ui.inspect in aetheria-protocol with tests
