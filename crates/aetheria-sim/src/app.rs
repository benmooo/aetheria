//! Unified [`EngineApp`], [`EnginePlugin`], and [`EngineAppBuilder`] lifecycle
//! orchestrating [`SystemSchedule`], [`SimWorld`], [`SceneHierarchy`], [`SensorZone`],
//! and [`EventBus`] in a deterministic per-tick pipeline.

use std::collections::BTreeMap;
use std::fmt;

use aetheria_ecs::{
    EntityId, EventBus, GlobalTransform2D, LocalTransform2D, SceneHierarchy, SystemSchedule,
    SystemStage, World,
};
use aetheria_math::Vec2;
use aetheria_physics::{
    CollisionLayerMatrix, EntityKey, PhysicsBackend, SensorEvent, SensorVolume, SensorZone,
};
use serde::{Deserialize, Serialize};

use crate::error::SimError;
use crate::hierarchy_bridge::{bp_to_world_f32, global_to_world_pos, propagate_scene_hierarchy};
use crate::input::InputFrame;
use crate::runner::{SimRunner, SimWorld, StepReport};

/// Modular lifecycle plugin registering systems, sensors, and layers into [`EngineAppBuilder`].
pub trait EnginePlugin {
    /// Stable human-readable plugin identifier.
    fn name(&self) -> &'static str;

    /// Configures systems, sensors, hierarchy, or collision layers on `app`.
    fn build(&self, app: &mut EngineAppBuilder) -> Result<(), SimError>;
}

/// Output produced by [`EngineApp::step`] for a single deterministic simulation tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineStepOutput {
    /// Authoritative simulation step report emitted by [`SimWorld::step`].
    pub step: StepReport,
    /// Deterministic enter/stay/exit sensor transitions evaluated on this tick.
    pub sensor_events: Vec<SensorEvent>,
    /// Total number of scheduled ECS systems executed across all stages on this tick.
    pub systems_executed: usize,
}

/// Builder configuring [`SystemSchedule`], [`SceneHierarchy`], [`SensorZone`],
/// [`CollisionLayerMatrix`], and [`EventBus`] prior to constructing [`EngineApp`].
pub struct EngineAppBuilder {
    schedule: SystemSchedule,
    hierarchy: SceneHierarchy,
    sensors: SensorZone,
    layers: CollisionLayerMatrix,
    entity_layers: BTreeMap<EntityId, u32>,
    event_bus: EventBus,
    hierarchy_propagation_enabled: bool,
    plugins: Vec<&'static str>,
}

impl Default for EngineAppBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for EngineAppBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineAppBuilder")
            .field("schedule", &self.schedule)
            .field("hierarchy", &self.hierarchy)
            .field("sensor_count", &self.sensors.sensor_count())
            .field("layer_count", &self.layers.len())
            .field("event_bus", &self.event_bus)
            .field(
                "hierarchy_propagation_enabled",
                &self.hierarchy_propagation_enabled,
            )
            .field("plugins", &self.plugins)
            .finish()
    }
}

