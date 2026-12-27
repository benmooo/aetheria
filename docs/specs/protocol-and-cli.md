# Specification: Command Protocol, CLI & Error Taxonomy

- **Status:** Normative (Baseline v0.1)
- **Applies To:** `aetheria-protocol`, `aetheria-cli`, `aetheriad`, `rmcp` MCP server, `viewer/`
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0004](../adr/0004-agent-protocol-and-session-lifecycle.md)

Every command below is defined **once** in `aetheria-protocol` using `serde` + `schemars` 1.0 (JSON Schema 2020-12) and compiled into CLI subcommands (`aetheria <namespace> <cmd>`), JSON-RPC 2.0 methods (`<namespace>.<cmd>`), and `rmcp` MCP tools (`aetheria_<namespace>_<cmd>`).

---

## 1. Full Command Catalog (18 Namespaces, 57 Registered Commands)

> Note: The 10 core namespaces are tabled below; Horizon 4–7 extension namespaces (`audio`, `ui`, `asset`, `bench`, `net`, `build`, `profile`), plus `qa`, `pcg`, `scene`, and `verify.{feel,net_fuzz,bisect,branch_compare,auto_repair}`, together with the new `ui.inspect`, `scene.patch`, and `perceive.graph`, complete the 57-command catalog.

### `world` — Session & Time-as-an-API
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `world.load` | `mutate` | Yes | Load project, compile specs, run static checks, initialize tick 0. | `world_id`, `tick`, `hash`, `spec_hash`, `validation_report` |
| `world.unload` | `mutate` | Yes | Tear down session and release retained checkpoints. | `unloaded`, `world_id` |
| `world.status` | `read` | No | Return active session metadata, tick, hash, retained checkpoint range. | `world_id`, `tick`, `hash`, `checkpoints`, `entity_count` |
| `world.step` | `mutate` | Yes | Advance simulation by `n` ticks (default `1`) with optional `InputFrame`s. | `tick`, `hash`, `events[]`, `violations[]` |
| `world.run` | `mutate` | Yes | Execute bounded scenario (`seed`, `ticks`, `inputs`, `capture`). | `RunReport` |
| `world.rewind` | `mutate` | Yes | Seek deterministically to `target_tick` via nearest checkpoint + replay. | `tick`, `hash`, `restored_from_checkpoint`, `replayed_ticks` |
| `world.diff` | `read` | No | Structural diff between `tick_a` and `tick_b` (`display` or `strict` mode). | `WorldDiff` (`spawned`, `despawned`, `modified`, `omitted_count`) |
| `world.snapshot` | `export` | No | Write canonical `WorldSnapshot` (`*.snap.bin`) at current/requested tick. | `artifact_path`, `hash`, `bytes`, `schema_hash` |
| `world.trace` | `read` | No | Produce causal tick trace correlating ECS deltas, sim events, physics events, and invariant violations. | `world_id`, `report` (`TickTraceReport`) |
| `world.batch` | `mutate` | Yes | Execute a command sequence with optional `atomic` rollback and `dry_run` simulation. | `ok`, `dry_run`, `atomic`, `committed`, `rolled_back`, `executed_count`, `outcomes[]` |
| `world.query_filtered` | `read` | No | Token-efficient filtered ECS query using `WorldQueryFilter` (components, tags, 2D radius, HP bounds, limit cap `<= 256`). | `tick`, `total_matched`, `truncated`, `entities[]` |

### `entity` — ECS Inspection & Live Patching
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `entity.spawn` | `mutate` | Yes | Spawn entity from prefab with typed component overrides. | `entity_id`, `hash` |
| `entity.despawn` | `mutate` | Yes | Queue entity despawn via deferred `Commands` buffer. | `entity_id`, `hash` |
| `entity.query` | `read` | No | Paginated query by components, tags, or spatial AABB/circle (ID-sorted). | `entities[]`, `total_count`, `truncated`, `next_cursor` |
| `entity.inspect` | `read` | No | Return all canonical components and active flags for one `EntityId`. | `entity_id`, `prefab`, `components` |
| `entity.patch_component` | `mutate` | Yes | Apply schema-validated JSON patch to a component field (float-normalized). | `entity_id`, `component`, `previous`, `current`, `hash` |

