# ADR-0004: Agent Protocol, Session Lifecycle & Transport Hygiene

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** Aetheria exposes every authoring, simulation, perception, and verification action to coding agents, CI pipelines, and the human Director Console. Having separate hand-written schemas for CLI flags, daemon RPCs, and MCP tools guarantees contract drift.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0002](0002-determinism-and-snapshotting.md) · [Protocol & CLI Spec](../specs/protocol-and-cli.md)

---

## 1. Decision: Single Typed Command Registry (`aetheria-protocol`)

Every command and query is defined **once** in `aetheria-protocol` as a strongly typed Rust struct deriving:

- `serde::Serialize` + `serde::Deserialize`
- `schemars::JsonSchema` (**`schemars` 1.0**, emitting **JSON Schema 2020-12**)
- Command metadata (`namespace`, `name`, `required_capability`, `mutates_world`, `summary`)

Three transport surfaces compile directly from this single registry inside `aetheria-cli`:

| Surface | Transport | Primary Consumer |
| :--- | :--- | :--- |
| **`aetheria` CLI** | Direct invocation (`clap`), JSON or human-readable output, typed exit codes | Humans, shell scripts, CI pipelines |
| **`aetheriad` Daemon** | JSON-RPC 2.0 over Unix domain socket (`~/.aetheria/run.sock` or `.aetheria/daemon.sock`), WebSocket, or Streamable HTTP | Persistent local loops, Director Console (`viewer/`), multi-step agent sessions |
| **`rmcp` MCP Server** | `transport-io` (local stdio) and `transport-streamable-http-server` (HTTP POST + SSE with `Mcp-Session-Id`) | Coding agents (Claude Code, Cursor, Codex, etc.) |

---

## 2. World & Session Lifecycle

`aetheriad` manages one or more isolated simulation sessions keyed by opaque `world_id` strings:

1. **`world.load`:** Validates the project root, compiles TOML specs & Behavior IR, runs static checks, instantiates the simulation at `tick = 0`, and returns `{ world_id, tick, hash, warnings, validation_report }`.
2. **Concurrency model (Single-Writer / Snapshot-Readers):**
   - Each `world_id` owns a **single mutable writer lock** for mutating commands (`world.step`, `world.run`, `world.rewind`, `entity.spawn`, `entity.despawn`, `entity.patch_component`, `spec.reload`, `script.reload`).
   - Read-only commands (`world.status`, `world.diff`, `entity.query`, `entity.inspect`, `perceive.digest`, `perceive.frame`, `verify.invariants`) operate lock-free against the latest published immutable `Arc<WorldSnapshot>` or a requested retained checkpoint tick.
   - `verify.playtest` and `verify.minimize` clone an immutable seed/snapshot into isolated `rayon` worker threads so the interactive daemon remains responsive.
3. **Long-running job cancellation:** Commands returning a `job_id` (such as large `verify.playtest` sweeps or `verify.minimize`) support cooperative cancellation via `CancellationToken` (`$/cancelRequest` in JSON-RPC / MCP abort / `SIGINT` in CLI) and emit deterministic partial results when cancelled cleanly.
4. **Idle TTL & graceful teardown:** Sessions carry a configurable `idle_ttl_secs` (default `1800` s in daemon mode; `0` = explicit `world.unload` only). Graceful shutdown flushes pending logs, cancels background jobs, unlinks stale Unix sockets, and exits `0`.

---

## 3. Wire Envelope & Streaming Notifications

### JSON-RPC 2.0
- Standard `jsonrpc: "2.0"`, `id`, `method: "<namespace>.<command>"`, `params`, `result` / `error`.
- Streaming notifications use method `aetheria/event` (progress ticks, invariant violations, hot-reload status, Director Console state-hash updates).
- WebSocket clients (`viewer/`) subscribe to specific `world_id` streams with `world.subscribe` / `world.unsubscribe`.

### MCP (`rmcp`)
- Each command maps to an MCP tool named `aetheria_<namespace>_<command>` (or dotted alias where client-supported) with auto-generated `schemars` 1.0 `inputSchema`.
- Read-only artifacts (Tier-0 digests, JSON Schemas, validation diagnostics, replay manifests) are also exposed as MCP resources (`aetheria://worlds/{world_id}/digest`, `aetheria://schemas/{name}`).
- Long-running tools honor MCP `progressToken` notifications.

---