impl EngineAppBuilder {
    /// Creates an empty [`EngineAppBuilder`] with hierarchy propagation enabled by default.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            schedule: SystemSchedule::new(),
            hierarchy: SceneHierarchy::new(),
            sensors: SensorZone::new(),
            layers: CollisionLayerMatrix::new(),
            entity_layers: BTreeMap::new(),
            event_bus: EventBus::new(),
            hierarchy_propagation_enabled: true,
            plugins: Vec::new(),
        }
    }

    /// Invokes `plugin.build(self)` and records its name on success.
    pub fn add_plugin(&mut self, plugin: &dyn EnginePlugin) -> Result<&mut Self, SimError> {
        plugin.build(self)?;
        self.plugins.push(plugin.name());
        Ok(self)
    }

    /// Registers a named ECS system in `stage` ordered after `after` dependencies.
    pub fn add_system<F>(
        &mut self,
        name: impl Into<String>,
        stage: SystemStage,
        after: &[&str],
        sys: F,
    ) -> Result<&mut Self, SimError>
    where
        F: Fn(&mut World) + 'static,
    {
        self.schedule
            .add_system(name, stage, after, sys)
            .map_err(|err| SimError::Ecs(err.to_string()))?;
        Ok(self)
    }

    /// Inserts or replaces a trigger [`SensorVolume`] identified by `sensor_id`.
    pub fn register_sensor(&mut self, sensor_id: u64, volume: SensorVolume) -> &mut Self {
        self.sensors.insert_sensor(sensor_id, volume);
        self
    }

    /// Enables or disables automatic [`SceneHierarchy`] propagation during [`EngineApp::step`].
    pub fn with_hierarchy_propagation(&mut self, enabled: bool) -> &mut Self {
        self.hierarchy_propagation_enabled = enabled;
        self
    }

    /// Assigns an explicit collision layer bitmask to `entity` for [`SensorZone`] filtering.
    pub fn set_entity_layer_mask(&mut self, entity: EntityId, mask: u32) -> &mut Self {
        self.entity_layers.insert(entity, mask);
        self
    }

    /// Returns a mutable reference to the configured [`SceneHierarchy`].
    pub fn hierarchy_mut(&mut self) -> &mut SceneHierarchy {
        &mut self.hierarchy
    }

    /// Returns a mutable reference to the configured [`SensorZone`].
    pub fn sensors_mut(&mut self) -> &mut SensorZone {
        &mut self.sensors
    }

    /// Returns a mutable reference to the configured [`CollisionLayerMatrix`].
    pub fn layers_mut(&mut self) -> &mut CollisionLayerMatrix {
        &mut self.layers
    }

    /// Returns a mutable reference to the configured [`EventBus`].
    pub fn event_bus_mut(&mut self) -> &mut EventBus {
        &mut self.event_bus
    }

    /// Validates the [`SystemSchedule`] DAG and constructs an [`EngineApp`] wrapping `sim`.
    pub fn build(self, sim: SimWorld) -> Result<EngineApp, SimError> {
        let _order = self
            .schedule
            .execution_order()
            .map_err(|err| SimError::Ecs(err.to_string()))?;

        Ok(EngineApp {
            sim,
            schedule: self.schedule,
            hierarchy: self.hierarchy,
            sensors: self.sensors,
            layers: self.layers,
            entity_layers: self.entity_layers,
            event_bus: self.event_bus,
            hierarchy_propagation_enabled: self.hierarchy_propagation_enabled,
            plugins: self.plugins,
        })
    }
}

/// Unified deterministic engine application coordinating [`SimWorld`], [`SystemSchedule`],
/// [`SceneHierarchy`], [`SensorZone`], and [`EventBus`].
pub struct EngineApp {
    sim: SimWorld,
    schedule: SystemSchedule,
    hierarchy: SceneHierarchy,
    sensors: SensorZone,
    layers: CollisionLayerMatrix,
    entity_layers: BTreeMap<EntityId, u32>,
    event_bus: EventBus,
    hierarchy_propagation_enabled: bool,
    plugins: Vec<&'static str>,
}

impl fmt::Debug for EngineApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineApp")
            .field("tick", &self.sim.tick())
            .field("entity_count", &self.sim.world().entity_count())
            .field("schedule", &self.schedule)
            .field("hierarchy", &self.hierarchy)
            .field("sensor_count", &self.sensors.sensor_count())
            .field("layer_count", &self.layers.len())
            .field("event_bus", &self.event_bus)
            .field(
                "hierarchy_propagation_enabled",
                &self.hierarchy_propagation_enabled,
            )
            .field("plugins", &self.plugins)
            .finish()
    }
}

impl EngineApp {
    /// Creates an [`EngineAppBuilder`] to configure plugins, systems, sensors, and hierarchy.
    #[must_use]
    pub const fn builder() -> EngineAppBuilder {
        EngineAppBuilder::new()
    }