### `spec` — Authoring & Schema Introspection
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `spec.validate` | `read` | No | Run schema, reference, budget, and reachability validation on project files. | `ok`, `diagnostics[]`, `spec_hash`, `elapsed_ms` |
| `spec.reload` | `mutate` | Yes | Recompile TOML specs & Behavior IR atomically at tick boundary. | `ok`, `spec_hash`, `changed_files[]`, `diagnostics[]` |
| `spec.schema` | `read` | No | Export JSON Schema 2020-12 for commands, TOML files, or ECS components. | `schemas` |
| `spec.guardrails` | `read` | No | Audit asset manifest budgets, PNG palette coherence, auto-colliders, and missing/orphan refs (`asset_bytes_b64`, `alpha_threshold`, `max_palette_distance_sq`, `check_orphans`). | `passed`, `diagnostics[]`, `auto_colliders`, `total_asset_bytes` |
| `spec.diff` | `read` | No | Diff two project spec revisions or hot-reload snapshots via `SpecHotReloader` and emit structured `SpecDiffReport`. | `changed_files[]`, `entries[]`, `total_changes`, `valid`, `diagnostics[]`, `before_hash`, `after_hash` |

### `script` — Tier-2 Wasmtime Component Management
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `script.list` | `read` | No | List loaded Tier-2 modules, `BLAKE3` hashes, fuel caps, and capabilities. | `modules[]` |
| `script.reload` | `admin` | Yes | Validate, stage, optional dry-run, and atomically swap `.wasm` module. | `module_id`, `old_hash`, `new_hash`, `diagnostics[]` |
| `script.inspect` | `read` | No | Return WIT imports/exports, capability diff, and last trap/fuel stats. | `module_id`, `capabilities[]`, `last_fuel_used`, `last_trap` |

### `replay` — Regression Traces
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `replay.record` | `export` | No | Export recorded sparse `InputScript` + checkpoint hashes to `.replay.json`. | `replay_path`, `total_ticks`, `final_hash` |
| `replay.verify` | `verify` | No | Replay `.replay.json` and assert checkpoints/final hash & invariants. | `passed`, `first_mismatch_tick`, `expected_hash`, `actual_hash`, `violations[]` |
| `replay.inspect` | `read` | No | Summarize metadata, duration, `spec_hash`, `script_hashes`, input density. | `metadata`, `input_count`, `checkpoint_count` |

### `verify` — Solvers, Invariants & Synthetic QA
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `verify.invariants` | `verify` | No | Evaluate invariant suite on current state or across a replay window. | `passed`, `violations[]`, `checked_ticks` |
| `verify.reachability` | `verify` | No | Run region-compressed BFS/A* key-lock & clearance solver on level(s). | `reachable`, `solution_path[]`, `unreached_targets[]`, `softlocks[]`, `clearance_issues[]` |
| `verify.playtest` | `verify` | No | Launch `rayon`-parallel synthetic bots (`scripted` / `fuzz` / `search`). | `job_id` or `sessions`, `win_rate`, `crash_clusters[]`, `minimized_repros[]` |
| `verify.minimize` | `verify` | No | Run `ddmin` delta debugging to shrink a failing `.replay.json`. | `repro_path`, `original_ticks`, `minimized_ticks`, `signature`, `attempts` |
| `verify.sweep` | `verify` | No | Run `rayon`-parallel Cartesian balance parameter sweep with Pareto ranking (`SweepConfig`). | `SweepReport` (`variants[]`, `recommendations[]`) |
| `verify.farm_shard` | `verify` | No | Execute one deterministic shard of a distributed headless bot farm (`FarmShardRequest`). | `FarmShardResult` (`worker_indices[]`, `sessions[]`, `shard_hash`) |
| `verify.farm_merge` | `verify` | No | Merge and integrity-check shards `0..total_shards` into a canonical `PlaytestReport`. | `PlaytestReport` |
| `verify.bisect` | `verify` | No | Logarithmic bisection locating the first invariant violation or hash divergence tick (`bisect_first_violation`). | `report` (`BisectReport`) |
| `verify.branch_compare` | `verify` | No | Fork two replay branches at a tick and compare hashes, events, and metric deltas (`compare_replay_branches`). | `report` (`ReplayBranchReport`) |
| `verify.auto_repair` | `mutate` | Yes (when `apply`) | Generate deterministic bounded `RepairProposal` candidates, dry-run and preflight-verify each, rank minimal passing repairs, and optionally apply the selected repair. | `report`, `applied`, `hash_before`, `hash_after` |

