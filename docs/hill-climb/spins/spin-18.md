# Spin 18

- **Rubric Version:** `v5`
- **Recorded:** `2026-12-27T13:20:20.144Z`
- **Score:** **80.00 / 100.00** (+25.00)
- **Summary:** Spin 18 (Rubric v5 80/100): deterministic Wfc2D + BspDungeonGenerator with pcg.generate reachability, first-class verify.bisect/verify.branch_compare MCP root-cause commands, and semantic scene.patch with dry-run diff + invariant preflight

## Pillar Breakdown

| Pillar | Score | Max | Delta |
| :--- | ---: | ---: | ---: |
| P1. Lightweight Modularity & Runtime Hygiene | 10.00 | 10.00 | +0.00 |
| P2. Production Asset Packs, Compound Physics & Crowd Steering | 20.00 | 20.00 | +0.00 |
| P3. 2D Skeletal Animation, Custom Materials, Interactive UI & Audio Graph | 25.00 | 25.00 | +0.00 |
| P4. AI-Native PCG, Autonomous Root-Cause MCP & Semantic Scene Patching | 25.00 | 25.00 | +25.00 |
| P5. Multi-Peer Determinism, Replay Compression & WASM Headroom | 0.00 | 10.00 | +0.00 |
| P6. Turnkey .apkg Packaging, Headless Boot Smoke & Perf Floor | 0.00 | 10.00 | +0.00 |

## Project QA Snapshot

- Production files scanned: **417**
- Files above target (`> 600` LOC): **0**
- Severe monoliths (`> 1000` LOC): **0**
- Violations (`> 800` LOC): **0**
- Excess LOC above 800: **0**
- Single-file monolith crates: **0**
- Dependency boundary violations: **0**
- Unused workspace dependencies: **0**
- Worst file: `crates/aetheria-verify/src/mcp_eval.rs` (600 LOC)

## Top Ranked Next-Spin Queue

- **+6.00 pts** `[P6] ci5.turnkey_apkg_boot_smoke` — Embed assets.apkg in build_package.rs and add scripts/verify_web_bundle_boot.mjs to instantiate and step the packaged WASM bundle
- **+5.00 pts** `[P5] xtarget5.replay_delta_codec` — Implement ReplayDeltaCodec with encode_replay_delta/decode_replay_delta in aetheria-sim and round-trip tests
- **+5.00 pts** `[P5] xtarget5.wasm_headroom_68pct` — Tighten MAX_WASM_GZIP_BUDGET_PCT to 0.68 in scripts/verify_wasm_determinism.mjs and add reconnect_resync_soak in aetheria-net/tests
- **+4.00 pts** `[P6] ci5.rubric_v5_ci_docs_perf` — Add MIN_RELEASE_TICKS_PER_SEC in perf_budget.rs, run --rubric 5 --strict-boundaries in CI, and sync rubric.md, protocol-and-cli.md & docs/README.md
