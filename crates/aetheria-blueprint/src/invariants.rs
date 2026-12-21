//! Reference evaluator for all 9 `aetheria-blueprint` invariants
//! (`docs/specs/blueprint-roguelike.md` §6).

use aetheria_physics::{CollisionEventKind, PhysicsBackend};
use aetheria_sim::{InvariantViolation, PhaseContext, Severity, TickPhase};

use crate::components::{Cooldowns, Health, Inventory, Projectile, Tags, Transform2D, Velocity};
use crate::state::{BlueprintState, entity_id};

/// Default wall penetration limit (`no_wall_tunneling`) in world units.
pub const DEFAULT_MAX_PENETRATION_DEPTH: f32 = 1.0;

/// Extra margin outside level bounds allowed before flagging `no_out_of_bounds`.
pub const DEFAULT_BOUNDS_MARGIN: f32 = 8.0;

/// Evaluates the 8 pure simulation invariants during Phase 6 (`InvariantCheck`).
///
/// The 9th invariant (`tick_budget_us`) is evaluated via [`check_tick_budget_us`] by
/// host harnesses that measure wall-clock elapsed microseconds.
pub fn evaluate_blueprint_invariants(
    ctx: &mut PhaseContext<'_>,
    state: &BlueprintState,
    max_penetration_depth: f32,
) {
    let tick = ctx.tick;

    // 1. finite_transforms (fatal)
    for (id, tf) in ctx.world.iter::<Transform2D>() {
        if !tf.x.is_finite() || !tf.y.is_finite() || !tf.rot.is_finite() {
            ctx.violations.push(InvariantViolation {
                rule_id: "finite_transforms".to_string(),
                severity: Severity::Fatal,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!("Non-finite Transform2D ({}, {}, {})", tf.x, tf.y, tf.rot),
            });
        }
    }
    for (id, vel) in ctx.world.iter::<Velocity>() {
        if !vel.vx.is_finite() || !vel.vy.is_finite() {
            ctx.violations.push(InvariantViolation {
                rule_id: "finite_transforms".to_string(),
                severity: Severity::Fatal,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!("Non-finite Velocity ({}, {})", vel.vx, vel.vy),
            });
        }
    }

    // 2. no_wall_tunneling (error)
    for ev in ctx.physics.events() {
        if ev.kind == CollisionEventKind::ContactActive
            && ev.penetration_depth > max_penetration_depth
        {
            let a = entity_id(ev.entity_a);
            let b = entity_id(ev.entity_b);
            let a_is_wall = ctx
                .world
                .get::<Tags>(a)
                .is_some_and(|t| t.contains("wall_solid"));
            let b_is_wall = ctx
                .world
                .get::<Tags>(b)
                .is_some_and(|t| t.contains("wall_solid"));
            if a_is_wall || b_is_wall {
                ctx.violations.push(InvariantViolation {
                    rule_id: "no_wall_tunneling".to_string(),
                    severity: Severity::Error,
                    tick,
                    phase: TickPhase::InvariantCheck,
                    entities: vec![a, b],
                    detail: format!(
                        "Wall penetration depth {:.4} exceeds max {:.4}",
                        ev.penetration_depth, max_penetration_depth
                    ),
                });
            }
        }
    }

    // 3. no_out_of_bounds (error)
    let min_x = -DEFAULT_BOUNDS_MARGIN;
    let min_y = -DEFAULT_BOUNDS_MARGIN;
    let max_x = state.level_width + DEFAULT_BOUNDS_MARGIN;
    let max_y = state.level_height + DEFAULT_BOUNDS_MARGIN;
    for (id, tf) in ctx.world.iter::<Transform2D>() {
        let is_actor_or_proj = ctx
            .world
            .get::<Tags>(id)
            .is_some_and(|t| t.contains("actor") || t.contains("projectile"));
        if is_actor_or_proj && (tf.x < min_x || tf.x > max_x || tf.y < min_y || tf.y > max_y) {
            ctx.violations.push(InvariantViolation {
                rule_id: "no_out_of_bounds".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!(
                    "Entity at ({:.2}, {:.2}) escaped bounds [{min_x:.1}..{max_x:.1}, {min_y:.1}..{max_y:.1}]",
                    tf.x, tf.y
                ),
            });
        }
    }

    // 4. hp_within_bounds (error)
    for (id, hp) in ctx.world.iter::<Health>() {
        if hp.hp_bp < 0 || hp.hp_bp > hp.max_hp_bp {
            ctx.violations.push(InvariantViolation {
                rule_id: "hp_within_bounds".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!("hp_bp={} outside [0, max_hp_bp={}]", hp.hp_bp, hp.max_hp_bp),
            });
        }
    }

    // 5. non_negative_currency (error)
    for (id, inv) in ctx.world.iter::<Inventory>() {
        if inv.gold_bp < 0 {
            ctx.violations.push(InvariantViolation {
                rule_id: "non_negative_currency".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!("gold_bp={} is negative", inv.gold_bp),
            });
        }
    }

    // 6. cooldowns_monotonic (error)
    for (id, cur) in ctx.world.iter::<Cooldowns>() {
        if state.cooldown_resets.binary_search(&id).is_ok() {
            continue;
        }
        if let Some(prev) = state.prev_cooldowns.get(&id) {
            let pairs = [
                ("primary_ticks", prev.primary_ticks, cur.primary_ticks),
                ("secondary_ticks", prev.secondary_ticks, cur.secondary_ticks),
                ("dash_ticks", prev.dash_ticks, cur.dash_ticks),
                ("burst_ticks", prev.burst_ticks, cur.burst_ticks),
            ];
            for (field, p, c) in pairs {
                let expected = p.saturating_sub(1);
                if c != expected {
                    ctx.violations.push(InvariantViolation {
                        rule_id: "cooldowns_monotonic".to_string(),
                        severity: Severity::Error,
                        tick,
                        phase: TickPhase::InvariantCheck,
                        entities: vec![id],
                        detail: format!(
                            "{field} changed from {p} to {c} (expected {expected}) without reset"
                        ),
                    });
                }
            }
        }
    }

    // 7. no_orphan_projectiles (error)
    for (id, proj) in ctx.world.iter::<Projectile>() {
        if proj.ttl_ticks == 0 {
            ctx.violations.push(InvariantViolation {
                rule_id: "no_orphan_projectiles".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: "Projectile persisted with ttl_ticks == 0".to_string(),
            });
        } else if let Some(&prev_ttl) = state.prev_projectiles.get(&id)
            && proj.ttl_ticks != prev_ttl.saturating_sub(1)
        {
            ctx.violations.push(InvariantViolation {
                rule_id: "no_orphan_projectiles".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: vec![id],
                detail: format!(
                    "Projectile ttl_ticks changed from {prev_ttl} to {} (expected {})",
                    proj.ttl_ticks,
                    prev_ttl.saturating_sub(1)
                ),
            });
        }
    }

    // 8. entity_cap_respected (error)
    let cap = ctx.project.manifest.simulation.entity_cap;
    let alive = ctx.world.entity_count();
    if alive > cap {
        ctx.violations.push(InvariantViolation {
            rule_id: "entity_cap_respected".to_string(),
            severity: Severity::Error,
            tick,
            phase: TickPhase::InvariantCheck,
            entities: Vec::new(),
            detail: format!("Live entities ({alive}) exceed entity_cap ({cap})"),
        });
    }
}

/// Evaluates the 9th invariant (`tick_budget_us`) outside the pure simulation hash loop.
#[must_use]
pub fn check_tick_budget_us(
    tick: aetheria_math::Tick,
    elapsed_us: u64,
    budget_us: u64,
) -> Option<InvariantViolation> {
    if elapsed_us > budget_us {
        Some(InvariantViolation {
            rule_id: "tick_budget_us".to_string(),
            severity: Severity::Warn,
            tick,
            phase: TickPhase::InvariantCheck,
            entities: Vec::new(),
            detail: format!("Tick elapsed {elapsed_us} us exceeds budget {budget_us} us"),
        })
    } else {
        None
    }
}
