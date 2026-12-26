//! Named collision layer matrix and deterministic trigger sensor zones.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{Vec2, canonicalize_f32};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::CollisionFilter;

/// Maximum number of distinct collision layers supported by a 32-bit bitmask.
pub const MAX_COLLISION_LAYERS: usize = 32;

/// Errors returned by [`CollisionLayerMatrix`] operations.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum LayerError {
    /// Layer name was empty.
    #[error("collision layer name cannot be empty")]
    EmptyLayerName,
    /// More than [`MAX_COLLISION_LAYERS`] (32) layers were defined.
    #[error("maximum collision layer count ({MAX_COLLISION_LAYERS}) exceeded")]
    LayerLimitReached,
    /// Referenced layer name has not been registered.
    #[error("unknown collision layer `{0}`")]
    UnknownLayer(String),
}

/// Symmetric named collision layer registry backed by 32-bit bitmasks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CollisionLayerMatrix {
    layers: BTreeMap<String, u8>,
    masks: [u32; MAX_COLLISION_LAYERS],
}

impl Default for CollisionLayerMatrix {
    fn default() -> Self {
        Self::new()
    }
}

impl CollisionLayerMatrix {
    /// Creates an empty collision layer matrix.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            layers: BTreeMap::new(),
            masks: [0; MAX_COLLISION_LAYERS],
        }
    }

    /// Returns the number of registered layers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// Returns `true` when no layers have been registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Returns all registered layer names in canonical sorted order.
    #[must_use]
    pub fn layer_names(&self) -> Vec<&str> {
        self.layers.keys().map(String::as_str).collect()
    }

    /// Registers a named layer and returns its bit index (`0..32`).
    ///
    /// Calling this with an already-defined layer name is idempotent and returns
    /// its existing bit index.
    pub fn define_layer(&mut self, name: &str) -> Result<u8, LayerError> {
        if name.is_empty() {
            return Err(LayerError::EmptyLayerName);
        }
        if let Some(&idx) = self.layers.get(name) {
            return Ok(idx);
        }
        let next = self.layers.len();
        if next >= MAX_COLLISION_LAYERS {
            return Err(LayerError::LayerLimitReached);
        }
        let idx = next as u8;
        self.layers.insert(name.to_string(), idx);
        Ok(idx)
    }

    /// Returns the bit index (`0..32`) for `name`, if registered.
    #[must_use]
    pub fn layer_index(&self, name: &str) -> Option<u8> {
        self.layers.get(name).copied()
    }

    /// Returns the single-bit membership mask (`1u32 << idx`) for `name`, if registered.
    #[must_use]
    pub fn layer_bit(&self, name: &str) -> Option<u32> {
        self.layer_index(name).map(|idx| 1u32 << idx)
    }

    /// Symmetrically enables or disables collisions between `layer_a` and `layer_b`.
    pub fn set_collides(
        &mut self,
        layer_a: &str,
        layer_b: &str,
        collides: bool,
    ) -> Result<(), LayerError> {
        let Some(&idx_a) = self.layers.get(layer_a) else {
            return Err(LayerError::UnknownLayer(layer_a.to_string()));
        };
        let Some(&idx_b) = self.layers.get(layer_b) else {
            return Err(LayerError::UnknownLayer(layer_b.to_string()));
        };
        let bit_a = 1u32 << idx_a;
        let bit_b = 1u32 << idx_b;
        if collides {
            self.masks[idx_a as usize] |= bit_b;
            self.masks[idx_b as usize] |= bit_a;
        } else {
            self.masks[idx_a as usize] &= !bit_b;
            self.masks[idx_b as usize] &= !bit_a;
        }
        Ok(())
    }

    /// Returns `true` if both layers are registered and configured to collide.
    #[must_use]
    pub fn can_collide(&self, layer_a: &str, layer_b: &str) -> bool {
        let (Some(&idx_a), Some(&idx_b)) = (self.layers.get(layer_a), self.layers.get(layer_b))
        else {
            return false;
        };
        (self.masks[idx_a as usize] & (1u32 << idx_b)) != 0
    }

    /// Returns the interaction bitmask for `layer`, or `0` if unknown.
    #[must_use]
    pub fn mask_for(&self, layer: &str) -> u32 {
        self.layers
            .get(layer)
            .map_or(0, |&idx| self.masks[idx as usize])
    }

    /// Converts a registered layer into a [`CollisionFilter`].
    ///
    /// Returns [`CollisionFilter::NONE`] when `layer` is unknown.
    #[must_use]
    pub fn to_collision_filter(&self, layer: &str) -> CollisionFilter {
        let Some(&idx) = self.layers.get(layer) else {
            return CollisionFilter::NONE;
        };
        CollisionFilter::new(1u32 << idx, self.masks[idx as usize])
    }
}

