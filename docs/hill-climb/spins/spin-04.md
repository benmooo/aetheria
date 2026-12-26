# Spin 4 — Rubric v2 Baseline

- **Rubric Version:** `v2`
- **Recorded:** `2026-12-26T13:52:25.760Z`
- **Score:** **9.00 / 100.00** (baseline)
- **Summary:** Spin 4: promote Rubric v2 (100 pts across <=600 LOC craft, modern 2D engine, lighting/audio parity, AI-native superpowers, WIT queries, and CI budget gates)

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Strict <= 600 LOC Modularity & Doc Hygiene | 9.00 | 15.00 | — |
| P2. Modern 2D Engine Architecture | 0.00 | 20.00 | — |
| P3. Modern 2D Presentation, Lighting & Audio | 0.00 | 20.00 | — |
| P4. AI-Native Superpowers & Agent Ergonomics | 0.00 | 25.00 | — |
| P5. Cross-Target Determinism & Netcode | 0.00 | 10.00 | — |
| P6. Continuous Verification & Docs Sync | 0.00 | 10.00 | — |

## Project QA Snapshot

- Production files scanned: **309**
- Files above target (`> 600` LOC): **12**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `viewer/src/App.tsx` (796 LOC)

## Top Ranked Next-Spin Queue

- **+7.00 pts** `[P4] ai2.causal_tick_trace` — Implement CausalTrace, TickTraceReport, and world.trace across sim/protocol/cli
- **+6.00 pts** `[P1] qa2.target_600_cap` — Split viewer/src/App.tsx (796 LOC) into <= 600 LOC modules
- **+6.00 pts** `[P3] pres2.normal2d_lighting_parity` — Implement NormalPointLight2D shading parity in aetheria-render and viewer/src/engine/webgpuPresenter
- **+6.00 pts** `[P4] ai2.invariant_bisector` — Implement bisect_first_violation and BisectReport in aetheria-verify
- **+6.00 pts** `[P4] ai2.mcp_batch_atomic` — Implement world.batch and BatchCommandResult in aetheria-protocol
- **+6.00 pts** `[P4] ai2.spatial_nav_perception` — Implement SpatialNavHint and compute_spatial_nav_hints in aetheria-perception
