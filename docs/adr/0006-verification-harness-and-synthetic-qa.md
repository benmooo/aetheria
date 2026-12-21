# ADR-0006: Verification Harness, Reachability Solvers & Synthetic QA

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Fast deterministic simulation alone does not catch broken level progression, tunneling bugs, economy exploits, or unbeatable procedural seeds. Aetheria needs machine-checkable correctness that runs both on save (`< 100 ms`) and across thousands of parallel synthetic playtests, shrinking failures into minimal reproducible traces.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [File Formats](../specs/file-formats.md) · [Blueprint Specification](../specs/blueprint-roguelike.md)

---

## 1. Decision: Dual-Phase Verification & Automated Minimization

`aetheria-verify` layers four complementary verification mechanisms sharing one deterministic diagnostic and replay contract:

1. **Static Save-Time Validators (`< 100 ms` p95):** Schema validation, cross-reference integrity, budget checks, and BFS/A* level reachability & key-lock solvability.
2. **Runtime Invariant Monitors:** Per-tick assertions evaluated in `InvariantCheck` phase with structured traces.
3. **Parallel Synthetic Playtest Bots (`rayon`):** Scripted regression replays, coverage-guided fuzzers, and goal-directed search bots.
4. **Counterexample Minimizer (`ddmin`):** Delta-debugging reduction turning long failing input logs into minimal committed `.replay.json` regression bundles.

---

## 2. Invariant Model (DSL + Rust Trait)

### Severity & Execution Modes
- **Severities:** `info` (telemetry only), `warn` (recorded, does not fail CI), `error` (fails verification, continues collecting if `mode = "collect_all"`), `fatal` (halts immediately on first failure, used for NaN/corruption/fuel traps).
- **Modes:** `fail_fast` (default for fuzzing/minimization) and `collect_all` (default for save/CI auditing).
- **Zero-cost shipping option:** Runtime monitors run in `verify` and `playtest` modes and can be disabled cleanly via Cargo feature / config in shipping player builds without altering deterministic gameplay state (invariants are **strictly read-only**).

### `InvariantRule` Contract
```rust
pub trait InvariantRule: Send + Sync {
    fn id(&self) -> &str;
    fn severity(&self) -> Severity;
    fn check(&self, ctx: &InvariantCtx<'_>) -> Vec<InvariantViolation>;
}
```

Standard Horizon 1 invariant pack (`invariants/core.toml`):
- **Physics:** `no_wall_tunneling`, `no_out_of_bounds`, `finite_transforms` (`fatal`)
- **Economy & Progression:** `non_negative_currency`, `hp_within_bounds`, `cooldowns_monotonic`
- **Lifecycle:** `no_orphan_projectiles`, `entity_cap_respected`
- **Performance:** `tick_budget_us` (`warn` in CI if noisy runner, `error` in dedicated perf gate)
- **Scripting:** `script_fuel_exhausted` (`fatal`), `script_trapped` (`fatal`), `script_invalid_float` (`error`)

---

## 3. Static Level Reachability & Key-Lock Solver

To run in `< 100 ms` on a 10-room floor, the solver avoids raw tile-level exponential blowup:

1. **Walkable region compression:** Flood-fill contiguous walkable tiles separated by doors/hazards into abstract `RegionId` nodes. Verify corridor widths using Minkowski clearance (`corridor_width >= player_hitbox_diameter * safety_margin`, default `1.25`).
2. **Typed key-lock graph:** Directed edges represent transitions between regions:
   - Open edge (`none`)
   - One-way edge (drop ledge / portal / closing combat gate)
   - Locked edge (`requires: key_id` or `requires: switch_id`, up to `64` distinct keys/switches bitmask in Horizon 1)
3. **State-space BFS / A*:** Explores states `(region_id, key_bitmask, switch_bitmask)` from the player spawn region:
   - Verifies every mandatory objective and the exit are reachable.
   - Detects **self-locking keys** (key exists only in a region requiring that same key).
   - Detects **dead-end softlocks** (one-way transition enters a region with no path to exit or remaining keys).
4. **Adversarial state cap:** Hard limit `max_expanded_states` (default `50_000`) returns `ERR_SOLVER_LIMIT` instead of exhausting memory on malformed levels.
5. **Output:** `{ reachable, solution_path[], unreached_targets[], softlocks[], clearance_issues[], expanded_states }`.

