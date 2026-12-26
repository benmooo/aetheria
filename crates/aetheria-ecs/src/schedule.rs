//! Deterministic staged system schedule with Kahn's topological ordering.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use thiserror::Error;

use crate::world::World;

/// Ordered simulation execution stage.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum SystemStage {
    /// Input sampling and pre-frame preparation.
    PreUpdate,
    /// Core gameplay logic and state updates.
    Update,
    /// Physics integration and collision resolution.
    Physics,
    /// Derived transforms, observers, and post-step sync.
    PostUpdate,
    /// Deferred cleanup and end-of-tick housekeeping.
    Cleanup,
}

impl SystemStage {
    /// All stages in canonical execution order.
    pub const ALL: [Self; 5] = [
        Self::PreUpdate,
        Self::Update,
        Self::Physics,
        Self::PostUpdate,
        Self::Cleanup,
    ];
}

/// Errors produced while registering or resolving a [`SystemSchedule`].
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum ScheduleError {
    /// Two systems were registered with the same name.
    #[error("duplicate system `{0}`")]
    DuplicateSystem(String),
    /// A system declared an `after` dependency that is not registered.
    #[error("system `{system}` depends on missing system `{dependency}`")]
    MissingDependency {
        /// Dependent system name.
        system: String,
        /// Missing prerequisite system name.
        dependency: String,
    },
    /// A dependency cycle (including self-dependency or backward cross-stage dependency) was found.
    #[error("cyclic system dependency detected: {}", .0.join(" -> "))]
    CycleDetected(Vec<String>),
}

type SystemFn = Box<dyn Fn(&mut World)>;

struct SystemEntry {
    stage: SystemStage,
    after: BTreeSet<String>,
    func: SystemFn,
}

/// Deterministic system scheduler executing named systems grouped by [`SystemStage`]
/// and ordered via Kahn's topological sort with lexicographic tie-breaking.
#[derive(Default)]
pub struct SystemSchedule {
    systems: BTreeMap<String, SystemEntry>,
}

impl fmt::Debug for SystemSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (name, entry) in &self.systems {
            map.entry(name, &(entry.stage, &entry.after));
        }
        map.finish()
    }
}

