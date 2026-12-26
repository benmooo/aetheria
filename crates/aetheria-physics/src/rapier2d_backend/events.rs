//! Deterministic collision and sensor event collection & canonical sorting.

use std::sync::Mutex;

use aetheria_math::{Vec2, canonicalize_f32};
use rapier2d::dynamics::{RigidBodySet, SoftBodySet};
use rapier2d::geometry::{ColliderSet, CollisionEvent, CollisionEventFlags, ContactPair};
use rapier2d::pipeline::EventHandler;

use super::Rapier2dBackend;
use crate::types::{CollisionEventKind, EntityKey, PhysicsEvent};

/// Raw collision/sensor event captured during `PhysicsPipeline::step`.
#[derive(Copy, Clone, Debug)]
pub(super) struct RawCollisionEvent {
    h1: (u32, u32),
    h2: (u32, u32),
    started: bool,
    is_sensor: bool,
    is_removed: bool,
    penetration_depth: f32,
    normal: Vec2,
    total_impulse: f32,
}

/// Deterministic event collector used during a single-threaded Rapier step.
#[derive(Default)]
pub(super) struct CollectingEventHandler {
    raw_events: Mutex<Vec<RawCollisionEvent>>,
}

impl CollectingEventHandler {
    pub(super) fn drain(&self) -> Vec<RawCollisionEvent> {
        match self.raw_events.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }
}

impl EventHandler for CollectingEventHandler {
    fn handle_collision_event(
        &self,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        event: CollisionEvent,
        contact_pair: Option<&ContactPair>,
    ) {
        let (h1, h2, flags, started) = match event {
            CollisionEvent::Started(a, b, flags) => (a, b, flags, true),
            CollisionEvent::Stopped(a, b, flags) => (a, b, flags, false),
        };
        let is_sensor = flags.contains(CollisionEventFlags::SENSOR);
        let is_removed = flags.contains(CollisionEventFlags::REMOVED);
        let (penetration_depth, normal, total_impulse) = if !is_sensor {
            extract_contact_summary(contact_pair)
        } else {
            (0.0, Vec2::ZERO, 0.0)
        };
        let raw = RawCollisionEvent {
            h1: h1.into_raw_parts(),
            h2: h2.into_raw_parts(),
            started,
            is_sensor,
            is_removed,
            penetration_depth,
            normal,
            total_impulse,
        };
        match self.raw_events.lock() {
            Ok(mut guard) => guard.push(raw),
            Err(poisoned) => poisoned.into_inner().push(raw),
        }
    }

    fn handle_contact_force_event(
        &self,
        _dt: f32,
        _bodies: &RigidBodySet,
        _colliders: &ColliderSet,
        _contact_pair: &ContactPair,
        _total_force_magnitude: f32,
    ) {
    }

    fn handle_soft_body_tear_event(
        &self,
        _soft_bodies: &SoftBodySet,
        _event: &rapier2d::dynamics::SoftBodyTearEvent,
    ) {
    }
}

impl Rapier2dBackend {
    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_event_seq;
        self.next_event_seq = self.next_event_seq.wrapping_add(1);
        seq
    }

    pub(super) fn build_events(&mut self, raw_events: Vec<RawCollisionEvent>) -> Vec<PhysicsEvent> {
        let mut out = Vec::new();

        for raw in raw_events {
            let (Some(ea), Some(eb)) = (
                self.collider_to_entity.get(&raw.h1).copied(),
                self.collider_to_entity.get(&raw.h2).copied(),
            ) else {
                // Skip events referencing removed colliders (e.g. during teardown).
                if raw.is_removed {
                    continue;
                }
                continue;
            };
            let (entity_a, entity_b, normal) = canonicalize_pair(ea, eb, raw.normal);
            let kind = if raw.is_sensor {
                if raw.started {
                    CollisionEventKind::SensorEntered
                } else {
                    CollisionEventKind::SensorExited
                }
            } else if raw.started {
                CollisionEventKind::ContactStarted
            } else {
                CollisionEventKind::ContactStopped
            };
            let seq = self.alloc_seq();
            out.push(PhysicsEvent {
                entity_a,
                entity_b,
                kind,
                seq,
                penetration_depth: canonicalize_f32(raw.penetration_depth.max(0.0)),
                normal: if raw.is_sensor || !raw.started {
                    Vec2::ZERO
                } else {
                    normal.canonicalized()
                },
                total_impulse: if raw.is_sensor || !raw.started {
                    0.0
                } else {
                    canonicalize_f32(raw.total_impulse)
                },
            });
        }

        // Emit ContactActive for every currently touching solid pair so invariants
        // like `no_wall_tunneling` observe penetration depth on every tick.
        let mut active_pairs: Vec<(EntityKey, EntityKey, f32, Vec2, f32)> = Vec::new();
        for pair in self.narrow_phase.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let h1 = pair.collider1.into_raw_parts();
            let h2 = pair.collider2.into_raw_parts();
            let (Some(ea), Some(eb)) = (
                self.collider_to_entity.get(&h1).copied(),
                self.collider_to_entity.get(&h2).copied(),
            ) else {
                continue;
            };
            let (depth, raw_normal, total_impulse) = extract_contact_summary(Some(pair));
            let (entity_a, entity_b, normal) = canonicalize_pair(ea, eb, raw_normal);
            active_pairs.push((entity_a, entity_b, depth, normal, total_impulse));
        }

        // Sort active pairs canonically before assigning monotonic sequence numbers
        // so `seq` never depends on internal narrow-phase bucket iteration order.
        active_pairs.sort_by_key(|(a, b, _, _, _)| (*a, *b));

        for (entity_a, entity_b, depth, normal, total_impulse) in active_pairs {
            let seq = self.alloc_seq();
            out.push(PhysicsEvent {
                entity_a,
                entity_b,
                kind: CollisionEventKind::ContactActive,
                seq,
                penetration_depth: canonicalize_f32(depth.max(0.0)),
                normal: normal.canonicalized(),
                total_impulse: canonicalize_f32(total_impulse),
            });
        }

        out.sort_by_key(PhysicsEvent::sort_key);
        out
    }
}

fn canonicalize_pair(ea: EntityKey, eb: EntityKey, normal: Vec2) -> (EntityKey, EntityKey, Vec2) {
    if ea <= eb {
        (ea, eb, normal.canonicalized())
    } else {
        (eb, ea, Vec2::new(-normal.x, -normal.y).canonicalized())
    }
}

fn extract_contact_summary(contact_pair: Option<&ContactPair>) -> (f32, Vec2, f32) {
    let Some(pair) = contact_pair else {
        return (0.0, Vec2::ZERO, 0.0);
    };
    let total_impulse = canonicalize_f32(pair.total_impulse_magnitude());
    if let Some((manifold, contact)) = pair.find_deepest_contact() {
        let penetration_depth = canonicalize_f32((-contact.dist).max(0.0));
        let n = manifold.data.normal;
        let normal = Vec2::new(canonicalize_f32(n.x), canonicalize_f32(n.y));
        (penetration_depth, normal, total_impulse)
    } else {
        (0.0, Vec2::ZERO, total_impulse)
    }
}
