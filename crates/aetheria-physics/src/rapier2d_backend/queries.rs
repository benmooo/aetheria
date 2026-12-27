//! Deterministic spatial queries: raycast, shape overlap, and swept shape cast.

use aetheria_math::{Vec2, canonicalize_f32};
use rapier2d::geometry::Ray;
use rapier2d::math::{Pose2, Rot2, Vector as RapierVec2};
use rapier2d::parry::query::ShapeCastOptions;
use rapier2d::pipeline::{QueryFilter, QueryFilterFlags};

use super::{Rapier2dBackend, shared_shape_from_desc, to_interaction_groups};
use crate::joint_types::ShapeCastHit;
use crate::types::{ColliderShape, CollisionFilter, EntityKey, OverlapHit, RayHit};

impl Rapier2dBackend {
    fn build_query_filter(
        &self,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> QueryFilter<'_> {
        let mut flags = QueryFilterFlags::empty();
        if !include_sensors {
            flags |= QueryFilterFlags::EXCLUDE_SENSORS;
        }
        QueryFilter {
            flags,
            groups: Some(to_interaction_groups(filter)),
            exclude_collider: None,
            exclude_rigid_body: None,
            predicate: None,
        }
    }

    pub(super) fn raycast_impl(
        &self,
        origin: Vec2,
        dir: Vec2,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<RayHit> {
        if !origin.is_finite()
            || !dir.is_finite()
            || !max_distance.is_finite()
            || max_distance < 0.0
        {
            return Vec::new();
        }
        let Some(norm_dir) = dir.try_normalize() else {
            return Vec::new();
        };
        let o = origin.canonicalized();
        let d = norm_dir.canonicalized();
        let ray = Ray::new(RapierVec2::new(o.x, o.y), RapierVec2::new(d.x, d.y));
        let query_filter = self.build_query_filter(filter, include_sensors);
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            query_filter,
        );

        let mut hits: Vec<RayHit> = qp
            .intersect_ray(ray, max_distance, true)
            .filter_map(|(co_handle, collider, intersection)| {
                let entity = self
                    .collider_to_entity
                    .get(&co_handle.into_raw_parts())
                    .copied()?;
                let distance = canonicalize_f32(intersection.time_of_impact);
                let point = ray.point_at(distance);
                let n = intersection.normal;
                Some(RayHit {
                    entity,
                    distance,
                    point: Vec2::new(canonicalize_f32(point.x), canonicalize_f32(point.y)),
                    normal: Vec2::new(canonicalize_f32(n.x), canonicalize_f32(n.y)),
                    is_sensor: collider.is_sensor(),
                })
            })
            .collect();

        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits
    }

    pub(super) fn overlap_shape_impl(
        &self,
        position: Vec2,
        rotation: f32,
        shape: &ColliderShape,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Vec<OverlapHit> {
        if !position.is_finite() || !rotation.is_finite() || shape.validate().is_err() {
            return Vec::new();
        }
        let p = position.canonicalized();
        let r = canonicalize_f32(rotation);
        let canonical_shape = shape.canonicalized();
        let shared = shared_shape_from_desc(&canonical_shape);
        let pose = Pose2::from_parts(RapierVec2::new(p.x, p.y), Rot2::new(r));
        let query_filter = self.build_query_filter(filter, include_sensors);
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            query_filter,
        );

        let mut hits: Vec<OverlapHit> = qp
            .intersect_shape(pose, shared.as_ref())
            .filter_map(|(co_handle, collider)| {
                let entity = self
                    .collider_to_entity
                    .get(&co_handle.into_raw_parts())
                    .copied()?;
                let t = collider.translation();
                let co_pos = Vec2::new(canonicalize_f32(t.x), canonicalize_f32(t.y));
                let distance = canonicalize_f32(p.distance(co_pos));
                Some(OverlapHit {
                    entity,
                    distance,
                    is_sensor: collider.is_sensor(),
                })
            })
            .collect();

        hits.sort_by_key(|h| (canonicalize_f32(h.distance).to_bits(), h.entity));
        hits
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cast_shape_impl(
        &self,
        position: Vec2,
        rotation: f32,
        dir: Vec2,
        shape: &ColliderShape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
    ) -> Option<ShapeCastHit> {
        self.cast_shape_excluding_impl(
            position,
            rotation,
            dir,
            shape,
            max_distance,
            filter,
            include_sensors,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cast_shape_excluding_impl(
        &self,
        position: Vec2,
        rotation: f32,
        dir: Vec2,
        shape: &ColliderShape,
        max_distance: f32,
        filter: CollisionFilter,
        include_sensors: bool,
        excluded: &[EntityKey],
    ) -> Option<ShapeCastHit> {
        if !position.is_finite()
            || !rotation.is_finite()
            || !dir.is_finite()
            || !max_distance.is_finite()
            || max_distance < 0.0
            || shape.validate().is_err()
        {
            return None;
        }
        let norm_dir = dir.try_normalize()?;
        let p = position.canonicalized();
        let r = canonicalize_f32(rotation);
        let d = norm_dir.canonicalized();
        let canonical_shape = shape.canonicalized();
        let shared = shared_shape_from_desc(&canonical_shape);
        let pose = Pose2::from_parts(RapierVec2::new(p.x, p.y), Rot2::new(r));
        let mut query_filter = self.build_query_filter(filter, include_sensors);
        let exclusion_predicate = |handle: rapier2d::geometry::ColliderHandle,
                                   _collider: &rapier2d::geometry::Collider|
         -> bool {
            !self
                .collider_to_entity
                .get(&handle.into_raw_parts())
                .is_some_and(|entity| excluded.contains(entity))
        };
        if !excluded.is_empty() {
            query_filter.predicate = Some(&exclusion_predicate);
        }
        let qp = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            query_filter,
        );

        let options = ShapeCastOptions {
            max_time_of_impact: canonicalize_f32(max_distance),
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: true,
        };
        let (co_handle, hit) =
            qp.cast_shape(&pose, RapierVec2::new(d.x, d.y), shared.as_ref(), options)?;

        if !hit.time_of_impact.is_finite() {
            return None;
        }
        let entity = self
            .collider_to_entity
            .get(&co_handle.into_raw_parts())
            .copied()?;
        let is_sensor = self
            .colliders
            .get(co_handle)
            .is_some_and(|collider| collider.is_sensor());

        let distance = canonicalize_f32(hit.time_of_impact);
        let fallback_normal = Vec2::new(-d.x, -d.y).canonicalized();
        let raw_point = Vec2::new(hit.witness1.x, hit.witness1.y);
        let point = if raw_point.is_finite() {
            raw_point.canonicalized()
        } else {
            p
        };
        let raw_normal = Vec2::new(hit.normal1.x, hit.normal1.y);
        let normal =
            if !raw_normal.is_finite() || (distance == 0.0 && raw_normal.length_sq() <= 1e-12) {
                fallback_normal
            } else {
                raw_normal.canonicalized()
            };

        Some(ShapeCastHit {
            entity,
            distance,
            point,
            normal,
            is_sensor,
        })
    }
}