### `perceive` — Three-Tier Eyes
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `perceive.digest` | `read` | No | Emit Tier-0 semantic JSON digest (`full` or `delta`, ~200–800 tokens). | `SemanticDigest` |
| `perceive.frame` | `read` | No | Render Tier-1 CPU or Tier-2 `wgpu` annotated frame / contact sheet (PNG); supports `layer_mask` (defaults to `DEFAULT_DEBUG`), `include_png_base64`, `backend` (`"cpu"` \| `"wgpu"`, default `"cpu"`), and `postfx_preset` (`"crisp_debug"` \| `"studio_default"` \| `"cinematic_dungeon"`). | `artifact_path`, `legend`, `annotations[]`, `render_ms`, `backend_used`, `png_base64?` |
| `perceive.diff` | `read` | No | Compare rendered PNG against golden baseline (`channel_tolerance`). | `diff_pct`, `diff_pixel_count`, `changed_bbox`, `diff_artifact_path` |
| `perceive.graph` | `read` | No | Emit a token-budgeted `SemanticWorldGraph` with nodes and spatial, hierarchy, line-of-sight, reachability, and proximity edges. | `graph` (`nodes[]`, `edges[]`, `total_nodes`, `total_edges`, `omitted_nodes`, `omitted_edges`, `estimated_tokens`) |

### `slice` — Human Director Deliverables
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `slice.export` | `export` | No | Export standalone playable `wasm32` slice bundle or replay clip. | `bundle_path`, `manifest`, `viewer_url` |
| `slice.compare` | `export` | No | Generate side-by-side A/B variant comparison report & contact sheets. | `report_path`, `metric_deltas`, `contact_sheet_a`, `contact_sheet_b` |

### `studio` — Multi-Agent Worktree Governance
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `studio.audit_worktree` | `read` | No | Audit changed file paths against a `StudioRole` (`systems`, `level_design`, `balance`, `qa`) worktree contract and flag `schema_hash` escalations. | `WorktreeAuditReport` (`passed`, `allowed_files[]`, `forbidden_violations[]`, `escalations[]`, `required_gates[]`) |

### `qa` — Native Project QA & Modularity Audits
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `qa.audit` | `read` | No | Run native Project QA checks (file modularity `<= 600` LOC, simulation dependency boundaries, and unused workspace deps). | `ok`, `total_prod_files`, `files_over_limit[]`, `boundary_violations[]`, `unused_workspace_deps[]` |

### `ui` — Declarative UI Inspection
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `ui.validate` | `read` | No | Validate `ui/*.toml` layout bounds, i18n keys, focus graph, and gameplay safe-zone occlusion. | `ok`, `screens[]`, `diagnostics[]` |
| `ui.inspect` | `read` | No | Solve UI layout and inspect stateful `ScrollView`, `TextInput`, and `Slider` interactions deterministically. | `ok`, `screen_id`, `viewport`, `widget_bounds[]`, `draw_command_count`, `interactive_widgets[]`, `diagnostics[]` |

