# Spin 20 — Rubric v6 Baseline

- **Rubric Version:** `v6`
- **Recorded:** `2026-12-27T14:42:10.699Z`
- **Score:** **30.00 / 100.00** (baseline)
- **Summary:** Spin 20 (Rubric v6 30/100): deterministic WorldStreamingRegion/SceneChunk/ChunkStreamer with hysteresis and entity ownership, 2D VisibilityPolygon2D ray sweep, and tick-based InputBuffer/CoyoteTimer/ActionGesture

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Lightweight Modularity & Runtime Hygiene | 10.00 | 10.00 | — |
| P2. World Streaming, 2D Visibility/LOS & Responsive Input Buffering | 20.00 | 20.00 | — |
| P3. Skeletal Pose Blending, Sprite Atlas Packing, Live UI Router & Audio FX | 0.00 | 25.00 | — |
| P4. Semantic World Graph, Behavior Trees/GOAP & Autonomous Repair Loop | 0.00 | 25.00 | — |
| P5. 4-Peer Rollback Delta Snapshots & In-WASM .apkg Loading | 0.00 | 10.00 | — |
| P6. Desktop Turnkey Smoke, Stricter Perf Floor & Rubric v6 CI/Docs | 0.00 | 10.00 | — |

## Project QA Snapshot

- Production files scanned: **431**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-sim/src/replay_delta.rs` (600 LOC)

## Top Ranked Next-Spin Queue

- **+9.00 pts** `[P4] ai6.semantic_world_graph` — Implement SemanticWorldGraph and WorldGraphEdge in crates/aetheria-perception and expose perceive.graph in protocol/CLI with tests
- **+8.00 pts** `[P4] ai6.autonomous_repair_loop` — Implement AutoRepairEngine and RepairProposal in crates/aetheria-verify and expose verify.auto_repair in protocol/CLI with tests
- **+8.00 pts** `[P4] ai6.behavior_tree_goap` — Implement BehaviorTree/BtNode/BtTrace and GoapPlanner in crates/aetheria-gameplay with integration tests
- **+7.00 pts** `[P3] pres6.skeletal_blend_tree` — Implement SkeletonClip2D, SkeletonBlendTree, and blend_skeleton_poses in crates/aetheria-render with tests
- **+6.00 pts** `[P3] pres6.audio_live_graph_fx` — Wire set_bus_graph into SoftwareMixerBackend and implement AudioEffectChain (ParametricEq, DelayLine) in crates/aetheria-audio with tests
- **+6.00 pts** `[P3] pres6.sprite_atlas_packer` — Implement deterministic SpriteAtlasPacker, AtlasRect, and AtlasPage in crates/aetheria-render with tests