/// Deterministic enter/stay/exit transition emitted by a [`SensorZone`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum SensorEvent {
    /// Entity entered the sensor volume on this update.
    Enter {
        /// Sensor volume identifier.
        sensor: u64,
        /// Entity identifier.
        entity: u64,
    },
    /// Entity remained inside the sensor volume across updates.
    Stay {
        /// Sensor volume identifier.
        sensor: u64,
        /// Entity identifier.
        entity: u64,
    },
    /// Entity left the sensor volume on this update.
    Exit {
        /// Sensor volume identifier.
        sensor: u64,
        /// Entity identifier.
        entity: u64,
    },
}

/// Trigger volume primitive paired with a 32-bit layer mask.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SensorVolume {
    /// Axis-aligned bounding box centered at `center` with non-negative `half_extents`.
    Aabb {
        /// Box center in world units.
        center: Vec2,
        /// Non-negative half-extents `(half_w, half_h)`.
        half_extents: Vec2,
        /// Bitmask of entity layers that activate this sensor.
        layer_mask: u32,
    },
    /// Circle centered at `center` with non-negative `radius`.
    Circle {
        /// Circle center in world units.
        center: Vec2,
        /// Non-negative radius in world units.
        radius: f32,
        /// Bitmask of entity layers that activate this sensor.
        layer_mask: u32,
    },
}

impl SensorVolume {
    /// Creates an axis-aligned bounding box sensor volume.
    #[must_use]
    pub fn aabb(center: Vec2, half_extents: Vec2, layer_mask: u32) -> Self {
        Self::Aabb {
            center: Vec2::new(canonicalize_f32(center.x), canonicalize_f32(center.y)),
            half_extents: Vec2::new(
                canonicalize_f32(half_extents.x.max(0.0)),
                canonicalize_f32(half_extents.y.max(0.0)),
            ),
            layer_mask,
        }
    }

    /// Creates a circular sensor volume.
    #[must_use]
    pub fn circle(center: Vec2, radius: f32, layer_mask: u32) -> Self {
        Self::Circle {
            center: Vec2::new(canonicalize_f32(center.x), canonicalize_f32(center.y)),
            radius: canonicalize_f32(radius.max(0.0)),
            layer_mask,
        }
    }

    /// Returns the sensor's active entity layer bitmask.
    #[must_use]
    pub const fn layer_mask(&self) -> u32 {
        match *self {
            Self::Aabb { layer_mask, .. } | Self::Circle { layer_mask, .. } => layer_mask,
        }
    }

    /// Returns `true` if `entity_layers` matches `self.layer_mask()` and `point` is inside.
    #[must_use]
    pub fn contains_point(&self, point: Vec2, entity_layers: u32) -> bool {
        if !point.is_finite() || (self.layer_mask() & entity_layers) == 0 {
            return false;
        }
        match *self {
            Self::Aabb {
                center,
                half_extents,
                ..
            } => {
                if !center.is_finite() || !half_extents.is_finite() {
                    return false;
                }
                let dx = (f64::from(point.x) - f64::from(center.x)).abs();
                let dy = (f64::from(point.y) - f64::from(center.y)).abs();
                dx <= f64::from(half_extents.x) && dy <= f64::from(half_extents.y)
            }
            Self::Circle { center, radius, .. } => {
                if !center.is_finite() || !radius.is_finite() || radius < 0.0 {
                    return false;
                }
                let dx = f64::from(point.x) - f64::from(center.x);
                let dy = f64::from(point.y) - f64::from(center.y);
                let r = f64::from(radius);
                dx * dx + dy * dy <= r * r
            }
        }
    }

