//! Compiled, allocation-free per-frame mixing plan for [`AudioBusGraph`].
//!
//! [`MixPlan`] validates the graph and resolves bus indices, topological order,
//! audibility, parent/children links, and sorted send edges once per mixing call.
//! Individual frames are then mixed through contiguous `Vec` scratch buffers with
//! no per-frame heap allocation or `BTreeMap` lookups, preserving the exact
//! arithmetic evaluation order (and therefore bit-identical output) of the original
//! map-based implementation.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::canonicalize_f32;

use crate::bus_graph::AudioBusGraph;
use crate::bus_graph_types::AudioBusGraphError;

struct SendEdge {
    target: usize,
    gain: f32,
}

/// Internal compiled mixing plan borrowing bus identifiers from the graph.
pub(crate) struct MixPlan<'a> {
    ids: Vec<&'a str>,
    order: Vec<usize>,
    gains: Vec<f32>,
    audible: Vec<bool>,
    children: Vec<Vec<usize>>,
    sends: Vec<Vec<SendEdge>>,
    has_sends: bool,
    master: Option<usize>,
}

/// Reusable per-call scratch buffers for [`MixPlan`].
pub(crate) struct MixScratch {
    inputs: Vec<[f32; 2]>,
    post: Vec<[f32; 2]>,
    work: Vec<[f32; 2]>,
    send_a: Vec<[f32; 2]>,
    send_b: Vec<[f32; 2]>,
}

impl MixScratch {
    pub(crate) fn new(bus_count: usize) -> Self {
        Self {
            inputs: vec![[0.0, 0.0]; bus_count],
            post: vec![[0.0, 0.0]; bus_count],
            work: vec![[0.0, 0.0]; bus_count],
            send_a: vec![[0.0, 0.0]; bus_count],
            send_b: vec![[0.0, 0.0]; bus_count],
        }
    }
}

impl<'a> MixPlan<'a> {
    pub(crate) fn compile(graph: &'a AudioBusGraph) -> Result<Self, AudioBusGraphError> {
        graph.validate()?;
        let buses = graph.buses();
        let ids: Vec<&str> = buses.keys().map(String::as_str).collect();
        let bus_count = ids.len();
        let index_of = |id: &str| -> Option<usize> { ids.binary_search(&id).ok() };

        // Topological order identical to `AudioBusGraph::topological_order`, reusing
        // the validation above instead of validating twice.
        let mut pending_children = vec![0usize; bus_count];
        for node in buses.values() {
            if let Some(parent) = node.parent.as_deref()
                && let Some(idx) = index_of(parent)
            {
                pending_children[idx] += 1;
            }
        }
        let mut ready: BTreeSet<usize> = pending_children
            .iter()
            .enumerate()
            .filter(|(_, count)| **count == 0)
            .map(|(idx, _)| idx)
            .collect();
        let mut order = Vec::with_capacity(bus_count);
        while let Some(next) = ready.iter().next().copied() {
            ready.remove(&next);
            order.push(next);
            if let Some(parent) = buses[ids[next]].parent.as_deref()
                && let Some(idx) = index_of(parent)
            {
                pending_children[idx] -= 1;
                if pending_children[idx] == 0 {
                    ready.insert(idx);
                }
            }
        }
        if order.len() != bus_count {
            let unvisited = ids
                .iter()
                .enumerate()
                .filter(|(idx, _)| !order.contains(idx))
                .map(|(_, id)| (*id).to_owned())
                .collect();
            return Err(AudioBusGraphError::ParentCycle(unvisited));
        }

        let any_solo = buses.values().any(|node| node.solo && !node.muted);
        let mut allowed = BTreeSet::new();
        if any_solo {
            for (idx, node) in buses.values().enumerate() {
                if !node.solo || node.muted {
                    continue;
                }
                let mut cursor = Some(idx);
                while let Some(current) = cursor {
                    if !allowed.insert(current) {
                        break;
                    }
                    cursor = buses[ids[current]].parent.as_deref().and_then(index_of);
                }
            }
        }

        let mut gains = Vec::with_capacity(bus_count);
        let mut audible = Vec::with_capacity(bus_count);
        let mut children = vec![Vec::new(); bus_count];
        let mut sends = Vec::with_capacity(bus_count);
        let mut has_sends = false;

        for (idx, (_, node)) in buses.iter().enumerate() {
            gains.push(node.gain);
            audible.push(!node.muted && (!any_solo || allowed.contains(&idx)));
            if let Some(parent) = node.parent.as_deref()
                && let Some(parent_idx) = index_of(parent)
            {
                children[parent_idx].push(idx);
            }
            let mut edges: Vec<(&str, f32)> = node
                .sends
                .iter()
                .map(|send| (send.target.as_str(), send.gain))
                .collect();
            edges.sort_by(|a, b| a.0.cmp(b.0));
            let compiled: Vec<SendEdge> = edges
                .into_iter()
                .filter_map(|(target, gain)| {
                    index_of(target).map(|target| SendEdge { target, gain })
                })
                .collect();
            if !compiled.is_empty() {
                has_sends = true;
            }
            sends.push(compiled);
        }

        let master = graph.master_bus().and_then(index_of);
        Ok(Self {
            ids,
            order,
            gains,
            audible,
            children,
            sends,
            has_sends,
            master,
        })
    }