    /// Wraps an existing [`SimWorld`] with default empty schedule, hierarchy, sensors, and bus.
    #[must_use]
    pub const fn from_sim(sim: SimWorld) -> Self {
        Self {
            sim,
            schedule: SystemSchedule::new(),
            hierarchy: SceneHierarchy::new(),
            sensors: SensorZone::new(),
            layers: CollisionLayerMatrix::new(),
            entity_layers: BTreeMap::new(),
            event_bus: EventBus::new(),
            hierarchy_propagation_enabled: true,
            plugins: Vec::new(),
        }
    }

    /// Executes one unified deterministic engine tick:
    /// 1. Runs `PreUpdate` and `Update` systems on `sim.world_mut()`.
    /// 2. Advances `sim.step(inputs)`.
    /// 3. Runs `Physics` systems on `sim.world_mut()`.
    /// 4. Evaluates [`SensorZone`] over alive entities and publishes [`SensorEvent`]s to [`EventBus`].
    /// 5. Prunes dead entities and propagates [`SceneHierarchy`] if enabled.
    /// 6. Runs `PostUpdate` and `Cleanup` systems on `sim.world_mut()`.
    pub fn step(&mut self, inputs: &[InputFrame]) -> Result<EngineStepOutput, SimError> {
        let mut systems_executed = 0usize;

        systems_executed += self
            .schedule
            .run_stage(self.sim.world_mut(), SystemStage::PreUpdate)
            .map_err(|err| SimError::Ecs(err.to_string()))?;
        systems_executed += self
            .schedule
            .run_stage(self.sim.world_mut(), SystemStage::Update)
            .map_err(|err| SimError::Ecs(err.to_string()))?;

        let step = self.sim.step(inputs);

        systems_executed += self
            .schedule
            .run_stage(self.sim.world_mut(), SystemStage::Physics)
            .map_err(|err| SimError::Ecs(err.to_string()))?;

        let sensor_events = self.evaluate_sensors();

        if self.hierarchy_propagation_enabled {
            let _written = propagate_scene_hierarchy(self.sim.world_mut(), &mut self.hierarchy);
        }

        systems_executed += self
            .schedule
            .run_stage(self.sim.world_mut(), SystemStage::PostUpdate)
            .map_err(|err| SimError::Ecs(err.to_string()))?;
        systems_executed += self
            .schedule
            .run_stage(self.sim.world_mut(), SystemStage::Cleanup)
            .map_err(|err| SimError::Ecs(err.to_string()))?;

        Ok(EngineStepOutput {
            step,
            sensor_events,
            systems_executed,
        })
    }

