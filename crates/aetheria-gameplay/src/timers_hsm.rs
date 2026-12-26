//! Deterministic fixed-tick timers, cooldown tracking, and hierarchical state machines.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Basis-point denominator representing 100% progress (`10_000` bp).
pub const PROGRESS_FULL_BP: u16 = 10_000;

/// Deterministic fixed-tick countdown timer with optional auto-repeat.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimTimer {
    /// Configured timer period in fixed simulation ticks.
    pub duration_ticks: u64,
    /// Remaining ticks until completion.
    pub remaining_ticks: u64,
    /// When `true`, completion automatically reloads `remaining_ticks = duration_ticks`.
    pub repeating: bool,
}

impl SimTimer {
    /// Creates a timer initialized to its full `duration_ticks`.
    #[must_use]
    pub const fn new(duration_ticks: u64, repeating: bool) -> Self {
        Self {
            duration_ticks,
            remaining_ticks: duration_ticks,
            repeating,
        }
    }

    /// Creates a non-repeating (one-shot) timer.
    #[must_use]
    pub const fn one_shot(duration_ticks: u64) -> Self {
        Self::new(duration_ticks, false)
    }

    /// Creates an auto-repeating timer.
    #[must_use]
    pub const fn repeating(duration_ticks: u64) -> Self {
        Self::new(duration_ticks, true)
    }

    /// Returns `true` when `remaining_ticks == 0`.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.remaining_ticks == 0
    }

    /// Advances the timer by one fixed tick.
    ///
    /// Returns `true` on the tick the timer reaches zero. Repeating timers
    /// automatically reload `duration_ticks` when they fire.
    pub fn tick(&mut self) -> bool {
        if self.duration_ticks == 0 || self.remaining_ticks == 0 {
            return false;
        }
        self.remaining_ticks -= 1;
        if self.remaining_ticks == 0 {
            if self.repeating {
                self.remaining_ticks = self.duration_ticks;
            }
            return true;
        }
        false
    }

    /// Resets `remaining_ticks` back to `duration_ticks`.
    pub fn reset(&mut self) {
        self.remaining_ticks = self.duration_ticks;
    }

    /// Returns elapsed progress in basis points (`0..=10_000`).
    #[must_use]
    pub fn progress_bp(&self) -> u16 {
        if self.duration_ticks == 0 {
            return PROGRESS_FULL_BP;
        }
        let elapsed = self.duration_ticks.saturating_sub(self.remaining_ticks);
        let bp =
            (u128::from(elapsed) * u128::from(PROGRESS_FULL_BP)) / u128::from(self.duration_ticks);
        bp.min(u128::from(PROGRESS_FULL_BP)) as u16
    }
}

/// Deterministic `BTreeMap`-backed cooldown tracker keyed by string identifier.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct CooldownBank {
    entries: BTreeMap<String, u64>,
}

impl CooldownBank {
    /// Creates an empty cooldown bank.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Starts (or replaces) a cooldown for `id` lasting `ticks`.
    ///
    /// Starting with `0` ticks removes any active cooldown entry.
    pub fn start(&mut self, id: impl Into<String>, ticks: u64) {
        let id = id.into();
        if ticks == 0 {
            self.entries.remove(&id);
        } else {
            self.entries.insert(id, ticks);
        }
    }

    /// Returns `true` when `id` has no remaining cooldown ticks.
    #[must_use]
    pub fn is_ready(&self, id: &str) -> bool {
        self.remaining(id) == 0
    }

    /// Returns the remaining cooldown ticks for `id` (`0` when ready).
    #[must_use]
    pub fn remaining(&self, id: &str) -> u64 {
        self.entries.get(id).copied().unwrap_or(0)
    }

    /// Advances all active cooldowns by one tick, removing entries that reach zero.
    pub fn tick_all(&mut self) {
        self.entries.retain(|_, remaining| {
            *remaining = remaining.saturating_sub(1);
            *remaining > 0
        });
    }

    /// Removes a single cooldown entry and returns its previous remaining ticks.
    pub fn remove(&mut self, id: &str) -> u64 {
        self.entries.remove(id).unwrap_or(0)
    }

