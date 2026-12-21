//! Tier-0 semantic JSON digest with deterministic priority-ranked spatial culling (`AKA-173`).

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{EntityId, World};
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use aetheria_sim::{InvariantViolation, Severity, SimEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::draw_list::{json_f32, json_string_vec, read_component_json};

/// Default focus culling radius (`12 * 16 = 192.0` world units per ADR-0005 §3).
pub const DEFAULT_FOCUS_RADIUS: f32 = 12.0 * 16.0;

/// Digest emission mode.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum DigestMode {
    /// Full snapshot view at the current tick.
    Full,
    /// Incremental delta view relative to `since_tick`.
    Delta {
        /// Reference tick for delta comparison.
        since_tick: Tick,
    },
}

/// Configuration controlling spatial culling and LLM token budgets.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DigestConfig {
    /// Soft target token budget (default `600`, targeting ~200–800 tokens).
    pub max_tokens: usize,
    /// Radius around player/focus for nearby entities (default `192.0` units).
    pub focus_radius: f32,
    /// Include static wall/floor entities when `true` (default `false`).
    pub include_static: bool,
}

impl Default for DigestConfig {
    fn default() -> Self {
        Self {
            max_tokens: 600,
            focus_radius: DEFAULT_FOCUS_RADIUS,
            include_static: false,
        }
    }
}

/// Compact semantic representation of a single entity using explicit unit suffixes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntityDigest {
    /// Compact label (`"e<index>"`).
    pub id: String,
    /// Full versioned entity handle.
    pub entity: EntityId,
    /// Deterministic priority tier (`0` = player, `1` = violation, `2` = projectile/colliding, `3` = enemy/interactive, `4` = other, `5` = static).
    pub priority: u8,
    /// Optional prefab ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefab: Option<String>,
    /// Semantic tags.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tags: Vec<String>,
    /// World X coordinate (Y-down).
    pub x: f32,
    /// World Y coordinate (Y-down).
    pub y: f32,
    /// Velocity X (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vx: Option<f32>,
    /// Velocity Y (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vy: Option<f32>,
    /// Health in basis points (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hp_bp: Option<i64>,
    /// Max health in basis points (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_hp_bp: Option<i64>,
    /// Active cooldown counters in discrete ticks (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooldowns_ticks: Option<BTreeMap<String, u32>>,
    /// AI brain state label (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_state: Option<String>,
    /// Squared distance from focus point (when available).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dist_sq: Option<f32>,
}

/// Compact representation of an active runtime invariant violation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViolationDigest {
    /// Rule ID.
    pub rule_id: String,
    /// Severity level.
    pub severity: Severity,
    /// Compact entity labels implicated in this violation.
    pub entities: Vec<String>,
    /// Explanation.
    pub detail: String,
}

/// Compact representation of a tick event.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EventDigest {
    /// Event kind string.
    pub kind: String,
    /// Optional source entity short label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Optional target entity short label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Tier-0 semantic JSON digest targeting ~200–800 tokens by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticDigest {
    /// Emission mode (`Full` or `Delta`).
    pub mode: DigestMode,
    /// Simulation tick represented.
    pub tick: Tick,
    /// `BLAKE3` state hash for this tick.
    pub state_hash: String,
    /// Active player summary (when present).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<EntityDigest>,
    /// Priority-culled nearby entities.
    pub nearby_entities: Vec<EntityDigest>,
    /// Events observed during this tick (truncated if over token budget).
    pub events_this_tick: Vec<EventDigest>,
    /// Active invariant violations.
    pub violations: Vec<ViolationDigest>,
    /// Number of entities omitted due to spatial/static culling or token budget.
    pub omitted_entities: usize,
    /// Number of events omitted due to token budget.
    pub omitted_events: usize,
    /// Deterministic estimated token count (`ceil(json_bytes / 4)`).
    pub estimated_tokens: usize,
}

/// Deterministic rough token estimator (`ceil(bytes / 4)`).
#[inline]
pub fn estimate_tokens(json_str: &str) -> usize {
    json_str.len().div_ceil(4)
}

