//! Deterministic goal-oriented action planning (GOAP).
//!
//! [`GoapPlanner`] runs A* over canonical [`GoapWorldState`] keys using an
//! admissible relaxed heuristic, deterministic tie-breaking, and a bounded
//! expansion budget. All state maps and frontier ordering are canonical, so
//! identical inputs always produce identical plans and traces.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum number of expanded search states for [`GoapPlanner`].
pub const DEFAULT_GOAP_MAX_EXPANSIONS: usize = 4_096;

/// Errors returned while validating or executing a GOAP plan search.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum GoapError {
    /// An action failed validation (empty name, zero cost, or duplicate name).
    #[error("invalid GOAP action `{action}`: {reason}")]
    InvalidAction {
        /// Offending action name.
        action: String,
        /// Human-readable validation failure.
        reason: String,
    },
    /// The planner configuration is invalid.
    #[error("invalid GOAP planner config for `{field}`: {reason}")]
    InvalidConfig {
        /// Configuration field name.
        field: String,
        /// Human-readable validation failure.
        reason: String,
    },
    /// The bounded expansion budget was exhausted before a goal state was reached.
    #[error("GOAP search exceeded expansion budget ({expanded_states}/{max_expansions})")]
    ExpansionLimitExceeded {
        /// Number of states expanded so far.
        expanded_states: usize,
        /// Configured expansion budget.
        max_expansions: usize,
    },
    /// No action sequence can reach the goal from the start state.
    #[error("GOAP goal is unreachable after expanding {expanded_states} states")]
    Unreachable {
        /// Number of states expanded before the frontier was exhausted.
        expanded_states: usize,
    },
    /// Accumulated plan cost does not fit in the public `u32` cost field.
    #[error("GOAP plan cost overflowed u32")]
    CostOverflow,
}

/// Deterministic boolean world state (also used for preconditions, effects, and goals).
///
/// Missing facts are treated as `false` by [`GoapWorldState::satisfies`] and
/// [`GoapWorldState::matches`]. Effects with `false` explicitly clear a fact.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoapWorldState {
    facts: BTreeMap<String, bool>,
}

impl GoapWorldState {
    /// Creates an empty world state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            facts: BTreeMap::new(),
        }
    }

    /// Builds a state from `(key, value)` pairs; later duplicates win.
    #[must_use]
    pub fn from_pairs<I, K>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, bool)>,
        K: Into<String>,
    {
        let mut state = Self::new();
        for (key, value) in pairs {
            state.set(key, value);
        }
        state
    }

    /// Sets `key` to `value` and returns `&mut Self` for chaining.
    pub fn set(&mut self, key: impl Into<String>, value: bool) -> &mut Self {
        self.facts.insert(key.into(), value);
        self
    }

    /// Builder-style variant of [`Self::set`].
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: bool) -> Self {
        self.set(key, value);
        self
    }

    /// Returns the explicit value stored for `key`, if any.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<bool> {
        self.facts.get(key).copied()
    }

    /// Returns the value for `key`, treating missing facts as `false`.
    #[must_use]
    pub fn is_true(&self, key: &str) -> bool {
        self.get(key).unwrap_or(false)
    }

    /// Returns `true` when `key` has the requested truth value (missing is `false`).
    #[must_use]
    pub fn matches(&self, key: &str, value: bool) -> bool {
        self.is_true(key) == value
    }

    /// Returns `true` when every condition in `required` matches this state.
    #[must_use]
    pub fn satisfies(&self, required: &Self) -> bool {
        required
            .facts
            .iter()
            .all(|(key, value)| self.matches(key, *value))
    }

    /// Applies `effects` on top of this state, setting every listed fact explicitly.
    #[must_use]
    pub fn apply(&self, effects: &Self) -> Self {
        let mut next = self.clone();
        for (key, value) in &effects.facts {
            next.facts.insert(key.clone(), *value);
        }
        next
    }

    /// Canonical encoding of the facts that are `true` in sorted key order.
    ///
    /// Because missing and `false` facts are semantically identical, both map to
    /// the same key. Length prefixes make the encoding unambiguous for any key.
    #[must_use]
    pub fn canonical_key(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.facts {
            if *value {
                out.push_str(&key.len().to_string());
                out.push(':');
                out.push_str(key);
                out.push(';');
            }
        }
        out
    }

    /// Iterates explicit facts in deterministic key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
        self.facts.iter().map(|(key, value)| (key.as_str(), *value))
    }
}

