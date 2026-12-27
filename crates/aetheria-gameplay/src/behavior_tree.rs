//! Deterministic, fixed-tick behavior trees with resumable `Running` semantics
//! and a bounded, inspectable execution trace.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default maximum number of trace events retained for a single tick.
pub const DEFAULT_BT_TRACE_CAPACITY: usize = 256;

/// Outcome of ticking a behavior-tree node.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BtStatus {
    /// The node completed successfully during this tick.
    Success,
    /// The node failed during this tick.
    Failure,
    /// The node is still in progress and must be resumed on a later tick.
    Running,
}

/// Structural kind of a [`BtNode`], recorded in [`BtTraceEvent`]s.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BtNodeKind {
    /// Runs children left to right until one fails or runs; all succeeding yields success.
    Sequence,
    /// Runs children left to right until one succeeds or runs; all failing yields failure.
    Selector,
    /// Maps `Success` to `Failure` and `Failure` to `Success`; passes `Running` through.
    Inverter,
    /// Ticks its child up to `max_iterations` times, once per tree tick.
    Repeat,
    /// Reads a boolean flag from the blackboard (`false` when the flag is absent).
    Condition,
    /// Delegates to the action callback supplied to [`BehaviorTree::tick`].
    Action,
}

/// Deterministic behavior-tree node description.
///
/// The tree topology is static; mutable execution state (`Running` cursors and
/// repeat counts) lives inside [`BehaviorTree`], keyed by pre-order node id.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BtNode {
    /// Runs every child in order. Empty sequences succeed immediately.
    Sequence(Vec<BtNode>),
    /// Runs children until one succeeds. Empty selectors fail immediately.
    Selector(Vec<BtNode>),
    /// Inverts the success/failure outcome of its child.
    Inverter(Box<BtNode>),
    /// Ticks `child` once per tree tick until `max_iterations` successes.
    /// A child failure resets the iteration count; `max_iterations == 0` succeeds immediately.
    Repeat {
        /// Child subtree restarted after each successful iteration.
        child: Box<BtNode>,
        /// Number of successful child iterations required.
        max_iterations: u32,
    },
    /// Checks a blackboard flag. Missing flags evaluate to `false`.
    Condition {
        /// Blackboard flag key.
        key: String,
    },
    /// Invokes the tick action callback with this name.
    Action {
        /// Action identifier passed to the callback and recorded in traces.
        name: String,
    },
}

impl BtNode {
    /// Creates a [`BtNode::Sequence`].
    #[must_use]
    pub fn sequence(children: Vec<Self>) -> Self {
        Self::Sequence(children)
    }

    /// Creates a [`BtNode::Selector`].
    #[must_use]
    pub fn selector(children: Vec<Self>) -> Self {
        Self::Selector(children)
    }

    /// Creates a [`BtNode::Inverter`].
    #[must_use]
    pub fn inverter(child: Self) -> Self {
        Self::Inverter(Box::new(child))
    }

    /// Creates a [`BtNode::Repeat`].
    #[must_use]
    pub fn repeat(child: Self, max_iterations: u32) -> Self {
        Self::Repeat {
            child: Box::new(child),
            max_iterations,
        }
    }

    /// Creates a [`BtNode::Condition`] for blackboard `key`.
    #[must_use]
    pub fn condition(key: impl Into<String>) -> Self {
        Self::Condition { key: key.into() }
    }

    /// Creates a [`BtNode::Action`] named `name`.
    #[must_use]
    pub fn action(name: impl Into<String>) -> Self {
        Self::Action { name: name.into() }
    }

    /// Returns the structural kind of this node.
    #[must_use]
    pub fn kind(&self) -> BtNodeKind {
        match self {
            Self::Sequence(_) => BtNodeKind::Sequence,
            Self::Selector(_) => BtNodeKind::Selector,
            Self::Inverter(_) => BtNodeKind::Inverter,
            Self::Repeat { .. } => BtNodeKind::Repeat,
            Self::Condition { .. } => BtNodeKind::Condition,
            Self::Action { .. } => BtNodeKind::Action,
        }
    }
}

