# ADR-0011: E2E Agentic Benchmarks, Automated AI Asset Ingestion & Game-Feel Telemetry

- **Status:** Accepted & Implemented
- **Date:** 2026-12-22
- **Horizon:** Horizon 6 (`M7.1`–`M7.3`)
- **Context:** Aetheria's core thesis is that *"the product is the iteration loop"* ([RFC-0001](../rfc/0001-aetheria-architecture.md)). While Horizons 1–3 built the tools agents use (MCP, CLI, Tier-0/1/2 perception, solvers, bots, `ddmin`, sweeps), we still lack: (1) an objective E2E benchmark measuring how reliably, fast, and cheaply an agent completes real game-development tasks; (2) an automated ingestion pipeline converting raw AI-generated art/audio into cohesive, palette-locked, normal-mapped, content-addressed assets; and (3) quantitative game-feel & pacing metrics beyond boolean pass/fail invariants.
- **Related:** [RFC-0002](../rfc/0002-production-runtime-multi-genre-and-rollback.md) · [ADR-0005](0005-perception-pyramid-and-drawlist-ir.md) · [ADR-0006](0006-verification-harness-and-synthetic-qa.md) · [ADR-0009](0009-live-player-runtime-2d-art-audio-and-ui.md) · [Horizons 4–7 Execution Spec](../specs/horizons-4-to-7-execution-spec.md)

---

## 1. Decision: Make Agent Effectiveness, Asset Coherence & Game Feel Machine-Measurable

---

## 2. E2E Agent Iteration Benchmark (`bench.agent` / `aetheria bench agent`)

### 2.1 Benchmark Suite (12 Deterministic Tasks × 4 Categories)

The benchmark suite lives under `benchmarks/agent_tasks/` as self-contained task manifests pinning a starting snapshot/commit, allowed workspace paths, allowed MCP tool capabilities, token/time budgets, and a deterministic grading oracle:

| Category | Count | Example Tasks | Deterministic Grading Oracle |
| :--- | :--- | :--- | :--- |
| **Bugfix from Replay** | 3 | Fix wall-clip regression from `.replay.json`; resolve stuck-door softlock; fix cooldown monotonicity violation | Failing repro passes; all existing regression replays & invariants stay green |
| **Balance Tuning** | 3 | Tune weapon damage/cooldown to land search-bot win rate in `[48%, 62%]`; hit target TTK window; fix loot table sum | `verify.playtest` & `verify.sweep` metrics fall inside target bands; zero invariant errors |
| **Level Authoring** | 3 | Build a 2-key locked dungeon room; add a platformer stage with optional secret shard; widen narrow choke corridor | `spec.validate` ok, `verify.reachability` 100% solvable, clearance checks pass, Tier-1 contact sheet generated |
| **Feature / UI Addition** | 3 | Add enemy telegraph warning cue + audio entry; author declarative pause HUD screen; add WIT `on-tick` status mechanic | `ui.validate` & `audio.inspect` pass, cue emission verified, cross-target determinism preserved |

### 2.2 Reported Metrics (`AgentBenchReport`)

```rust
pub struct TaskMetrics {
    pub task_id: String,
    pub passed: bool,
    pub wall_time_ms: u64,
    pub mcp_tool_calls: u32,
    pub perception_tokens_est: u64, // bytes/4 across Tier-0 digests & tool payloads
    pub tier1_frames_requested: u32,
    pub determinism_verified: bool,
    pub oracle_diagnostics: Vec<String>,
}
```

- **Oracle isolation:** Grading runs in a clean clone/worktree outside the agent's writable scope so agents cannot tamper with oracles or canonical hashes.
- **Regression tracking:** Reference baseline metrics are committed as JSON (`benchmarks/agent_tasks/baseline.json`) so future MCP/digest changes prove they reduce tokens or increase `pass@1` rather than silently regressing.

---

## 3. Automated AI Asset Ingestion Pipeline (`asset.ingest` / `aetheria asset ingest`)

### 3.1 Deterministic Offline CPU Pipeline

Raw AI-generated or artist-exported PNG/WAV files frequently arrive with inconsistent dimensions, stray semi-transparent pixels, off-palette colors, missing normal maps, and mismatched loudness. `aetheria asset ingest` runs a **100% deterministic CPU pipeline** (zero GPU, zero network):