---

## 4. `rayon`-Parallel Synthetic Playtest Engine

All three bot classes implement a deterministic `BotPolicy` trait running over isolated cloned worlds inside `rayon`:

| Bot Class | Input Generation | Primary Output |
| :--- | :--- | :--- |
| **`scripted`** | Replays committed `replays/*.replay.json` logs | Exact `BLAKE3` hash assertion + invariant pass/fail |
| **`fuzz`** | Mutates action durations, direction bursts, dash/attack timing biased toward unseen coverage buckets | Novel crashes, tunneling bugs, softlocks, high-entropy edge cases |
| **`search`** | Lightweight A*/utility agent pursuing keys, doors, loot, and clearing enemies | Win rate, mean time-to-clear, TTK, damage taken, unbeatable seed list |

### Coverage Fingerprinting (Fuzzer)
Each visited state hashes a compact tuple:
```text
bucket = (room_id, tile_x / 2, tile_y / 2, hp_quartile, player_state_tag, recent_event_kind)
```
Inputs reaching novel buckets enter the energy-weighted corpus queue.

### Deterministic Parallel Aggregation
- Each worker receives an independent seed: `worker_seed = blake3(b"aetheria:bot:v1" || base_seed_le || bot_class_id_le || worker_idx_le)`.
- After `rayon` parallel execution finishes, **all results, violations, coverage totals, and crash clusters are sorted strictly by `(bot_class, worker_idx, seed, first_violation_tick)`** before emitting reports or updating fuzz corpora.
- Thread scheduling order never changes output JSON or minimized repros.

---

## 5. Counterexample Minimization (`ddmin`) & Crash Clustering

When a bot discovers a failure at tick `N`, `verify.minimize` shrinks the failing `InputScript` while preserving the **exact failure signature**:

```text
signature = (violation_rule_id, sorted_prefab_types_involved, canonical_tick_phase)
```

### Staged Reduction Pipeline
1. **Tail truncation:** Binary-search to drop all inputs after `first_violation_tick`.
2. **Coarse chunk removal (`ddmin`):** Split input segments into `k` chunks (starting at `k = 2`, doubling on stall) and drop chunks that still reproduce `signature`.
3. **Idle-gap collapse:** Shorten stretches of identical neutral/hold inputs while verifying `signature` still triggers.
4. **Input-flag stripping:** Clear individual button bits (`SECONDARY`, `USE_ITEM`, aim changes) when irrelevant to reproduction.
5. **Budget cap:** Bounded by `max_replay_attempts` (default `256`) and optional wall-clock safety cap so CI never stalls on chaotic fuzz failures.

### Crash Clustering
Failures across thousands of bot runs are deduplicated by `cluster_key = blake3(violation_rule_id || sorted_prefab_types || tick_phase)`. Each cluster stores count, affected seeds, shortest minimized `.replay.json`, and a Tier-1 contact-sheet reference.

---

## 6. Consequences, Risks & Mitigations

### Positive Consequences
- Structural level bugs (unsolvable doors, tight corridors) are caught in `< 100 ms` before running a single physics tick.
- Fuzzing produces crisp 30-tick reproducer files instead of opaque 5,000-tick dumps.
- Balance sweeps run deterministically across all CPU cores.

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Minimizer hits a *different* bug and drifts off the original failure | Strictly match full `signature` tuple (not just "any violation"). |
| Search bot win-rate fluctuates wildly on level layout tweaks | Run fixed seed ranges (e.g., 100 seeds) and report confidence intervals alongside win rate. |
| Large key counts exceed 64-bit bitmask | Horizon 1 caps static key/switch types per floor at 64; Horizon 2 upgrades to sorted `SmallVec<u16>` bitsets. |

---

## 7. Verification Criteria

1. Static solver unit tests catch: unreachable exit, key behind own door, one-way softlock, and corridor narrower than `player_diameter * 1.25`, each completing in `< 100 ms`.
2. Parallel playtest test executes 100 fuzz seeds with `rayon` thread counts `1`, `4`, and `8` and asserts byte-identical aggregated reports.
3. Minimizer test injects a synthetic 500-tick sequence containing a 12-tick tunneling sequence and verifies reduction to `<= 25` ticks preserving the exact `no_wall_tunneling` signature.
