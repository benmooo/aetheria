# ADR-0007: ECS Memory Model, `EntityId` Recycling & Schema Evolution

- **Status:** Accepted
- **Date:** 2026-12-21
- **Context:** `aetheria-ecs` is a custom deterministic ECS built specifically for snapshotting, structural diffing, schema reflection, and strict ID-sorted iteration. Before implementing `AKA-172`, its storage strategy, entity ID recycling policy, stable type identity, and schema hashing must be unambiguously specified.
- **Related:** [RFC-0001](../rfc/0001-aetheria-architecture.md) · [ADR-0001](0001-tech-stack.md) · [ADR-0002](0002-determinism-and-snapshotting.md)

---

## 1. Decision: Deterministic Sparse-Set Storage (Horizon 1)

| Option | Strengths | Weaknesses / Decision |
| :--- | :--- | :--- |
| **Sparse-Set dense columns (Chosen)** | `O(1)` lookup, insert, and remove; zero archetype table churn when adding transient tags/status effects (common in roguelikes); trivial per-component snapshot export; simple, auditable implementation (~800–1,200 LoC). | Slightly lower cache locality than archetypes for 100k+ uniform entities — irrelevant at Horizon 1 scale (`200–2,000` active entities). |
| **Archetype tables** | Best sequential SIMD scan throughput at 50k–1M entities. | Swap-remove breaks insertion/ID order unless sorted; moving components across archetypes adds complexity for snapshotting, diffing, and hot status tags. |
| **Hash-backed component maps** | Minimal boilerplate. | Poor cache locality and ordering hazards unless using `BTreeMap` (`O(log n)` per access). |

**Evolution seam:** Public query traits (`Query`, `WorldView`) abstract over storage layout so an archetype/chunk backend can replace Sparse-Set internals in Horizon 2+ if benchmark entity counts exceed ~50,000.

---

## 2. `EntityId` Layout & Deterministic Free-List Recycling

```rust
#[repr(C)]
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct EntityId {
    pub index: u32, // slot index into sparse arrays
    pub gen: u32,   // generation counter; 0 is reserved as INVALID/SENTINEL
}
```

- **Canonical sort order:** Lexicographical `(index, gen)` ascending.
- **Live entity cap:** Configurable per project (default `65_536` slots in Horizon 1; prevents runaway spawn loops from exhausting memory).
- **Generation overflow:** Saturating / wrapping check — if a slot's `gen` reaches `u32::MAX`, the slot is permanently retired rather than aliasing an old handle.
- **Deterministic min-index recycling:** Freed indices are pushed into a **min-heap (`BinaryHeap<Reverse<u32>>`)** and reused lowest-index-first.
  - Keeps sparse arrays compact.
  - Guarantees identical `EntityId` assignment regardless of hash-table or allocator behavior.
  - Note: Both `generations: Vec<u32>` and `free_list` state are serialized in every `WorldSnapshot` so `world.rewind` never diverges on future spawns.

---

## 3. Canonical Iteration & Query Semantics

- Component columns store `(sparse: Vec<Option<u32>>, dense_entities: Vec<EntityId>, dense_values: Vec<T>)`.
- Fast mutation removes via swap-remove inside `dense_*` (updating `sparse`), keeping remove `O(1)`.
- **Deterministic iteration guarantee:** Any query iterator or snapshot serializer **must** yield entities in ascending `EntityId(index, gen)` order (either via a lazily maintained `sorted_dirty` sorted dense layout on read/snapshot, or deterministic sorting of matched `EntityId` keys). No system may observe internal swap-remove order.
- **Sequential mutation DAG:** All write phases execute sequentially in fixed topological order defined by `aetheria-sim` ([RFC-0001 §5.1](../rfc/0001-aetheria-architecture.md)).

---

## 4. Deterministic `ComponentTypeId` (No `std::any::TypeId`)

Rust's `std::any::TypeId` is explicitly unstable across compiler versions, targets, and crate refactors. Persistence, hashing, and diffing **never** use `std::any::TypeId`:

```text
ComponentTypeId(u32) = u32::from_le_bytes(
    blake3(b"aetheria:comp:v1:" || canonical_name.as_bytes())[0..4]
)
```

- Example canonical names: `"core.transform2d"`, `"core.velocity"`, `"combat.health"`, `"roguelike.door"`.
- Component registration asserts uniqueness at startup and **panics immediately on hash collision** (and CI verifies zero collisions across all registered components).
- `std::any::TypeId` may only be used as an internal in-memory lookup index mapping Rust generics `world.get::<T>(id)` → `ComponentTypeId` inside a single running process.

---

## 5. Deferred Structural `Commands` Buffer

To preserve Rust aliasing rules and eliminate mid-loop iteration hazards:

- Systems queue structural mutations (`Spawn`, `Despawn`, `InsertComponent`, `RemoveComponent`) into a per-phase `CommandBuffer`.
- Buffers flush at explicit tick-phase boundaries in deterministic `(phase_order, submission_seq)` order.
- Spawning inside a system returns a reserved `EntityId` immediately (allocated from the deterministic min-heap) so follow-up component attachments in the same buffer reference a valid handle.

---

## 6. Reflection Registry & `schema_hash`

Every registered component populates a `ComponentMeta` descriptor in `SchemaRegistry`:

| Field | Purpose |
| :--- | :--- |
| `type_id: ComponentTypeId` | Stable deterministic `u32` wire/snapshot key |
| `canonical_name: &'static str` | Human/TOML/JSON name (`"combat.health"`) |
| `json_schema: schemars::Schema` | Auto-generated JSON Schema 2020-12 for TOML validation, MCP tools, and Director Console knobs |
| `serialize_postcard` / `deserialize_postcard` | Type-erased canonical binary snapshot hooks |
| `to_canonical_json` | Sorted-key JSON export for Tier-0 digests and diffs |
| `apply_json_patch` | Validated patcher backing `entity.patch_component` (validates against schema & normalizes floats) |
| `diff_values` | Field-level structural diff emitter (`{ path, from, to }`) |

### `schema_hash`
```text
schema_hash = blake3(sorted [(ComponentTypeId_le, canonical_json_schema_utf8), ...])
```
Embedded in every `WorldSnapshot` header ([ADR-0002](0002-determinism-and-snapshotting.md)). Loading a snapshot compiled against an incompatible component layout fails immediately with `ERR_SCHEMA_MISMATCH` rather than corrupting memory.

---

## 7. Consequences, Risks & Mitigations

### Positive Consequences
- Tiny, predictable, auditable ECS codebase fitting Horizon 1 velocity.
- Complete elimination of `std::any::TypeId` drift across compiler versions and platforms.
- Every registered component automatically supports TOML loading, JSON Schema export, MCP patching, `postcard` snapshotting, and structural tick diffing.

### Risks & Mitigations
| Risk | Mitigation |
| :--- | :--- |
| Re-sorting dense columns on every query slows hot loops | Keep columns sorted lazily (`dirty` flag) or maintain sorted order when mutation rate is low; benchmark `≥ 10,000 ticks/sec` target. |
| 32-bit `ComponentTypeId` birthday collision at huge scale | Panic deterministically on collision during registration; rename component or upgrade to `u64` in format v2 if ever approaching >10,000 components. |
| `entity.patch_component` bypasses gameplay invariants | Validate JSON against `ComponentMeta::json_schema`, normalize floats, and re-run `InvariantCheck` (or mark dirty for next tick). |

---

## 8. Verification Criteria

1. Unit tests verify `EntityId` generation invalidates stale handles, recycles lowest index first, and matches identically after `WorldSnapshot` restore.
2. Unit tests verify query iteration order is strictly ascending `EntityId` even after interleaved spawns, despawns, and component removals.
3. Registration test confirms duplicate `ComponentTypeId` triggers an immediate panic and `schema_hash` changes whenever any component field or type changes.
4. `entity.patch_component` rejects invalid types, unknown fields, and non-finite floats with `ERR_SCHEMA_MISMATCH` / `ERR_INVALID_PATCH`.