/// Deterministic boolean facts shared by condition nodes and actions.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BtBlackboard {
    flags: BTreeMap<String, bool>,
}

impl BtBlackboard {
    /// Creates an empty blackboard.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            flags: BTreeMap::new(),
        }
    }

    /// Sets `key` to `value`.
    pub fn set(&mut self, key: impl Into<String>, value: bool) {
        self.flags.insert(key.into(), value);
    }

    /// Returns the explicit value stored for `key`, if any.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<bool> {
        self.flags.get(key).copied()
    }

    /// Returns the stored value for `key`, treating absent flags as `false`.
    #[must_use]
    pub fn is_true(&self, key: &str) -> bool {
        self.get(key).unwrap_or(false)
    }

    /// Removes `key`, returning its previous value.
    pub fn remove(&mut self, key: &str) -> Option<bool> {
        self.flags.remove(key)
    }

    /// Clears all flags.
    pub fn clear(&mut self) {
        self.flags.clear();
    }

    /// Iterates flags in deterministic key order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
        self.flags.iter().map(|(key, value)| (key.as_str(), *value))
    }
}

/// One node evaluation recorded in a [`BtTrace`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BtTraceEvent {
    /// Stable pre-order node id assigned when the [`BehaviorTree`] was built.
    pub node_id: u32,
    /// Depth in the tree (`0` for the root).
    pub depth: u32,
    /// Structural node kind.
    pub kind: BtNodeKind,
    /// Condition key or action name; `None` for composite nodes.
    pub label: Option<String>,
    /// Outcome of evaluating this node during the tick.
    pub status: BtStatus,
}

/// Bounded, inspectable trace of the most recent [`BehaviorTree::tick`] call.
///
/// Events are stored post-order (children before their parent). Once `capacity`
/// events have been recorded, further events are counted in `dropped_events`
/// instead of being stored, keeping memory and work bounded.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BtTrace {
    capacity: usize,
    events: Vec<BtTraceEvent>,
    root_status: Option<BtStatus>,
    dropped_events: u64,
}

