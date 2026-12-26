//! Causal tick trace engine correlating ECS diffs, authoritative events,
//! physics events, and invariant violations across snapshots or windows.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{DiffMode, EntityId, diff_snapshots};
use aetheria_math::Tick;
use aetheria_physics::{PhysicsBackend, PhysicsEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SimError;
use crate::events::{InvariantViolation, SimEvent, TickPhase};
use crate::input::InputFrame;
use crate::runner::{SimRunner, SimWorld};
use crate::snapshot::SimSnapshot;

/// Configuration controlling causal tick trace extraction.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CausalTraceConfig {
    /// Maximum number of ECS diff entries retained when diffing snapshots (clamped to `>= 1`).
    pub max_entries: usize,
    /// Whether to include read-only physics events from the backend when available for `to_tick`.
    pub include_physics_events: bool,
}

impl Default for CausalTraceConfig {
    fn default() -> Self {
        Self {
            max_entries: 256,
            include_physics_events: true,
        }
    }
}

/// Authoritative simulation event annotated with tick attribution for causal tracing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CausalEventLink {
    /// Tick attributed to this event (`to_tick` of the traced window/step).
    pub tick: Tick,
    /// Tick phase in which this event was emitted.
    pub phase: TickPhase,
    /// Stable event kind tag (e.g., `"contact_started"`, `"damage_dealt"`).
    pub kind: String,
    /// Optional source entity.
    pub source_entity: Option<EntityId>,
    /// Optional target entity.
    pub target_entity: Option<EntityId>,
    /// Monotonic sequence number within the simulation run.
    pub seq: u64,
    /// Optional structured JSON payload string (empty string if unused).
    pub payload_json: String,
}

/// Per-entity structural change paired with linked event sequence numbers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CausalEntityDelta {
    /// Affected entity handle.
    pub entity_id: EntityId,
    /// Change classification: `"spawned"`, `"despawned"`, or `"modified"`.
    pub change_kind: String,
    /// Deterministically sorted list of modified component canonical names.
    pub changed_components: Vec<String>,
    /// Sorted deduplicated `seq` values of simulation/physics events referencing this entity.
    pub linked_event_seqs: Vec<u64>,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
enum CollisionEventKindSchema {
    ContactStarted,
    ContactActive,
    ContactStopped,
    SensorEntered,
    SensorExited,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Vec2Schema {
    x: f32,
    y: f32,
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct PhysicsEventSchema {
    entity_a: u64,
    entity_b: u64,
    kind: CollisionEventKindSchema,
    seq: u64,
    penetration_depth: f32,
    normal: Vec2Schema,
    total_impulse: f32,
}

/// Causal trace report correlating state transitions, events, physics, and invariants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TickTraceReport {
    /// Starting tick of the traced step or window.
    pub from_tick: Tick,
    /// Ending tick of the traced step or window.
    pub to_tick: Tick,
    /// Lowercase hex `BLAKE3` state hash at `from_tick`.
    pub hash_before: String,
    /// Lowercase hex `BLAKE3` state hash at `to_tick`.
    pub hash_after: String,
    /// Authoritative simulation events emitted during the traced step or window.
    pub events: Vec<CausalEventLink>,
    /// Physics events recorded by the backend for `to_tick` (when enabled and aligned).
    #[schemars(with = "Vec<PhysicsEventSchema>")]
    pub physics_events: Vec<PhysicsEvent>,
    /// Per-entity ECS structural changes linked with related event sequence numbers.
    pub entity_deltas: Vec<CausalEntityDelta>,
    /// Runtime invariant violations observed during the traced step or window.
    pub violations: Vec<InvariantViolation>,
    /// Number of raw ECS diff entries omitted due to `max_entries` truncation.
    pub omitted_deltas: usize,
    /// Concise deterministic one-line summary of the traced transition.
    pub summary: String,
}

/// Stateless causal tick trace builder over [`SimWorld`] and [`SimSnapshot`]s.
#[derive(Copy, Clone, Debug, Default)]
pub struct CausalTrace;

impl CausalTrace {
    /// Builds a [`TickTraceReport`] by diffing two [`SimSnapshot`]s and correlating
    /// authoritative [`SimEvent`]s, read-only [`PhysicsEvent`]s, and [`InvariantViolation`]s.
    pub fn trace_snapshots(
        sim: &SimWorld,
        snap_before: &SimSnapshot,
        snap_after: &SimSnapshot,
        events: &[SimEvent],
        violations: &[InvariantViolation],
        config: &CausalTraceConfig,
    ) -> Result<TickTraceReport, SimError> {
        let ecs_a = snap_before.decode_ecs_snapshot()?;
        let ecs_b = snap_after.decode_ecs_snapshot()?;
        let budget = config.max_entries.max(1);
        let world_diff = diff_snapshots(
            sim.world().registry(),
            &ecs_a,
            &ecs_b,
            DiffMode::Strict,
            Some(budget),
        )?;

        let event_tick = if snap_before.tick == snap_after.tick {
            snap_before.tick
        } else {
            snap_after.tick
        };

        let mut sorted_events: Vec<&SimEvent> = events.iter().collect();
        sorted_events.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));