## 4. Machine-Readable Error Taxonomy & Agent Repair Hints

Errors are structured for autonomous agent recovery — never bare prose strings:

```json
{
  "code": "ERR_SPEC_VALIDATION",
  "jsonrpc_code": -32010,
  "cli_exit_code": 2,
  "message": "Loot table 'common_chest' weights sum to 9500 (expected 10000).",
  "retryable": false,
  "diagnostics": [
    {
      "file": "tables/loot.toml",
      "line": 14,
      "column": 1,
      "rule_id": "loot_weights_sum_10000",
      "severity": "error",
      "message": "sum(weight_bp) = 9500, expected 10000",
      "fix_hint": "Add 500 bp across entries in [loot.common_chest] so total equals 10000."
    }
  ]
}
```

Full `ERR_*` table and CLI exit code mapping live in [Protocol & CLI Spec](../specs/protocol-and-cli.md).

---

## 5. Security, Path Sandboxing & Clean `stdio` Hygiene

1. **Project-root path canonicalization:** Every filesystem path passed to commands (`world.load`, `spec.validate`, `perceive.frame` output, `slice.export`) is canonicalized via `std::fs::canonicalize` (or parent-directory canonicalization for new files) and verified to stay strictly within the authorized project root or designated artifact directory. Path traversal (`..`) and escaping symlinks fail immediately with `ERR_PATH_ESCAPE`.
2. **Capability scopes:** Connections declare or are assigned scopes (`read`, `mutate`, `verify`, `export`, `admin`). A read-only Director Console link or QA viewer cannot invoke `entity.patch_component` or `script.reload`.
3. **Network binding default:** `aetheriad` binds exclusively to a **Unix domain socket** or **`127.0.0.1` loopback** by default (`0600` socket permissions). Non-loopback HTTP/WebSocket exposure requires explicit opt-in and a bearer token.
4. **Mandatory clean `stdio` rule:** When running in MCP `transport-io` or CLI `--json` mode, **`stdout` is exclusively reserved for protocol JSON frames**. All `tracing` logs, warnings, panics, and progress banners **must** route to `stderr` (or a rotating log file under `.aetheria/logs/`). Violating this rule breaks MCP framing.

---

## 6. Token-Budget Pagination Contract

Queries that can return unbounded sets (`entity.query`, `world.diff`, `spec.validate`, `verify.invariants`) enforce deterministic pagination and budget caps:

- Request parameters: `limit` (default `50`, max `500`), optional opaque `cursor`, optional `max_tokens` soft budget.
- Items are **always** sorted deterministically (by `EntityId`, `(file, line, column, rule_id)`, or `(tick, sequence)`) before slicing, ensuring stable cursors across runs.
- Response always includes `total_count`, `returned_count`, `truncated: bool`, and `next_cursor` (when truncated).

---

## 7. Consequences, Risks & Mitigations

### Positive Consequences
- Adding a command struct once updates CLI, daemon, MCP tools, and documentation schema simultaneously.
- Coding agents receive exact `file:line`, `rule_id`, and `fix_hint` payloads instead of fragile regex-parsed text.
- Clean `stdio` hygiene prevents subtle MCP framing corruptions across IDEs and agent harnesses.

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Accidental `println!` corrupts MCP stdio framing | Enforce `clippy::print_stdout` warn/deny in daemon/MCP crates; CI runs an end-to-end stdio JSON-RPC framing test. |
| Large `world.diff` or `entity.query` blows agent context window | Mandatory server-side `limit`, `max_tokens`, and `omitted_count` defaults. |
| Slow `verify.playtest` blocks interactive queries | Isolate bot sweeps on cloned snapshots inside `rayon` pool with cooperative cancellation. |

---

## 8. Verification Criteria

1. `aetheria spec schema` exports valid JSON Schema 2020-12 documents for all registered commands and verifies parity with `rmcp` tool schemas.
2. Integration test starts `aetheria mcp` over `stdio`, sends `initialize` + `tools/list` + `world.load` + `world.step`, and verifies every byte on `stdout` is valid JSON-RPC/MCP framing while `tracing` logs emit strictly to `stderr`.
3. Security test confirms `../` and symlink-escape paths fail with `ERR_PATH_ESCAPE` and unauthorized mutations fail with `ERR_CAPABILITY_DENIED`.
4. Pagination test confirms `entity.query` yields identical page sequences across repeated runs with identical `limit`/`cursor`.