fn json_i64(val: &Value, key: &str) -> Option<i64> {
    val.get(key).and_then(Value::as_i64)
}

fn extract_cooldowns(val: &Value) -> Option<BTreeMap<String, u32>> {
    let map = val.as_object()?;
    let mut out = BTreeMap::new();
    for (k, v) in map {
        if let Some(ticks) = v.as_u64() {
            out.insert(k.clone(), ticks as u32);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Builds a priority-ranked, token-budgeted Tier-0 [`SemanticDigest`] from an immutable [`World`].
pub fn build_semantic_digest(
    world: &World,
    state_hash: StateHash,
    events: &[SimEvent],
    violations: &[InvariantViolation],
    mode: DigestMode,
    config: &DigestConfig,
) -> SemanticDigest {
    let mut violated_entities: BTreeSet<EntityId> = BTreeSet::new();
    let violation_digests: Vec<ViolationDigest> = violations
        .iter()
        .map(|v| {
            for &eid in &v.entities {
                violated_entities.insert(eid);
            }
            ViolationDigest {
                rule_id: v.rule_id.clone(),
                severity: v.severity,
                entities: v.entities.iter().map(|e| e.short_label()).collect(),
                detail: v.detail.clone(),
            }
        })
        .collect();

    let mut colliding_entities: BTreeSet<EntityId> = BTreeSet::new();
    for ev in events {
        if ev.kind.contains("contact")
            || ev.kind.contains("collision")
            || ev.kind.contains("sensor")
        {
            if let Some(s) = ev.source_entity {
                colliding_entities.insert(s);
            }
            if let Some(t) = ev.target_entity {
                colliding_entities.insert(t);
            }
        }
    }

    // First pass: collect raw entity records and locate focus (active player).
    struct RawRecord {
        digest: EntityDigest,
        is_player: bool,
        is_static: bool,
        is_projectile: bool,
        is_interactive: bool,
        is_enemy: bool,
    }

    let mut records: Vec<RawRecord> = Vec::new();
    let mut focus: Option<(f32, f32)> = None;

    for eid in world.alive_entities() {
        let Some(tf) = read_component_json(world, eid, "core.transform2d") else {
            continue;
        };
        let (Some(x), Some(y)) = (json_f32(&tf, "x"), json_f32(&tf, "y")) else {
            continue;
        };
        let tags = read_component_json(world, eid, "core.tags")
            .map(|v| json_string_vec(&v))
            .unwrap_or_default();
        let prefab = read_component_json(world, eid, "core.prefab_ref").and_then(|v| {
            v.get("prefab_id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        });
        let vel = read_component_json(world, eid, "core.velocity");
        let vx = vel.as_ref().and_then(|v| json_f32(v, "vx"));
        let vy = vel.as_ref().and_then(|v| json_f32(v, "vy"));
        let health = read_component_json(world, eid, "combat.health");
        let hp_bp = health.as_ref().and_then(|h| json_i64(h, "hp_bp"));
        let max_hp_bp = health.as_ref().and_then(|h| json_i64(h, "max_hp_bp"));
        let cooldowns_ticks = read_component_json(world, eid, "combat.cooldowns")
            .as_ref()
            .and_then(extract_cooldowns);
        let ai_state = read_component_json(world, eid, "ai.brain").and_then(|b| {
            b.get("state")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        });

        let is_player = tags.iter().any(|t| t == "player") || prefab.as_deref() == Some("player");
        let is_enemy = tags.iter().any(|t| t == "enemy") || ai_state.is_some();
        let is_projectile = read_component_json(world, eid, "combat.projectile").is_some()
            || tags.iter().any(|t| t == "projectile");
        let is_interactive = read_component_json(world, eid, "world.door").is_some()
            || read_component_json(world, eid, "world.key_item").is_some()
            || tags
                .iter()
                .any(|t| t == "door" || t == "key" || t == "pickup" || t == "chest" || t == "exit");
        let is_static = !is_player
            && !is_enemy
            && !is_projectile
            && !is_interactive
            && tags
                .iter()
                .any(|t| t == "wall" || t == "floor" || t == "static");

        if is_player && focus.is_none() {
            focus = Some((x, y));
        }

        records.push(RawRecord {
            digest: EntityDigest {
                id: eid.short_label(),
                entity: eid,
                priority: 4,
                prefab,
                tags,
                x,
                y,
                vx,
                vy,
                hp_bp,
                max_hp_bp,
                cooldowns_ticks,
                ai_state,
                dist_sq: None,
            },
            is_player,
            is_static,
            is_projectile,
            is_interactive,
            is_enemy,
        });
    }

    let focus_radius_sq = canonicalize_f32(config.focus_radius * config.focus_radius);
    let mut player_digest: Option<EntityDigest> = None;
    let mut candidates: Vec<EntityDigest> = Vec::new();
    let mut omitted_entities: usize = 0;

    for mut rec in records {
        let dist_sq = focus.map(|(fx, fy)| {
            let dx = rec.digest.x - fx;
            let dy = rec.digest.y - fy;
            canonicalize_f32(dx * dx + dy * dy)
        });
        rec.digest.dist_sq = dist_sq;

        let in_focus = dist_sq.is_none_or(|d| d <= focus_radius_sq);
        let in_violation = violated_entities.contains(&rec.digest.entity);
        let is_colliding = colliding_entities.contains(&rec.digest.entity);

        if rec.is_player && player_digest.is_none() {
            rec.digest.priority = 0;
            player_digest = Some(rec.digest);
            continue;
        }

        if rec.is_static && !config.include_static && !in_violation && !is_colliding {
            omitted_entities = omitted_entities.saturating_add(1);
            continue;
        }

        rec.digest.priority = if in_violation {
            1
        } else if (rec.is_projectile || is_colliding) && in_focus {
            2
        } else if rec.is_enemy || rec.is_interactive {
            3
        } else if rec.is_static {
            5
        } else {
            4
        };

        candidates.push(rec.digest);
    }

    candidates.sort_by(|a, b| {
        let da = canonicalize_f32(a.dist_sq.unwrap_or(0.0)).to_bits();
        let db = canonicalize_f32(b.dist_sq.unwrap_or(0.0)).to_bits();
        (a.priority, da, a.entity).cmp(&(b.priority, db, b.entity))
    });

    let all_events: Vec<EventDigest> = events
        .iter()
        .map(|ev| EventDigest {
            kind: ev.kind.clone(),
            source: ev.source_entity.map(|e| e.short_label()),
            target: ev.target_entity.map(|e| e.short_label()),
        })
        .collect();

    let mut digest = SemanticDigest {
        mode,
        tick: world.tick(),
        state_hash: state_hash.to_hex(),
        player: player_digest,
        nearby_entities: Vec::new(),
        events_this_tick: Vec::new(),
        violations: violation_digests,
        omitted_entities,
        omitted_events: 0,
        estimated_tokens: 0,
    };

    // Incrementally admit entities under `max_tokens` (always admitting priority 1 violations if possible).
    let budget = config.max_tokens.max(1);
    for (idx, ent) in candidates.into_iter().enumerate() {
        let remaining = candidates_remaining(idx);
        let _ = remaining;
        digest.nearby_entities.push(ent);
        let encoded = serde_json::to_string(&digest).unwrap_or_default();
        if estimate_tokens(&encoded) > budget {
            let popped = digest.nearby_entities.pop();
            if let Some(p) = popped
                && p.priority <= 1
                && digest.nearby_entities.is_empty()
            {
                digest.nearby_entities.push(p);
            } else {
                digest.omitted_entities = digest.omitted_entities.saturating_add(1);
            }
        }
    }

    for ev in all_events {
        digest.events_this_tick.push(ev);
        let encoded = serde_json::to_string(&digest).unwrap_or_default();
        if estimate_tokens(&encoded) > budget {
            digest.events_this_tick.pop();
            digest.omitted_events = digest.omitted_events.saturating_add(1);
        }
    }

    let final_json = serde_json::to_string(&digest).unwrap_or_default();
    digest.estimated_tokens = estimate_tokens(&final_json);
    digest
}

#[inline]
const fn candidates_remaining(idx: usize) -> usize {
    idx
}