### `scene` — Semantic Scene Patching
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `scene.patch` | `mutate` | Yes | Apply atomic prefab spawn, reparent, transform, and component patches with deterministic dry-run diff preview and invariant preflight rollback. | `world_id`, `applied`, `dry_run`, `rolled_back`, `operations_applied`, `spawned_entities[]`, `touched_entities[]`, `reparented[]`, `diff`, `preflight`, `hash_before`, `hash_after` |

### `pcg` — Deterministic PCG
| Command | Cap | Mutates | Summary | Key Return Fields |
| :--- | :--- | :--- | :--- | :--- |
| `pcg.generate` | `read` | No | Generate deterministic `wfc_2d` (Wave Function Collapse) or `bsp_dungeon` (BSP rooms/corridors) layouts with 4-neighbor BFS reachability verification. | `algorithm`, `seed`, `width`, `height`, `tiles[]`, `walkable[]`, `solved`, `rooms[]`, `corridors[]`, `entry`, `exit`, `reachability`, `hash`, `metadata` |

---

## 2. Wire Envelopes (JSON-RPC 2.0)

### Request
```json
{
  "jsonrpc": "2.0",
  "id": 42,
  "method": "world.step",
  "params": {
    "world_id": "w_01j8x",
    "ticks": 10,
    "inputs": []
  }
}
```

### Success Response
```json
{
  "jsonrpc": "2.0",
  "id": 42,
  "result": {
    "tick": 10,
    "hash": "9f2a84c1...",
    "events": [],
    "violations": []
  }
}
```

### Streaming Notification (`aetheria/event`)
```json
{
  "jsonrpc": "2.0",
  "method": "aetheria/event",
  "params": {
    "world_id": "w_01j8x",
    "kind": "verify_progress",
    "completed": 120,
    "total": 500,
    "clusters_found": 1
  }
}
```

---

## 3. CLI Conventions & Exit Codes

```text
aetheria [--project <DIR>] [--json] [--quiet] <namespace> <command> [flags...]
aetheria daemon [--socket <PATH>] [--http 127.0.0.1:7420] [--allow-remote] [--idle-ttl <SECS>]
aetheria mcp [--stdio | --http <ADDR>] [--project <DIR>] [--capabilities <LIST>]
aetheria slice export --output <DIR> [--level <ID>] [--seed <U64>] [--wasm <PATH>]
aetheria studio audit-worktree --role <ROLE> --files <CSV>
aetheria ui inspect [--screen-toml <TOML>] [--viewport-w <PX>] [--viewport-h <PX>] [--params <JSON>]
aetheria pcg generate --algorithm bsp_dungeon|wfc_2d [--seed <U64>] [--width <W>] [--height <H>] [--params <JSON>]
aetheria verify bisect [--params <JSON>]
aetheria verify branch_compare [--params <JSON>]
aetheria verify auto_repair --params '{"world_id":"..."}'
aetheria perceive graph --params '{"world_id":"..."}'
aetheria call verify.auto_repair --params '{"world_id":"..."}'
aetheria call scene.patch --params <JSON>
aetheria build [--profile release|dev] [--target web|macos|linux|windows]
```

- `aetheria build` packages a clean release bundle and embeds a deterministic content-addressed `assets.apkg` alongside the project files, WASM runtime, and `release_manifest.json` (with WASM gzip budget enforcement).
- `aetheria build --target macos|linux|windows` emits deterministic `launcher.sh` / `launcher.cmd` desktop launch artifacts; `scripts/verify_desktop_bundle.mjs` smoke-verifies the desktop bundle (`assets.apkg` and `release_manifest.json`).

- Loopback HTTP daemon (`--http`) serves `GET /health` (`{"ok":true,"sessions":N}`), `OPTIONS /rpc` (CORS preflight), and `POST /rpc` (JSON-RPC 2.0) on a single-writer `LocalSet`; non-loopback binds are refused unless `--allow-remote` is explicitly supplied ([ADR-0004 §5](../adr/0004-agent-protocol-and-session-lifecycle.md)).
- `aetheria slice export` writes a self-contained browser-runnable bundle (`index.html`, `manifest.json`, `replay.json`, and `aetheria_wasm.wasm` when available).