/// Deterministic GOAP action with required preconditions, effects, and cost.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoapAction {
    /// Unique action identifier used in plans and deterministic tie-breaking.
    pub name: String,
    /// World-state conditions that must hold before the action can run.
    pub preconditions: GoapWorldState,
    /// Facts written when the action runs (`false` deletes/clears the fact).
    pub effects: GoapWorldState,
    /// Positive action cost (`>= 1`, validated by [`GoapPlanner::plan`]).
    pub cost: u32,
}

impl GoapAction {
    /// Constructs an action description.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        preconditions: GoapWorldState,
        effects: GoapWorldState,
        cost: u32,
    ) -> Self {
        Self {
            name: name.into(),
            preconditions,
            effects,
            cost,
        }
    }
}

/// Successful deterministic GOAP plan with reconstructed state trace.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoapPlan {
    /// Ordered action names to execute.
    pub actions: Vec<String>,
    /// Sum of action costs along the plan.
    pub total_cost: u32,
    /// Number of states expanded during A* search.
    pub expanded_states: usize,
    /// Number of distinct canonical states discovered during search.
    pub visited_states: usize,
    /// World states along the plan (`len == actions.len() + 1`), starting at the start state.
    pub states: Vec<GoapWorldState>,
}

/// Bounded deterministic A* GOAP planner.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoapPlanner {
    /// Maximum number of states that may be expanded in one search.
    pub max_expansions: usize,
}

impl Default for GoapPlanner {
    fn default() -> Self {
        Self::new(DEFAULT_GOAP_MAX_EXPANSIONS)
    }
}

impl GoapPlanner {
    /// Creates a planner with the given expansion budget.
    #[must_use]
    pub const fn new(max_expansions: usize) -> Self {
        Self { max_expansions }
    }

    /// Finds the cheapest action sequence from `start` to a state satisfying `goal`.
    ///
    /// Actions are validated, then canonically sorted by name so the result is
    /// independent of input order. Equal-cost ties are resolved by A* frontier
    /// ordering (`f`, then relaxed `h`, then `g`, then canonical state key) and
    /// canonical action order. States are reopened if a cheaper path is found.
    pub fn plan(
        &self,
        start: &GoapWorldState,
        goal: &GoapWorldState,
        actions: &[GoapAction],
    ) -> Result<GoapPlan, GoapError> {
        if self.max_expansions == 0 {
            return Err(GoapError::InvalidConfig {
                field: "max_expansions".to_string(),
                reason: "must be > 0".to_string(),
            });
        }
        let ordered = validate_actions(actions)?;
        if start.satisfies(goal) {
            return Ok(GoapPlan {
                actions: Vec::new(),
                total_cost: 0,
                expanded_states: 0,
                visited_states: 1,
                states: vec![start.clone()],
            });
        }

        let min_effect_costs = collect_min_effect_costs(&ordered);
        let start_key = start.canonical_key();
        let Some(start_h) = heuristic(start, goal, &min_effect_costs) else {
            return Err(GoapError::Unreachable { expanded_states: 0 });
        };

        let mut infos: BTreeMap<String, NodeInfo> = BTreeMap::new();
        infos.insert(
            start_key.clone(),
            NodeInfo {
                state: start.clone(),
                g: 0,
                parent: None,
            },
        );
        let mut open = BinaryHeap::new();
        open.push(OpenEntry {
            f: start_h,
            h: start_h,
            g: 0,
            key: start_key,
        });

        let mut expanded_states = 0usize;
        let goal_key = loop {
            let Some(entry) = open.pop() else {
                return Err(GoapError::Unreachable { expanded_states });
            };
            let Some(info) = infos.get(&entry.key) else {
                continue;
            };
            if entry.g != info.g {
                continue;
            }
            if info.state.satisfies(goal) {
                break entry.key;
            }
            if expanded_states >= self.max_expansions {
                return Err(GoapError::ExpansionLimitExceeded {
                    expanded_states,
                    max_expansions: self.max_expansions,
                });
            }
            expanded_states += 1;

            let state = info.state.clone();
            let base_g = info.g;
            let parent_key = entry.key;
            for (action_index, action) in ordered.iter().enumerate() {
                if !state.satisfies(&action.preconditions) {
                    continue;
                }
                let next_state = state.apply(&action.effects);
                let next_key = next_state.canonical_key();
                if next_key == parent_key {
                    continue;
                }
                let Some(next_g) = base_g.checked_add(u64::from(action.cost)) else {
                    return Err(GoapError::CostOverflow);
                };
                if infos.get(&next_key).is_some_and(|node| node.g <= next_g) {
                    continue;
                }
                let Some(next_h) = heuristic(&next_state, goal, &min_effect_costs) else {
                    continue;
                };
                infos.insert(
                    next_key.clone(),
                    NodeInfo {
                        state: next_state,
                        g: next_g,
                        parent: Some((parent_key.clone(), action_index)),
                    },
                );
                open.push(OpenEntry {
                    f: next_g.saturating_add(next_h),
                    h: next_h,
                    g: next_g,
                    key: next_key,
                });
            }
        };

        reconstruct_plan(start, &goal_key, &infos, &ordered, expanded_states)
    }
}