    /// Returns `true` if `entity_layers` matches and the volume overlaps a circle.
    #[must_use]
    pub fn overlaps_circle(
        &self,
        other_center: Vec2,
        other_radius: f32,
        entity_layers: u32,
    ) -> bool {
        if !other_center.is_finite()
            || !other_radius.is_finite()
            || other_radius < 0.0
            || (self.layer_mask() & entity_layers) == 0
        {
            return false;
        }
        match *self {
            Self::Aabb {
                center,
                half_extents,
                ..
            } => {
                if !center.is_finite() || !half_extents.is_finite() {
                    return false;
                }
                let min_x = f64::from(center.x) - f64::from(half_extents.x);
                let max_x = f64::from(center.x) + f64::from(half_extents.x);
                let min_y = f64::from(center.y) - f64::from(half_extents.y);
                let max_y = f64::from(center.y) + f64::from(half_extents.y);
                let closest_x = f64::from(other_center.x).clamp(min_x, max_x);
                let closest_y = f64::from(other_center.y).clamp(min_y, max_y);
                let dx = f64::from(other_center.x) - closest_x;
                let dy = f64::from(other_center.y) - closest_y;
                let r = f64::from(other_radius);
                dx * dx + dy * dy <= r * r
            }
            Self::Circle { center, radius, .. } => {
                if !center.is_finite() || !radius.is_finite() || radius < 0.0 {
                    return false;
                }
                let dx = f64::from(other_center.x) - f64::from(center.x);
                let dy = f64::from(other_center.y) - f64::from(center.y);
                let r = f64::from(radius) + f64::from(other_radius);
                dx * dx + dy * dy <= r * r
            }
        }
    }
}

/// Tracks active overlaps across simulation ticks and emits deterministic
/// [`SensorEvent`] (`Enter`/`Stay`/`Exit`) transitions sorted canonically.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SensorZone {
    sensors: BTreeMap<u64, SensorVolume>,
    active: BTreeMap<u64, BTreeSet<u64>>,
}

impl SensorZone {
    /// Creates an empty sensor zone tracker.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sensors: BTreeMap::new(),
            active: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a sensor volume by `sensor_id`.
    pub fn insert_sensor(&mut self, sensor_id: u64, volume: SensorVolume) {
        self.sensors.insert(sensor_id, volume);
    }

    /// Removes a sensor volume and drops its active overlap tracking state.
    pub fn remove_sensor(&mut self, sensor_id: u64) -> Option<SensorVolume> {
        self.active.remove(&sensor_id);
        self.sensors.remove(&sensor_id)
    }

    /// Returns a reference to the registered volume for `sensor_id`.
    #[must_use]
    pub fn sensor(&self, sensor_id: u64) -> Option<&SensorVolume> {
        self.sensors.get(&sensor_id)
    }

    /// Returns the number of registered sensor volumes.
    #[must_use]
    pub fn sensor_count(&self) -> usize {
        self.sensors.len()
    }

    /// Returns the currently overlapping entity IDs for `sensor_id`, if any.
    #[must_use]
    pub fn active_entities(&self, sensor_id: u64) -> Option<&BTreeSet<u64>> {
        self.active.get(&sensor_id)
    }

    /// Evaluates point-in-volume overlaps for `(entity_id, position, layer_mask)` triples
    /// and returns deterministic sorted [`SensorEvent`] transitions.
    pub fn update(&mut self, entities: &[(u64, Vec2, u32)]) -> Vec<SensorEvent> {
        let mut overlaps: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for (&sensor_id, volume) in &self.sensors {
            let mut inside = BTreeSet::new();
            for &(entity_id, pos, entity_layers) in entities {
                if volume.contains_point(pos, entity_layers) {
                    inside.insert(entity_id);
                }
            }
            if !inside.is_empty() {
                overlaps.insert(sensor_id, inside);
            }
        }
        self.update_from_overlaps(&overlaps)
    }

    /// Diffs pre-computed overlap sets (`sensor_id -> {entity_ids}`) against the previous
    /// tick and returns sorted [`SensorEvent`] (`Enter`/`Stay`/`Exit`) transitions.
    pub fn update_from_overlaps(
        &mut self,
        overlaps: &BTreeMap<u64, BTreeSet<u64>>,
    ) -> Vec<SensorEvent> {
        let mut sensor_ids: BTreeSet<u64> = self.active.keys().copied().collect();
        sensor_ids.extend(self.sensors.keys().copied());
        sensor_ids.extend(overlaps.keys().copied());

        let mut events = Vec::new();
        let mut next_active: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();

        for sensor in sensor_ids {
            let prev = self.active.get(&sensor);
            let curr = overlaps.get(&sensor);

            if let Some(curr_set) = curr {
                for &entity in curr_set {
                    let was_inside = prev.is_some_and(|p| p.contains(&entity));
                    if was_inside {
                        events.push(SensorEvent::Stay { sensor, entity });
                    } else {
                        events.push(SensorEvent::Enter { sensor, entity });
                    }
                }
                if !curr_set.is_empty() {
                    next_active.insert(sensor, curr_set.clone());
                }
            }

            if let Some(prev_set) = prev {
                for &entity in prev_set {
                    let still_inside = curr.is_some_and(|c| c.contains(&entity));
                    if !still_inside {
                        events.push(SensorEvent::Exit { sensor, entity });
                    }
                }
            }
        }

        self.active = next_active;
        events.sort();
        events
    }
}