- `--json` emits **single canonical JSON object** on `stdout` (zero ANSI colors, zero logs). All diagnostics/logs go strictly to `stderr`.
- **CLI Exit Codes:**

| Exit Code | Meaning |
| :--- | :--- |
| `0` | Success (command completed, validation passed, invariants passed, hashes matched) |
| `1` | Internal / runtime / I/O / protocol error |
| `2` | Spec / schema / patch validation error |
| `3` | Invariant violation, reachability failure, or synthetic verification failure |
| `4` | Determinism hash mismatch (`replay.verify` / `aetheria-determinism-check`) |
| `5` | Capability, sandbox, or path-escape security violation |

---

## 4. Standard `ERR_*` Error Taxonomy

| Code | JSON-RPC Code | Exit | Retryable | Description |
| :--- | :--- | :--- | :--- | :--- |
| `ERR_INTERNAL` | `-32603` | `1` | No | Unexpected engine error |
| `ERR_INVALID_PARAMS` | `-32602` | `1` | No | Malformed request payload or missing required argument |
| `ERR_UNKNOWN_WORLD` | `-32001` | `1` | No | `world_id` not found or expired |
| `ERR_WORLD_BUSY` | `-32002` | `1` | Yes | World writer lock held by another mutating command |
| `ERR_CHECKPOINT_EVICTED` | `-32003` | `1` | No | Requested `rewind` tick older than oldest retained checkpoint |
| `ERR_SPEC_VALIDATION` | `-32010` | `2` | No | TOML syntax, schema, reference, or budget error |
| `ERR_PREFAB_CYCLE` | `-32011` | `2` | No | Cyclic `extends` chain in prefabs |
| `ERR_SCHEMA_MISMATCH` | `-32012` | `2` | No | `WorldSnapshot` `schema_hash` or component schema mismatch |
| `ERR_INVALID_PATCH` | `-32013` | `2` | No | `entity.patch_component` rejected invalid field/type/non-finite float |
| `ERR_SNAPSHOT_CORRUPT` | `-32014` | `2` | No | Snapshot magic/version invalid or `BLAKE3` MAC failed |
| `ERR_INVARIANT_FAILED` | `-32020` | `3` | No | One or more `error`/`fatal` invariants failed |
| `ERR_UNREACHABLE_LEVEL` | `-32021` | `3` | No | Static reachability or key-lock solver failed |
| `ERR_SOLVER_LIMIT` | `-32022` | `3` | No | Solver exceeded `max_expanded_states` ceiling |
| `ERR_SCRIPT_TRAP` | `-32023` | `3` | No | Tier-2 Wasm guest trapped or exhausted fuel |
| `ERR_GOLDEN_DIFF` | `-32024` | `3` | No | Visual diff exceeded `max_diff_pct` threshold |
| `ERR_HASH_MISMATCH` | `-32030` | `4` | No | Replay/cross-platform `BLAKE3` state hash diverged |
| `ERR_PATH_ESCAPE` | `-32040` | `5` | No | Path attempted `..` traversal or symlink escape outside project root |
| `ERR_CAPABILITY_DENIED` | `-32041` | `5` | No | Client or Tier-2 script lacked required capability |

### Rubric v4 Live-Loop CLI Additions

- **`aetheria daemon --watch`** — Runs `aetheriad` with `SpecWatcher` polling/monitoring project TOML files, computing `SpecDiffReport` via `SpecHotReloader`, validating atomically, and live-reloading valid changes into active sessions.
- **`aetheria bench mcp-eval`** — Executes `McpAgentEvalHarness` (`run_mcp_agent_eval`) over `aetheria mcp` stdio/JSON-RPC using either the deterministic replayable `ScriptedDeterministicDriver` or optional `HttpLlmDriver`, emitting `McpEvalReport` (`pass_at_1`, `pass_rate`, `total_retries`, `total_tokens`, per-task turns).