impl SystemSchedule {
    /// Creates an empty [`SystemSchedule`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            systems: BTreeMap::new(),
        }
    }

    /// Returns the number of registered systems.
    #[must_use]
    pub fn len(&self) -> usize {
        self.systems.len()
    }

    /// Returns `true` when no systems are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// Returns `true` if a system with `name` is registered.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.systems.contains_key(name)
    }

    /// Registers a named system in `stage` that must execute after all systems in `after`.
    pub fn add_system<F>(
        &mut self,
        name: impl Into<String>,
        stage: SystemStage,
        after: &[&str],
        system: F,
    ) -> Result<&mut Self, ScheduleError>
    where
        F: Fn(&mut World) + 'static,
    {
        let name = name.into();
        if self.systems.contains_key(&name) {
            return Err(ScheduleError::DuplicateSystem(name));
        }
        let after_set: BTreeSet<String> = after.iter().map(|s| (*s).to_string()).collect();
        self.systems.insert(
            name,
            SystemEntry {
                stage,
                after: after_set,
                func: Box::new(system),
            },
        );
        Ok(self)
    }

    /// Resolves and returns the deterministic execution order across all stages.
    pub fn execution_order(&self) -> Result<Vec<(&str, SystemStage)>, ScheduleError> {
        self.validate_dependencies()?;

        let mut order: Vec<(&str, SystemStage)> = Vec::with_capacity(self.systems.len());
        for stage in SystemStage::ALL {
            let stage_order = self.sort_stage(stage)?;
            for name in stage_order {
                order.push((name, stage));
            }
        }
        Ok(order)
    }

    /// Validates the schedule and runs every registered system in deterministic order.
    ///
    /// Returns the number of systems executed.
    pub fn run(&self, world: &mut World) -> Result<usize, ScheduleError> {
        let order: Vec<String> = self
            .execution_order()?
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect();
        let count = order.len();
        for name in &order {
            if let Some(entry) = self.systems.get(name) {
                (entry.func)(world);
            }
        }
        Ok(count)
    }

    /// Validates the schedule and runs only systems belonging to `stage` in deterministic order.
    ///
    /// Returns the number of systems executed in `stage`.
    pub fn run_stage(&self, world: &mut World, stage: SystemStage) -> Result<usize, ScheduleError> {
        self.validate_dependencies()?;
        let order: Vec<String> = self
            .sort_stage(stage)?
            .into_iter()
            .map(ToString::to_string)
            .collect();
        let count = order.len();
        for name in &order {
            if let Some(entry) = self.systems.get(name) {
                (entry.func)(world);
            }
        }
        Ok(count)
    }

    fn validate_dependencies(&self) -> Result<(), ScheduleError> {
        for (name, entry) in &self.systems {
            for dep in &entry.after {
                let Some(dep_entry) = self.systems.get(dep) else {
                    return Err(ScheduleError::MissingDependency {
                        system: name.clone(),
                        dependency: dep.clone(),
                    });
                };
                if dep == name {
                    return Err(ScheduleError::CycleDetected(vec![
                        name.clone(),
                        dep.clone(),
                    ]));
                }
                if dep_entry.stage > entry.stage {
                    return Err(ScheduleError::CycleDetected(vec![
                        name.clone(),
                        dep.clone(),
                        name.clone(),
                    ]));
                }
            }
        }
        Ok(())
    }

    fn sort_stage(&self, stage: SystemStage) -> Result<Vec<&str>, ScheduleError> {
        let mut in_degree: BTreeMap<&str, usize> = BTreeMap::new();
        let mut dependents: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut stage_nodes: BTreeSet<&str> = BTreeSet::new();

        for (name, entry) in &self.systems {
            if entry.stage == stage {
                stage_nodes.insert(name.as_str());
                in_degree.insert(name.as_str(), 0);
                dependents.entry(name.as_str()).or_default();
            }
        }

        if stage_nodes.is_empty() {
            return Ok(Vec::new());
        }

        for &name in &stage_nodes {
            let entry = &self.systems[name];
            for dep in &entry.after {
                if stage_nodes.contains(dep.as_str()) {
                    dependents.entry(dep.as_str()).or_default().insert(name);
                    if let Some(deg) = in_degree.get_mut(name) {
                        *deg += 1;
                    }
                }
            }
        }

        let mut ready: BTreeSet<&str> = in_degree
            .iter()
            .filter_map(|(&name, &deg)| (deg == 0).then_some(name))
            .collect();
        let mut sorted: Vec<&str> = Vec::with_capacity(stage_nodes.len());

        while let Some(current) = ready.pop_first() {
            sorted.push(current);
            if let Some(children) = dependents.get(current) {
                for &child in children {
                    if let Some(deg) = in_degree.get_mut(child) {
                        *deg -= 1;
                        if *deg == 0 {
                            ready.insert(child);
                        }
                    }
                }
            }
        }

        if sorted.len() < stage_nodes.len() {
            let remaining: BTreeSet<&str> = in_degree
                .iter()
                .filter_map(|(&name, &deg)| (deg > 0).then_some(name))
                .collect();
            let cycle = find_cycle(&remaining, &self.systems);
            return Err(ScheduleError::CycleDetected(cycle));
        }

        Ok(sorted)
    }
}

/// Finds a deterministic dependency cycle among `remaining` nodes (following `after` edges).
fn find_cycle(remaining: &BTreeSet<&str>, systems: &BTreeMap<String, SystemEntry>) -> Vec<String> {
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut stack: Vec<&str> = Vec::new();
    let mut on_stack: BTreeMap<&str, usize> = BTreeMap::new();

    for &start in remaining {
        if visited.contains(start) {
            continue;
        }
        if let Some(cycle) = dfs_cycle(
            start,
            remaining,
            systems,
            &mut visited,
            &mut stack,
            &mut on_stack,
        ) {
            return cycle;
        }
    }

    remaining.iter().map(|s| (*s).to_string()).collect()
}

fn dfs_cycle<'a>(
    node: &'a str,
    remaining: &BTreeSet<&'a str>,
    systems: &'a BTreeMap<String, SystemEntry>,
    visited: &mut BTreeSet<&'a str>,
    stack: &mut Vec<&'a str>,
    on_stack: &mut BTreeMap<&'a str, usize>,
) -> Option<Vec<String>> {
    visited.insert(node);
    on_stack.insert(node, stack.len());
    stack.push(node);

    if let Some(entry) = systems.get(node) {
        for dep in &entry.after {
            let Some(&dep_ref) = remaining.get(dep.as_str()) else {
                continue;
            };
            if let Some(&pos) = on_stack.get(dep_ref) {
                let mut cycle: Vec<String> =
                    stack[pos..].iter().map(|s| (*s).to_string()).collect();
                cycle.push(dep_ref.to_string());
                return Some(cycle);
            }
            if !visited.contains(dep_ref)
                && let Some(cycle) =
                    dfs_cycle(dep_ref, remaining, systems, visited, stack, on_stack)
            {
                return Some(cycle);
            }
        }
    }

    stack.pop();
    on_stack.remove(node);
    None
}