impl BtTrace {
    /// Creates an empty trace bounded to `capacity` stored events (`0` stores none).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            events: Vec::new(),
            root_status: None,
            dropped_events: 0,
        }
    }

    /// Recorded events in evaluation order (post-order).
    #[must_use]
    pub fn events(&self) -> &[BtTraceEvent] {
        &self.events
    }

    /// Root status of the most recent tick, or `None` before the first tick.
    #[must_use]
    pub fn root_status(&self) -> Option<BtStatus> {
        self.root_status
    }

    /// Maximum number of events this trace can retain for a tick.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of events that did not fit within `capacity` during the last tick.
    #[must_use]
    pub fn dropped_events(&self) -> u64 {
        self.dropped_events
    }

    /// Returns `true` when any event from the last tick was dropped.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        self.dropped_events > 0
    }

    /// Clears stored events, dropped count, and root status.
    pub fn clear(&mut self) {
        self.events.clear();
        self.root_status = None;
        self.dropped_events = 0;
    }

    fn begin_tick(&mut self) {
        self.events.clear();
        self.root_status = None;
        self.dropped_events = 0;
    }

    fn record(&mut self, event: BtTraceEvent) {
        if self.events.len() < self.capacity {
            self.events.push(event);
        } else {
            self.dropped_events = self.dropped_events.saturating_add(1);
        }
    }

    fn finish_tick(&mut self, status: BtStatus) {
        self.root_status = Some(status);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum NodeState {
    None,
    Sequence(usize),
    Selector(usize),
    Repeat(u32),
}

impl NodeState {
    fn initial(kind: BtNodeKind) -> Self {
        match kind {
            BtNodeKind::Sequence => Self::Sequence(0),
            BtNodeKind::Selector => Self::Selector(0),
            BtNodeKind::Repeat => Self::Repeat(0),
            BtNodeKind::Inverter | BtNodeKind::Condition | BtNodeKind::Action => Self::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CompiledNode {
    kind: BtNodeKind,
    label: Option<String>,
    depth: u32,
    children: Vec<u32>,
    max_iterations: u32,
}

fn compile_node(node: &BtNode, depth: u32, out: &mut Vec<CompiledNode>) -> u32 {
    let id = out.len() as u32;
    let kind = node.kind();
    out.push(CompiledNode {
        kind,
        label: None,
        depth,
        children: Vec::new(),
        max_iterations: 0,
    });
    match node {
        BtNode::Sequence(children) | BtNode::Selector(children) => {
            let ids: Vec<u32> = children
                .iter()
                .map(|child| compile_node(child, depth + 1, out))
                .collect();
            out[id as usize].children = ids;
        }
        BtNode::Inverter(child) => {
            let child_id = compile_node(child, depth + 1, out);
            out[id as usize].children.push(child_id);
        }
        BtNode::Repeat {
            child,
            max_iterations,
        } => {
            let child_id = compile_node(child, depth + 1, out);
            out[id as usize].children.push(child_id);
            out[id as usize].max_iterations = *max_iterations;
        }
        BtNode::Condition { key } => out[id as usize].label = Some(key.clone()),
        BtNode::Action { name } => out[id as usize].label = Some(name.clone()),
    }
    id
}

/// Stateful deterministic behavior tree.
///
/// `Running` children are resumed on later ticks without restarting earlier
/// siblings. Each tick records a bounded post-order [`BtTrace`].
#[derive(Clone, Debug, PartialEq)]
pub struct BehaviorTree {
    nodes: Vec<CompiledNode>,
    states: Vec<NodeState>,
    trace: BtTrace,
    last_status: Option<BtStatus>,
    tick_count: u64,
}

impl BehaviorTree {
    /// Compiles `root` with the default trace capacity ([`DEFAULT_BT_TRACE_CAPACITY`]).
    #[must_use]
    pub fn new(root: BtNode) -> Self {
        Self::with_trace_capacity(root, DEFAULT_BT_TRACE_CAPACITY)
    }

    /// Compiles `root` with a custom per-tick trace event capacity.
    #[must_use]
    pub fn with_trace_capacity(root: BtNode, trace_capacity: usize) -> Self {
        let mut nodes = Vec::new();
        compile_node(&root, 0, &mut nodes);
        let states = nodes
            .iter()
            .map(|node| NodeState::initial(node.kind))
            .collect();
        Self {
            nodes,
            states,
            trace: BtTrace::new(trace_capacity),
            last_status: None,
            tick_count: 0,
        }
    }

    /// Number of compiled nodes in the tree.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Trace of the most recent tick.
    #[must_use]
    pub fn trace(&self) -> &BtTrace {
        &self.trace
    }

    /// Status returned by the most recent tick, or `None` before the first tick.
    #[must_use]
    pub fn last_status(&self) -> Option<BtStatus> {
        self.last_status
    }

    /// Number of ticks executed since construction or the last [`Self::reset`].
    #[must_use]
    pub fn tick_count(&self) -> u64 {
        self.tick_count
    }

    /// Clears all `Running` cursors, repeat counts, trace state, and tick counters.
    pub fn reset(&mut self) {
        for (state, node) in self.states.iter_mut().zip(&self.nodes) {
            *state = NodeState::initial(node.kind);
        }
        self.trace.clear();
        self.last_status = None;
        self.tick_count = 0;
    }

    /// Executes one deterministic tick of the tree.
    ///
    /// Condition nodes read [`BtBlackboard`] flags. Action nodes call `actions`
    /// with `(name, blackboard)` and propagate the returned [`BtStatus`]. The
    /// returned status is also available through [`Self::last_status`] and
    /// [`BtTrace::root_status`].
    pub fn tick(
        &mut self,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        self.trace.begin_tick();
        let status = self.tick_node(0, board, actions);
        self.trace.finish_tick(status);
        self.last_status = Some(status);
        self.tick_count = self.tick_count.saturating_add(1);
        status
    }

    fn tick_node(
        &mut self,
        id: u32,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        let status = self.evaluate_node(id, board, actions);
        let (depth, kind, label) = {
            let node = &self.nodes[id as usize];
            (node.depth, node.kind, node.label.clone())
        };
        self.trace.record(BtTraceEvent {
            node_id: id,
            depth,
            kind,
            label,
            status,
        });
        status
    }

    fn evaluate_node(
        &mut self,
        id: u32,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        match self.nodes[id as usize].kind {
            BtNodeKind::Sequence => self.tick_sequence(id, board, actions),
            BtNodeKind::Selector => self.tick_selector(id, board, actions),
            BtNodeKind::Inverter => {
                let child = self.nodes[id as usize].children[0];
                match self.tick_node(child, board, actions) {
                    BtStatus::Success => BtStatus::Failure,
                    BtStatus::Failure => BtStatus::Success,
                    BtStatus::Running => BtStatus::Running,
                }
            }
            BtNodeKind::Repeat => self.tick_repeat(id, board, actions),
            BtNodeKind::Condition => {
                let key = self.nodes[id as usize].label.as_deref().unwrap_or_default();
                if board.is_true(key) {
                    BtStatus::Success
                } else {
                    BtStatus::Failure
                }
            }
            BtNodeKind::Action => {
                let name = self.nodes[id as usize].label.as_deref().unwrap_or_default();
                actions(name, board)
            }
        }
    }

    fn tick_sequence(
        &mut self,
        id: u32,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        let count = self.nodes[id as usize].children.len();
        if count == 0 {
            self.states[id as usize] = NodeState::Sequence(0);
            return BtStatus::Success;
        }
        let mut index = match self.states[id as usize] {
            NodeState::Sequence(index) => index,
            _ => 0,
        };
        while index < count {
            let child = self.nodes[id as usize].children[index];
            match self.tick_node(child, board, actions) {
                BtStatus::Success => index += 1,
                BtStatus::Failure => {
                    self.states[id as usize] = NodeState::Sequence(0);
                    return BtStatus::Failure;
                }
                BtStatus::Running => {
                    self.states[id as usize] = NodeState::Sequence(index);
                    return BtStatus::Running;
                }
            }
        }
        self.states[id as usize] = NodeState::Sequence(0);
        BtStatus::Success
    }

    fn tick_selector(
        &mut self,
        id: u32,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        let count = self.nodes[id as usize].children.len();
        if count == 0 {
            self.states[id as usize] = NodeState::Selector(0);
            return BtStatus::Failure;
        }
        let mut index = match self.states[id as usize] {
            NodeState::Selector(index) => index,
            _ => 0,
        };
        while index < count {
            let child = self.nodes[id as usize].children[index];
            match self.tick_node(child, board, actions) {
                BtStatus::Failure => index += 1,
                BtStatus::Success => {
                    self.states[id as usize] = NodeState::Selector(0);
                    return BtStatus::Success;
                }
                BtStatus::Running => {
                    self.states[id as usize] = NodeState::Selector(index);
                    return BtStatus::Running;
                }
            }
        }
        self.states[id as usize] = NodeState::Selector(0);
        BtStatus::Failure
    }

    fn tick_repeat(
        &mut self,
        id: u32,
        board: &mut BtBlackboard,
        actions: &mut impl FnMut(&str, &mut BtBlackboard) -> BtStatus,
    ) -> BtStatus {
        let max_iterations = self.nodes[id as usize].max_iterations;
        if max_iterations == 0 {
            self.states[id as usize] = NodeState::Repeat(0);
            return BtStatus::Success;
        }
        let child = self.nodes[id as usize].children[0];
        let completed = match self.states[id as usize] {
            NodeState::Repeat(completed) => completed,
            _ => 0,
        };
        match self.tick_node(child, board, actions) {
            BtStatus::Failure => {
                self.states[id as usize] = NodeState::Repeat(0);
                BtStatus::Failure
            }
            BtStatus::Running => {
                self.states[id as usize] = NodeState::Repeat(completed);
                BtStatus::Running
            }
            BtStatus::Success => {
                let next = completed.saturating_add(1);
                if next >= max_iterations {
                    self.states[id as usize] = NodeState::Repeat(0);
                    BtStatus::Success
                } else {
                    self.states[id as usize] = NodeState::Repeat(next);
                    BtStatus::Running
                }
            }
        }
    }
}