    /// Clears all active cooldown entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns the number of active (non-zero) cooldowns.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no cooldowns are active.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns all active cooldown identifiers in canonical sorted order.
    #[must_use]
    pub fn active_ids(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }
}

/// Errors returned while constructing or validating an [`Hsm`].
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum HsmError {
    /// No states were provided to the state machine.
    #[error("hierarchical state machine requires at least one state")]
    EmptyStates,
    /// Two states shared the same identifier.
    #[error("duplicate HSM state `{0}`")]
    DuplicateState(String),
    /// A state, transition, or initial state referenced an unknown state ID.
    #[error("unknown HSM state `{0}`")]
    UnknownState(String),
    /// A state referenced a parent state ID that does not exist.
    #[error("HSM state `{state}` references unknown parent `{parent}`")]
    UnknownParent {
        /// Child state ID.
        state: String,
        /// Missing parent state ID.
        parent: String,
    },
    /// Parent links form a cycle (including self-parenting).
    #[error("cyclic HSM parent hierarchy detected: {}", .0.join(" -> "))]
    CycleDetected(Vec<String>),
}

/// State node in a hierarchical finite state machine.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct HsmState {
    /// Unique state identifier.
    pub id: String,
    /// Optional parent state identifier (`None` for root states).
    pub parent: Option<String>,
}

impl HsmState {
    /// Creates a root state with no parent.
    #[must_use]
    pub fn root(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            parent: None,
        }
    }

    /// Creates a child state nested under `parent`.
    #[must_use]
    pub fn child(id: impl Into<String>, parent: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            parent: Some(parent.into()),
        }
    }
}

/// Transition rule triggered by a named event from `from` (or any descendant) to `to`.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct HsmTransition {
    /// Source state ID (matches exact state or ancestor during event bubbling).
    pub from: String,
    /// Event identifier triggering this transition.
    pub event: String,
    /// Destination state ID.
    pub to: String,
}

impl HsmTransition {
    /// Creates a new transition descriptor.
    #[must_use]
    pub fn new(from: impl Into<String>, event: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            event: event.into(),
            to: to.into(),
        }
    }
}

/// Deterministic outcome returned by [`Hsm::trigger`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HsmTransitionReport {
    /// Whether any state along the active hierarchy handled the event.
    pub handled: bool,
    /// State ID (current or ancestor) whose transition matched, if handled.
    pub source: Option<String>,
    /// States exited in order from innermost active state up to the LCA child.
    pub exited: Vec<String>,
    /// States entered in order from the LCA child down to the target state.
    pub entered: Vec<String>,
    /// Active state ID after processing the event.
    pub current: String,
}

/// Deterministic hierarchical finite state machine with ancestor-bubble event dispatch
/// and lowest-common-ancestor (LCA) entry/exit path calculation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Hsm {
    states: BTreeMap<String, HsmState>,
    transitions: BTreeMap<String, BTreeMap<String, String>>,
    current: String,
}

impl Hsm {
    /// Constructs and validates an [`Hsm`].
    pub fn new(
        states: Vec<HsmState>,
        transitions: Vec<HsmTransition>,
        initial: impl Into<String>,
    ) -> Result<Self, HsmError> {
        if states.is_empty() {
            return Err(HsmError::EmptyStates);
        }
        let mut state_map = BTreeMap::new();
        for state in states {
            if state_map.contains_key(&state.id) {
                return Err(HsmError::DuplicateState(state.id));
            }
            state_map.insert(state.id.clone(), state);
        }

        let mut trans_map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for tr in transitions {
            trans_map
                .entry(tr.from)
                .or_default()
                .insert(tr.event, tr.to);
        }

        let hsm = Self {
            states: state_map,
            transitions: trans_map,
            current: initial.into(),
        };
        hsm.validate()?;
        Ok(hsm)
    }