fn validate_actions(actions: &[GoapAction]) -> Result<Vec<&GoapAction>, GoapError> {
    let mut ordered: Vec<&GoapAction> = actions.iter().collect();
    ordered.sort_by(|a, b| a.name.cmp(&b.name));
    for (index, action) in ordered.iter().enumerate() {
        if action.name.is_empty() {
            return Err(GoapError::InvalidAction {
                action: action.name.clone(),
                reason: "name must not be empty".to_string(),
            });
        }
        if action.cost == 0 {
            return Err(GoapError::InvalidAction {
                action: action.name.clone(),
                reason: "cost must be >= 1".to_string(),
            });
        }
        if index > 0 && ordered[index - 1].name == action.name {
            return Err(GoapError::InvalidAction {
                action: action.name.clone(),
                reason: "duplicate action name".to_string(),
            });
        }
    }
    Ok(ordered)
}

fn collect_min_effect_costs(actions: &[&GoapAction]) -> BTreeMap<(String, bool), u64> {
    let mut costs = BTreeMap::new();
    for action in actions {
        let cost = u64::from(action.cost);
        for (key, value) in &action.effects.facts {
            let slot = costs.entry((key.clone(), *value)).or_insert(cost);
            if cost < *slot {
                *slot = cost;
            }
        }
    }
    costs
}

/// Admissible heuristic: the largest, over unmet goal facts, of the cheapest
/// action cost that can write that fact. Returns `None` when some unmet fact
/// can never be written by any action (a dead state).
///
/// It can be inconsistent when one action writes several goal facts, so the
/// search reopens states whose best-known `g` improves.
fn heuristic(
    state: &GoapWorldState,
    goal: &GoapWorldState,
    min_effect_costs: &BTreeMap<(String, bool), u64>,
) -> Option<u64> {
    let mut h = 0u64;
    for (key, required) in &goal.facts {
        if !state.matches(key, *required) {
            let cost = *min_effect_costs.get(&(key.clone(), *required))?;
            if cost > h {
                h = cost;
            }
        }
    }
    Some(h)
}

#[derive(Clone, Debug)]
struct NodeInfo {
    state: GoapWorldState,
    g: u64,
    parent: Option<(String, usize)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct OpenEntry {
    f: u64,
    h: u64,
    g: u64,
    key: String,
}

impl Ord for OpenEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed ordering turns `BinaryHeap` (a max-heap) into a min-heap:
        // lowest f, then lowest h, then lowest g, then lexicographically lowest key.
        other
            .f
            .cmp(&self.f)
            .then_with(|| other.h.cmp(&self.h))
            .then_with(|| other.g.cmp(&self.g))
            .then_with(|| other.key.cmp(&self.key))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn reconstruct_plan(
    start: &GoapWorldState,
    goal_key: &str,
    infos: &BTreeMap<String, NodeInfo>,
    ordered_actions: &[&GoapAction],
    expanded_states: usize,
) -> Result<GoapPlan, GoapError> {
    let mut action_indices = Vec::new();
    let mut cursor = goal_key.to_string();
    while let Some(info) = infos.get(&cursor) {
        let Some((parent_key, action_index)) = &info.parent else {
            break;
        };
        action_indices.push(*action_index);
        cursor = parent_key.clone();
    }
    action_indices.reverse();

    let mut actions = Vec::with_capacity(action_indices.len());
    let mut states = Vec::with_capacity(action_indices.len() + 1);
    let mut current = start.clone();
    states.push(current.clone());
    let mut total_cost = 0u64;
    for action_index in action_indices {
        let action = ordered_actions[action_index];
        current = current.apply(&action.effects);
        states.push(current.clone());
        actions.push(action.name.clone());
        total_cost = total_cost
            .checked_add(u64::from(action.cost))
            .ok_or(GoapError::CostOverflow)?;
    }
    let total_cost = u32::try_from(total_cost).map_err(|_| GoapError::CostOverflow)?;
    Ok(GoapPlan {
        actions,
        total_cost,
        expanded_states,
        visited_states: infos.len(),
        states,
    })
}