    fn evaluate_sensors(&mut self) -> Vec<SensorEvent> {
        if self.sensors.sensor_count() == 0 {
            return Vec::new();
        }

        let world = self.sim.world();
        self.entity_layers.retain(|eid, _| world.is_alive(*eid));

        let has_transform2d = world.registry().get_by_name("core.transform2d").is_some();
        let has_collider2d = world.registry().get_by_name("core.collider2d").is_some();
        let alive = world.alive_entities();
        let mut samples = Vec::with_capacity(alive.len());

        for eid in alive {
            let Some(pos) = self.entity_world_position(eid, has_transform2d) else {
                continue;
            };
            let layer_mask = self.resolve_entity_layer_mask(eid, has_collider2d);
            let packed_id = EntityKey::from_parts(eid.index, eid.r#gen).raw();
            samples.push((packed_id, pos, layer_mask));
        }

        let events = self.sensors.update(&samples);
        let tick = self.sim.tick();
        for &event in &events {
            self.event_bus.publish(tick, event);
            self.sim.world_mut().event_bus_mut().publish(tick, event);
        }
        events
    }

    fn entity_world_position(&self, eid: EntityId, has_transform2d: bool) -> Option<Vec2> {
        let key = EntityKey::from_parts(eid.index, eid.r#gen);
        if let Some(body) = self.sim.physics().body_state(key) {
            return Some(body.position);
        }
        let world = self.sim.world();
        if let Some(global) = world.get::<GlobalTransform2D>(eid) {
            return Some(global_to_world_pos(global));
        }
        if has_transform2d
            && let Ok(Some(tf)) = world.get_component_json(eid, "core.transform2d")
            && let (Some(x), Some(y)) = (
                tf.get("x").and_then(serde_json::Value::as_f64),
                tf.get("y").and_then(serde_json::Value::as_f64),
            )
        {
            return Some(Vec2::new(x as f32, y as f32));
        }
        world.get::<LocalTransform2D>(eid).map(|local| {
            Vec2::new(
                bp_to_world_f32(local.pos_x_bp),
                bp_to_world_f32(local.pos_y_bp),
            )
        })
    }

    fn resolve_entity_layer_mask(&self, eid: EntityId, has_collider2d: bool) -> u32 {
        if let Some(&mask) = self.entity_layers.get(&eid) {
            return mask;
        }
        if has_collider2d
            && let Ok(Some(collider)) = self.sim.world().get_component_json(eid, "core.collider2d")
            && let Some(layer_name) = collider.get("layer").and_then(serde_json::Value::as_str)
            && let Some(bit) = self.layers.layer_bit(layer_name)
        {
            return bit;
        }
        u32::MAX
    }

    /// Returns a shared reference to the underlying [`SimWorld`].
    #[must_use]
    pub const fn sim(&self) -> &SimWorld {
        &self.sim
    }

    /// Returns a mutable reference to the underlying [`SimWorld`].
    pub fn sim_mut(&mut self) -> &mut SimWorld {
        &mut self.sim
    }

    /// Consumes this [`EngineApp`] and returns the inner [`SimWorld`].
    #[must_use]
    pub fn into_sim(self) -> SimWorld {
        self.sim
    }

    /// Returns a shared reference to the [`SceneHierarchy`].
    #[must_use]
    pub const fn hierarchy(&self) -> &SceneHierarchy {
        &self.hierarchy
    }

    /// Returns a mutable reference to the [`SceneHierarchy`].
    pub fn hierarchy_mut(&mut self) -> &mut SceneHierarchy {
        &mut self.hierarchy
    }

    /// Returns a shared reference to the [`SensorZone`].
    #[must_use]
    pub const fn sensors(&self) -> &SensorZone {
        &self.sensors
    }

    /// Returns a mutable reference to the [`SensorZone`].
    pub fn sensors_mut(&mut self) -> &mut SensorZone {
        &mut self.sensors
    }

    /// Returns a shared reference to the [`EventBus`].
    #[must_use]
    pub const fn event_bus(&self) -> &EventBus {
        &self.event_bus
    }

    /// Returns a mutable reference to the [`EventBus`].
    pub fn event_bus_mut(&mut self) -> &mut EventBus {
        &mut self.event_bus
    }

    /// Returns a shared reference to the [`SystemSchedule`].
    #[must_use]
    pub const fn schedule(&self) -> &SystemSchedule {
        &self.schedule
    }

    /// Returns a shared reference to the [`CollisionLayerMatrix`].
    #[must_use]
    pub const fn layers(&self) -> &CollisionLayerMatrix {
        &self.layers
    }

    /// Returns a mutable reference to the [`CollisionLayerMatrix`].
    pub fn layers_mut(&mut self) -> &mut CollisionLayerMatrix {
        &mut self.layers
    }

    /// Assigns an explicit collision layer bitmask to `entity` for [`SensorZone`] filtering.
    pub fn set_entity_layer_mask(&mut self, entity: EntityId, mask: u32) {
        self.entity_layers.insert(entity, mask);
    }

    /// Removes any explicit collision layer bitmask override for `entity`.
    pub fn clear_entity_layer_mask(&mut self, entity: EntityId) -> Option<u32> {
        self.entity_layers.remove(&entity)
    }

    /// Returns whether automatic [`SceneHierarchy`] propagation is enabled on [`Self::step`].
    #[must_use]
    pub const fn hierarchy_propagation_enabled(&self) -> bool {
        self.hierarchy_propagation_enabled
    }

    /// Enables or disables automatic [`SceneHierarchy`] propagation on [`Self::step`].
    pub fn set_hierarchy_propagation(&mut self, enabled: bool) {
        self.hierarchy_propagation_enabled = enabled;
    }

    /// Returns the registered plugin names in registration order.
    #[must_use]
    pub fn plugins(&self) -> &[&'static str] {
        &self.plugins
    }
}