    /// Validates state existence, parent references, absence of parent cycles,
    /// initial/current state membership, and transition endpoints.
    pub fn validate(&self) -> Result<(), HsmError> {
        if self.states.is_empty() {
            return Err(HsmError::EmptyStates);
        }
        if !self.states.contains_key(&self.current) {
            return Err(HsmError::UnknownState(self.current.clone()));
        }

        for (id, state) in &self.states {
            if let Some(parent) = &state.parent
                && !self.states.contains_key(parent)
            {
                return Err(HsmError::UnknownParent {
                    state: id.clone(),
                    parent: parent.clone(),
                });
            }
        }

        let mut validated: BTreeSet<&str> = BTreeSet::new();
        for id in self.states.keys() {
            if validated.contains(id.as_str()) {
                continue;
            }
            let mut chain: Vec<&str> = Vec::new();
            let mut cursor: Option<&str> = Some(id.as_str());
            while let Some(node) = cursor {
                if let Some(pos) = chain.iter().position(|&s| s == node) {
                    let mut cycle: Vec<String> =
                        chain[pos..].iter().map(|s| (*s).to_string()).collect();
                    cycle.push(node.to_string());
                    return Err(HsmError::CycleDetected(cycle));
                }
                if validated.contains(node) {
                    break;
                }
                chain.push(node);
                cursor = self.states.get(node).and_then(|s| s.parent.as_deref());
            }
            for node in chain {
                validated.insert(node);
            }
        }

        for (from, events) in &self.transitions {
            if !self.states.contains_key(from) {
                return Err(HsmError::UnknownState(from.clone()));
            }
            for to in events.values() {
                if !self.states.contains_key(to) {
                    return Err(HsmError::UnknownState(to.clone()));
                }
            }
        }
        Ok(())
    }

    /// Returns the active leaf/current state identifier.
    #[must_use]
    pub fn current(&self) -> &str {
        &self.current
    }

    /// Returns the active state ancestry from root down to `current`.
    #[must_use]
    pub fn active_path(&self) -> Vec<String> {
        self.path_to_root(&self.current)
    }

    /// Returns `true` if `state_id` equals `current` or is an ancestor of `current`.
    #[must_use]
    pub fn is_in_state(&self, state_id: &str) -> bool {
        let mut cursor = Some(self.current.as_str());
        while let Some(node) = cursor {
            if node == state_id {
                return true;
            }
            cursor = self.states.get(node).and_then(|s| s.parent.as_deref());
        }
        false
    }

    /// Dispatches `event` starting from `current`, bubbling up through parent states
    /// until a matching transition is found. Computes deterministic LCA exit/entry paths.
    pub fn trigger(&mut self, event: &str) -> HsmTransitionReport {
        let mut cursor = Some(self.current.as_str());
        let mut matched: Option<(String, String)> = None;

        while let Some(node) = cursor {
            if let Some(target) = self.transitions.get(node).and_then(|e| e.get(event)) {
                matched = Some((node.to_string(), target.clone()));
                break;
            }
            cursor = self.states.get(node).and_then(|s| s.parent.as_deref());
        }

        let Some((source, target)) = matched else {
            return HsmTransitionReport {
                handled: false,
                source: None,
                exited: Vec::new(),
                entered: Vec::new(),
                current: self.current.clone(),
            };
        };

        let (exited, entered) = if self.current == target {
            (vec![self.current.clone()], vec![target.clone()])
        } else {
            let from_path = self.path_to_root(&self.current);
            let to_path = self.path_to_root(&target);
            let lca = from_path
                .iter()
                .zip(to_path.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let exited: Vec<String> = from_path[lca..].iter().rev().cloned().collect();
            let entered: Vec<String> = to_path[lca..].to_vec();
            (exited, entered)
        };

        self.current = target;
        HsmTransitionReport {
            handled: true,
            source: Some(source),
            exited,
            entered,
            current: self.current.clone(),
        }
    }

    fn path_to_root(&self, state_id: &str) -> Vec<String> {
        let mut path = Vec::new();
        let mut cursor = Some(state_id);
        let mut steps = 0usize;
        let limit = self.states.len().saturating_add(1);
        while let Some(node) = cursor {
            if steps >= limit {
                break;
            }
            path.push(node.to_string());
            cursor = self.states.get(node).and_then(|s| s.parent.as_deref());
            steps += 1;
        }
        path.reverse();
        path
    }
}