    pub(crate) fn bus_count(&self) -> usize {
        self.ids.len()
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    pub(crate) const fn master_index(&self) -> Option<usize> {
        self.master
    }

    pub(crate) fn ids(&self) -> &[&'a str] {
        &self.ids
    }

    /// Sets one bus's input frame in the scratch input buffer.
    pub(crate) fn set_input(scratch: &mut MixScratch, idx: usize, frame: [f32; 2]) {
        scratch.inputs[idx] = frame;
    }

    /// Mixes one frame from the scratch input buffer through the compiled graph.
    pub(crate) fn mix_scratch(&self, scratch: &mut MixScratch) {
        let bus_count = self.ids.len();
        scratch.send_a.fill([0.0, 0.0]);
        let max_passes = if self.has_sends { bus_count + 1 } else { 1 };

        for _ in 0..max_passes {
            for &idx in &self.order {
                if !self.audible[idx] {
                    scratch.work[idx] = [0.0, 0.0];
                    continue;
                }
                let input = scratch.inputs[idx];
                let mut left = input[0];
                let mut right = input[1];
                for &kid in &self.children[idx] {
                    let frame = scratch.work[kid];
                    left += frame[0];
                    right += frame[1];
                }
                let sent = scratch.send_a[idx];
                left += sent[0];
                right += sent[1];
                let gain = self.gains[idx];
                scratch.work[idx] = [clean(gain * left), clean(gain * right)];
            }

            if self.has_sends {
                scratch.send_b.fill([0.0, 0.0]);
                for idx in 0..bus_count {
                    let frame = scratch.work[idx];
                    for edge in &self.sends[idx] {
                        let target = &mut scratch.send_b[edge.target];
                        target[0] = clean(target[0] + frame[0] * edge.gain);
                        target[1] = clean(target[1] + frame[1] * edge.gain);
                    }
                }
            }

            std::mem::swap(&mut scratch.post, &mut scratch.work);
            if !self.has_sends {
                break;
            }
            let stable = scratch
                .send_a
                .iter()
                .zip(scratch.send_b.iter())
                .all(|(a, b)| a[0].to_bits() == b[0].to_bits() && a[1].to_bits() == b[1].to_bits());
            std::mem::swap(&mut scratch.send_a, &mut scratch.send_b);
            if stable {
                break;
            }
        }
    }

    /// Reads the mixed post-gain frame for bus `idx` after [`Self::mix_scratch`].
    pub(crate) fn post_frame(scratch: &MixScratch, idx: usize) -> [f32; 2] {
        scratch.post[idx]
    }
}

pub(crate) fn mix_channels(
    graph: &AudioBusGraph,
    inputs: &BTreeMap<String, [f32; 2]>,
) -> Result<BTreeMap<String, [f32; 2]>, AudioBusGraphError> {
    let plan = MixPlan::compile(graph)?;
    let buses = graph.buses();
    for (id, frame) in inputs {
        if !buses.contains_key(id) {
            return Err(AudioBusGraphError::UnknownBus(id.clone()));
        }
        if !frame[0].is_finite() || !frame[1].is_finite() {
            return Err(AudioBusGraphError::NonFiniteInput { bus: id.clone() });
        }
    }
    if buses.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut scratch = MixScratch::new(plan.bus_count());
    for (id, frame) in inputs {
        if let Some(idx) = plan.index_of(id) {
            MixPlan::set_input(&mut scratch, idx, *frame);
        }
    }
    plan.mix_scratch(&mut scratch);
    let mut post = BTreeMap::new();
    for (idx, id) in plan.ids().iter().enumerate() {
        post.insert((*id).to_owned(), MixPlan::post_frame(&scratch, idx));
    }
    Ok(post)
}

pub(crate) fn mix_source(
    graph: &AudioBusGraph,
    source_bus: &str,
    frame: [f32; 2],
) -> Result<[f32; 2], AudioBusGraphError> {
    let plan = MixPlan::compile(graph)?;
    let master_idx = plan
        .master_index()
        .ok_or(AudioBusGraphError::MissingMaster)?;
    let source_idx = plan
        .index_of(source_bus)
        .ok_or_else(|| AudioBusGraphError::UnknownBus(source_bus.to_owned()))?;
    if !frame[0].is_finite() || !frame[1].is_finite() {
        return Err(AudioBusGraphError::NonFiniteInput {
            bus: source_bus.to_owned(),
        });
    }
    let mut scratch = MixScratch::new(plan.bus_count());
    MixPlan::set_input(&mut scratch, source_idx, frame);
    plan.mix_scratch(&mut scratch);
    Ok(MixPlan::post_frame(&scratch, master_idx))
}

pub(crate) fn mix_source_stereo(
    graph: &AudioBusGraph,
    source_bus: &str,
    frames: &[[f32; 2]],
) -> Result<Vec<[f32; 2]>, AudioBusGraphError> {
    let plan = MixPlan::compile(graph)?;
    let source_idx = plan
        .index_of(source_bus)
        .ok_or_else(|| AudioBusGraphError::UnknownBus(source_bus.to_owned()))?;
    let master_idx = plan
        .master_index()
        .ok_or(AudioBusGraphError::MissingMaster)?;
    let mut scratch = MixScratch::new(plan.bus_count());
    let mut out = Vec::with_capacity(frames.len());
    for &frame in frames {
        if !frame[0].is_finite() || !frame[1].is_finite() {
            return Err(AudioBusGraphError::NonFiniteInput {
                bus: source_bus.to_owned(),
            });
        }
        MixPlan::set_input(&mut scratch, source_idx, frame);
        plan.mix_scratch(&mut scratch);
        out.push(MixPlan::post_frame(&scratch, master_idx));
    }
    Ok(out)
}

fn clean(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value)
    } else {
        0.0
    }
}
