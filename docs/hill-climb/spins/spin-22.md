# Spin 22

- **Rubric Version:** `v6`
- **Recorded:** `2026-12-27T15:18:18.296Z`
- **Score:** **80.00 / 100.00** (+25.00)
- **Summary:** Spin 22 (Rubric v6 80/100): deterministic SemanticWorldGraph with perceive.graph, BehaviorTree/BtTrace + GOAP A* planner, AutoRepairEngine/RepairProposal with verify.auto_repair dry-run/preflight/apply, and resilient token-pruned graphs

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Lightweight Modularity & Runtime Hygiene | 10.00 | 10.00 | +0.00 |
| P2. World Streaming, 2D Visibility/LOS & Responsive Input Buffering | 20.00 | 20.00 | +0.00 |
| P3. Skeletal Pose Blending, Sprite Atlas Packing, Live UI Router & Audio FX | 25.00 | 25.00 | +0.00 |
| P4. Semantic World Graph, Behavior Trees/GOAP & Autonomous Repair Loop | 25.00 | 25.00 | +25.00 |
| P5. 4-Peer Rollback Delta Snapshots & In-WASM .apkg Loading | 0.00 | 10.00 | +0.00 |
| P6. Desktop Turnkey Smoke, Stricter Perf Floor & Rubric v6 CI/Docs | 0.00 | 10.00 | +0.00 |

## Project QA Snapshot

- Production files scanned: **453**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-sim/src/replay_delta.rs` (600 LOC)

## Top Ranked Next-Spin Queue

- **+5.00 pts** `[P5] xtarget6.net_delta_and_4peer` — Implement NetSnapshotDelta with encode_snapshot_delta/decode_snapshot_delta in aetheria-net and add four_peer_rollback_soak test
- **+5.00 pts** `[P5] xtarget6.wasm_apkg_loader` — Add aetheria_load_apkg export to aetheria-wasm, invoke it from runtime.js in build_package.rs, and verify it in verify_web_bundle_boot.mjs
- **+5.00 pts** `[P6] ci6.desktop_bundle_smoke` — Emit desktop launcher artifact in build_package.rs with CLI test and add scripts/verify_desktop_bundle.mjs verifying assets.apkg and release_manifest.json
- **+5.00 pts** `[P6] ci6.rubric_v6_ci_docs_perf` — Raise MIN_RELEASE_TICKS_PER_SEC to 2_000.0, run --rubric 6 --strict-boundaries & verify_desktop_bundle.mjs in CI, and sync rubric.md, protocol-and-cli.md & docs/README.md