```mermaid
flowchart LR
    RAW["Raw Input\n(PNG / WAV)"] --> TRIM["1. Alpha-Trim & Grid Align\n(threshold configurable)"]
    TRIM --> PAL["2. Palette Quantization\n(CIE76 Lab distance to [palette])"]
    PAL --> NORM["3. Sobel 2D Normal Synthesis\n(optional height->normal map)"]
    NORM --> COLL["4. Auto-Collider Extraction\n(tight AABB / simplified hull)"]
    RAW --> AUD["Audio Normalize\n(peak/LUFS target + silence trim)"]
    COLL --> MAN["5. Atomic assets/manifest.toml\n(BLAKE3, bytes, dimensions, links)"]
    AUD --> MAN
```

- **Palette locking:** Uses deterministic CIE76 perceptual color distance (implemented with `libm` — zero platform drift) against `assets/manifest.toml [palette].allowed_hex`. Flags outliers exceeding `max_palette_distance_sq` or snaps them when `--quantize` is enabled.
- **Normal-map synthesis:** Computes luminance heightfield gradients via deterministic 3×3 Sobel kernel, normalizes finite unit vectors, encodes tangent-space `Normal2D` (`Rgba8Unorm`), and links it automatically in `assets/sprites/*.toml`.
- **Auto-colliders:** Extracts tight non-transparent bounding boxes per sprite frame (respecting `alpha_threshold`) and emits suggested TOML collider snippets.
- **Idempotence & reproducibility:** Running `aetheria asset ingest` twice on the same inputs produces byte-identical outputs and identical `BLAKE3` hashes.
- **Security:** Enforces existing project-root path canonicalization (`ERR_PATH_ESCAPE`) and asset size/dimension budgets from `game.toml`.

---

## 4. Quantitative Game-Feel & Pacing Telemetry (`verify.feel`)

Boolean invariants prove a game *doesn't break*; `FeelReport` quantifies whether it *feels responsive, readable, and well-paced* using pure simulation telemetry plus optional Tier-1 frame analysis:

| Metric | Source | Healthy Band Guidance |
| :--- | :--- | :--- |
| **`input_to_cue_latency_ticks`** | First tick difference between player action input and matching `PresentationCue` / velocity delta | `<= 2 ticks` (33 ms at 60 Hz) |
| **`ttk_distribution_ticks`** | `p25 / p50 / p90` ticks from first enemy damage to defeat across playtest bots | Tunable per genre/archetype |
| **`hitstop_shake_density`** | Active hitstop ticks & shake impulse events per 600 ticks of combat | Prevents sluggish spam or flat zero-feedback combat |
| **`movement_coverage_pct`** | Fraction of reachable walkable tiles visited by search bots | Flags dead/boring rooms or stuck corners |
| **`stuck_time_ratio`** | Fraction of ticks where player holds movement input with `< 0.1` displacement | Flags snagging geometry / bad collision margins |
| **`pacing_intensity_curve`** | Rolling 600-tick combat/interaction event density series | Visualizes tension/rest rhythm in Director Console |
| **`contrast_score_wcag`** | Median luminance contrast ratio between active actor/HUD pixels and surrounding background on Tier-1 frame | Targets `>= 4.5:1` for primary HUD text and `>= 3.0:1` for player/enemy silhouettes |

`FeelReport` feeds both coding agents (as compact JSON inside `verify.feel` / `slice.compare`) and the human Director Console's A/B comparison view.

---

## 5. Consequences, Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Agents optimize for oracle quirks rather than real quality | Hold out clean test seeds inside the oracle runner not exposed in task prompt; pair quantitative oracles with visual golden bounds. |
| Palette quantization degrades subtle pixel art shading | Default to `--mode report` (non-destructive diagnostics); require explicit `--quantize` flag with configurable dithering (`none` / `bayer4x4`). |
| Sobel normal maps look flat on dark outlines | Offer configurable height mode (`luminance` \| `alpha-bevel` \| `hybrid`) and allow artist-authored `*_n.png` overrides to bypass synthesis. |
| Game-feel metrics falsely penalize intentionally slow puzzle/stealth games | Express healthy bands in `invariants/feel.toml` per project/genre rather than hardcoding engine-wide thresholds. |

---

## 6. Verification Criteria

1. `aetheria bench agent --list` enumerates all 12 tasks and validates their starting snapshots/oracles offline in `< 5 s`.
2. Running the reference solution script for each benchmark task passes 12/12 oracles deterministically inside isolated worktrees.
3. `aetheria asset ingest` produces byte-identical sprite sheets, Sobel normal maps, normalized audio, collider bounds, and updated `assets/manifest.toml` across two consecutive runs on fixture inputs.
4. `verify.feel` emits deterministic `FeelReport` JSON (identical across repeated seeds) on both `games/crypt_roguelike` and `games/skybound_platformer`.