        let mut causal_events = Vec::with_capacity(sorted_events.len());
        let mut links_by_entity: BTreeMap<EntityId, BTreeSet<u64>> = BTreeMap::new();

        for ev in sorted_events {
            if let Some(src) = ev.source_entity {
                links_by_entity.entry(src).or_default().insert(ev.seq);
            }
            if let Some(dst) = ev.target_entity {
                links_by_entity.entry(dst).or_default().insert(ev.seq);
            }
            causal_events.push(CausalEventLink {
                tick: event_tick,
                phase: ev.phase,
                kind: ev.kind.clone(),
                source_entity: ev.source_entity,
                target_entity: ev.target_entity,
                seq: ev.seq,
                payload_json: ev.payload_json.clone(),
            });
        }

        let physics_events: Vec<PhysicsEvent> = if config.include_physics_events
            && snap_after.tick == sim.tick()
            && snap_after.tick > snap_before.tick
        {
            let mut pe_list = sim.physics().events().to_vec();
            pe_list.sort_by_key(PhysicsEvent::sort_key);
            for pe in &pe_list {
                let ea = EntityId::new(pe.entity_a.index(), pe.entity_a.generation());
                let eb = EntityId::new(pe.entity_b.index(), pe.entity_b.generation());
                links_by_entity.entry(ea).or_default().insert(pe.seq);
                links_by_entity.entry(eb).or_default().insert(pe.seq);
            }
            pe_list
        } else {
            Vec::new()
        };

        let mut modified_components: BTreeMap<EntityId, BTreeSet<String>> = BTreeMap::new();
        for entry in world_diff.modified {
            modified_components
                .entry(entry.entity_id)
                .or_default()
                .insert(entry.component);
        }

        let mut entity_deltas = Vec::with_capacity(
            world_diff.spawned.len() + world_diff.despawned.len() + modified_components.len(),
        );

        for entity_id in world_diff.spawned {
            entity_deltas.push(CausalEntityDelta {
                entity_id,
                change_kind: "spawned".to_string(),
                changed_components: Vec::new(),
                linked_event_seqs: linked_seqs(&links_by_entity, entity_id),
            });
        }

        for entity_id in world_diff.despawned {
            entity_deltas.push(CausalEntityDelta {
                entity_id,
                change_kind: "despawned".to_string(),
                changed_components: Vec::new(),
                linked_event_seqs: linked_seqs(&links_by_entity, entity_id),
            });
        }

        for (entity_id, comps) in modified_components {
            entity_deltas.push(CausalEntityDelta {
                entity_id,
                change_kind: "modified".to_string(),
                changed_components: comps.into_iter().collect(),
                linked_event_seqs: linked_seqs(&links_by_entity, entity_id),
            });
        }

        entity_deltas.sort_by(|a, b| {
            a.entity_id
                .cmp(&b.entity_id)
                .then_with(|| a.change_kind.cmp(&b.change_kind))
        });

        let summary = format!(
            "tick {}->{}: {} events, {} physics, {} entity deltas, {} violations",
            snap_before.tick.as_u64(),
            snap_after.tick.as_u64(),
            causal_events.len(),
            physics_events.len(),
            entity_deltas.len(),
            violations.len(),
        );

        Ok(TickTraceReport {
            from_tick: snap_before.tick,
            to_tick: snap_after.tick,
            hash_before: snap_before.hash.to_hex(),
            hash_after: snap_after.hash.to_hex(),
            events: causal_events,
            physics_events,
            entity_deltas,
            violations: violations.to_vec(),
            omitted_deltas: world_diff.omitted_count,
            summary,
        })
    }

    /// Traces the window between two retained checkpoints (or the current tick) in `sim`.
    pub fn trace_window(
        sim: &SimWorld,
        from_tick: Tick,
        to_tick: Tick,
        events: &[SimEvent],
        violations: &[InvariantViolation],
        config: &CausalTraceConfig,
    ) -> Result<TickTraceReport, SimError> {
        let snap_before = sim.snapshot_for_diff(from_tick)?;
        let snap_after = sim.snapshot_for_diff(to_tick)?;
        Self::trace_snapshots(sim, &snap_before, &snap_after, events, violations, config)
    }

    /// Captures a snapshot before and after stepping `sim` with `inputs`, returning the step's trace.
    pub fn capture_step(
        sim: &mut SimWorld,
        inputs: &[InputFrame],
        config: &CausalTraceConfig,
    ) -> Result<TickTraceReport, SimError> {
        let snap_before = sim.capture_snapshot()?;
        let step = sim.step(inputs);
        let snap_after = sim.capture_snapshot()?;
        Self::trace_snapshots(
            sim,
            &snap_before,
            &snap_after,
            &step.events,
            &step.violations,
            config,
        )
    }
}

fn linked_seqs(
    links_by_entity: &BTreeMap<EntityId, BTreeSet<u64>>,
    entity_id: EntityId,
) -> Vec<u64> {
    links_by_entity
        .get(&entity_id)
        .map(|seqs| seqs.iter().copied().collect())
        .unwrap_or_default()
}