### Rubric v5 Authoring & Root-Cause CLI Additions

- **`.apkg` AssetPack** — Deterministic content-addressed `AssetPack` (`.apkg`) with `AssetServer` / `AssetHandle` hot-reload invalidation in `aetheria-spec`; `aetheria build` embeds `assets.apkg` in packaged bundles and `scripts/verify_web_bundle_boot.mjs` instantiates the packaged WASM and calls `aetheria_step` as a headless boot smoke check.
- **Deterministic PCG** — `pcg.generate` exposes `Wfc2D` (`--algorithm wfc_2d`) and `BspDungeonGenerator` (`--algorithm bsp_dungeon`) with 4-neighbor BFS reachability verification across protocol and CLI.
- **Semantic scene patching** — `scene.patch` (`ScenePatchParams` / `ScenePatchResult`) applies atomic spawn/reparent/transform/component operations with `dry_run` diff preview and invariant preflight rollback; invoke generically via `aetheria call scene.patch --params <JSON>`.
- **Autonomous root-cause MCP tools** — `verify.bisect` (`bisect_first_violation`) locates the first invariant violation or hash divergence tick, and `verify.branch_compare` (`compare_replay_branches`) diffs counterfactual replay branches (`aetheria verify bisect` / `aetheria verify branch_compare`).
- **Interactive UI inspection** — `ui.inspect` solves layout and steps stateful `ScrollView`, `TextInput`, and `Slider` actions deterministically (`aetheria ui inspect`).
- **Replay compression** — Lossless `ReplayDeltaCodec` (`encode_replay_delta` / `decode_replay_delta`) in `aetheria-sim` for compact delta-encoded replay artifacts.

### Rubric v6 Runtime & AI-Authoring CLI Additions

- **Semantic world graph** — `perceive.graph` (`aetheria perceive graph --params '{"world_id":"..."}'`) returns a deterministic, token-budgeted `SemanticWorldGraph` (`nodes[]`, `edges[]`, `total_nodes`, `total_edges`, `omitted_nodes`, `omitted_edges`, `estimated_tokens`) with spatial, hierarchy, line-of-sight, reachability, and proximity edges.
- **Autonomous repair** — `verify.auto_repair` (`aetheria verify auto_repair --params '{"world_id":"..."}'` or `aetheria call verify.auto_repair --params <JSON>`) generates deterministic bounded `RepairProposal` candidates, dry-runs and preflight-verifies each, ranks minimal passing repairs, and optionally applies the selected repair (`report`, `applied`, `hash_before`, `hash_after`).
- **Desktop launcher & smoke verification** — `aetheria build --target macos|linux|windows` emits deterministic `launcher.sh` / `launcher.cmd` artifacts, and `scripts/verify_desktop_bundle.mjs` verifies the packaged desktop bundle (`assets.apkg` and `release_manifest.json`). Pair with `scripts/verify_web_bundle_boot.mjs` for the turnkey web bundle boot smoke.
- **In-WASM `.apkg` loading** — The packaged WASM runtime exports `aetheria_load_apkg`, wired through `runtime.js` in `build_package.rs` and exercised by `scripts/verify_web_bundle_boot.mjs` under the WASM gzip budget.

Every diagnostic entry returned in `error.diagnostics[]` or `spec.validate` follows this exact shape:

```json
{
  "file": "levels/floor_01_hub.toml",
  "line": 18,
  "column": 4,
  "rule_id": "unknown_legend_glyph",
  "severity": "error",
  "message": "Glyph 'Z' is not defined in [legend].",
  "fix_hint": "Add '\"Z\" = \"<prefab_or_tile>\"' under [legend] or replace 'Z' in layout."
}
```
