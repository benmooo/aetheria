# Spin 8 — Rubric v3 Baseline

- **Rubric Version:** `v3`
- **Recorded:** `2026-12-26T17:05:08.512Z`
- **Score:** **10.00 / 100.00** (baseline)
- **Summary:** Spin 8: promote Rubric v3 and modularize hill_climb_audit scripts into <=356 LOC modules

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Strict Craft Across Rust, TS & Scripts | 10.00 | 15.00 | — |
| P2. Modern 2D Engine Core Systems | 0.00 | 20.00 | — |
| P3. Modern 2D Presentation, Animation & Audio Craft | 0.00 | 20.00 | — |
| P4. AI-Native Superpowers & Autonomous Debugging | 0.00 | 25.00 | — |
| P5. Cross-Target Scripting & Rollback Robustness | 0.00 | 10.00 | — |
| P6. Release Hygiene, Perf Budgets & CI Gates | 0.00 | 10.00 | — |

## Project QA Snapshot

- Production files scanned: **357**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-audio/src/mixer/mixer_impl.rs` (599 LOC)

## Top Ranked Next-Spin Queue

- **+7.00 pts** `[P4] ai3.hot_reload_diff` — Implement SpecHotReloader/SpecDiffReport in aetheria-spec and expose spec.diff in aetheria-protocol
- **+6.00 pts** `[P4] ai3.replay_branch_compare` — Implement ReplayBranchReport and compare_replay_branches in aetheria-verify
- **+6.00 pts** `[P4] ai3.state_query_dsl` — Implement WorldQueryFilter and world.query_filtered in aetheria-protocol
- **+6.00 pts** `[P4] ai3.visual_diff_annotated` — Implement VisualDiffReport and diff_frames_with_regions in aetheria-perception
- **+5.00 pts** `[P1] qa3.protocol_qa_audit` — Implement QaAuditParams/handle_qa_audit (`qa.audit`) in aetheria-protocol and wire in aetheria-cli
- **+5.00 pts** `[P2] core3.ecs_query3_and_schedule` — Implement World::query3 / Query3 and SystemSchedule / SystemStage in aetheria-ecs
