//! Deterministic stereo submix and auxiliary send routing graph.
//!
//! Buses are keyed by stable string identifiers inside a `BTreeMap`, so iteration,
//! validation errors, topological ordering, graph hashing, and mixed output are
//! independent of insertion order. Each bus applies a linear gain (`0.0..=2.0`),
//! routes its post-gain signal to an optional parent submix bus, and may copy its
//! post-gain signal through auxiliary sends (for example a `reverb` bus) without
//! removing the dry signal. Parent routing must remain acyclic; send routing is
//! evaluated with a deterministic bounded pass count so feedback sends stay finite.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::backend::AudioBus;
use crate::schema::AudioBusesSpec;

pub use crate::bus_graph_types::{
    AudioBusGraphError, AudioBusGraphSummary, AudioBusNode, AudioBusSend,
};

/// Inclusive upper bound for bus, send, and master linear gains.
pub const MAX_BUS_GAIN: f32 = 2.0;

/// Default gain for the master bus (`1.0`, matching `tables/audio.toml`).
pub const DEFAULT_MASTER_BUS_GAIN: f32 = 1.0;
/// Default gain for the background music bus (`0.7`).
pub const DEFAULT_BGM_BUS_GAIN: f32 = 0.7;
/// Default gain for the gameplay sound effects bus (`0.9`).
pub const DEFAULT_SFX_BUS_GAIN: f32 = 0.9;
/// Default gain for the user interface bus (`0.8`).
pub const DEFAULT_UI_BUS_GAIN: f32 = 0.8;

/// Deterministic stereo submix/send routing graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioBusGraph {
    buses: BTreeMap<String, AudioBusNode>,
}

impl AudioBusGraph {
    /// Creates an empty bus graph.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates the standard `master`/`bgm`/`sfx`/`ui` graph with default gains.
    ///
    /// `bgm`, `sfx`, and `ui` route into `master`; `master` is the root output.
    #[must_use]
    pub fn with_default_buses() -> Self {
        Self::from_buses_spec(&AudioBusesSpec::default())
    }

    /// Creates a standard four-bus graph using gains from `tables/audio.toml`.
    ///
    /// The spec values are inserted verbatim; call [`Self::validate`] before mixing if
    /// the spec may contain externally supplied gains.
    #[must_use]
    pub fn from_buses_spec(spec: &AudioBusesSpec) -> Self {
        let mut graph = Self::new();
        graph
            .buses
            .insert("master".to_owned(), AudioBusNode::new(spec.master_gain));
        for (name, bus) in [
            ("bgm", AudioBus::Bgm),
            ("sfx", AudioBus::Sfx),
            ("ui", AudioBus::Ui),
        ] {
            let mut node = AudioBusNode::new(spec.gain_for(bus));
            node.parent = Some("master".to_owned());
            graph.buses.insert(name.to_owned(), node);
        }
        graph
    }

    /// Builds a graph from a raw bus map without validating it.
    ///
    /// Intended for deserialized configuration; call [`Self::validate`] or any mixing
    /// method before trusting the graph.
    #[must_use]
    pub fn from_buses(buses: BTreeMap<String, AudioBusNode>) -> Self {
        Self { buses }
    }

    /// Returns all bus nodes keyed by identifier in deterministic lexical order.
    #[must_use]
    pub const fn buses(&self) -> &BTreeMap<String, AudioBusNode> {
        &self.buses
    }

    /// Looks up a bus node by identifier.
    #[must_use]
    pub fn bus(&self, id: &str) -> Option<&AudioBusNode> {
        self.buses.get(id)
    }

    /// Adds a bus with the given linear gain.
    pub fn add_bus(
        &mut self,
        id: impl Into<String>,
        gain: f32,
    ) -> Result<&mut Self, AudioBusGraphError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(AudioBusGraphError::InvalidBusName(id));
        }
        if self.buses.contains_key(&id) {
            return Err(AudioBusGraphError::DuplicateBus(id));
        }
        validate_gain(&id, gain)?;
        self.buses
            .insert(id, AudioBusNode::new(canonicalize_f32(gain)));
        Ok(self)
    }

    /// Sets the linear gain of an existing bus.
    pub fn set_gain(&mut self, id: &str, gain: f32) -> Result<&mut Self, AudioBusGraphError> {
        validate_gain(id, gain)?;
        let node = self
            .buses
            .get_mut(id)
            .ok_or_else(|| AudioBusGraphError::UnknownBus(id.to_owned()))?;
        node.gain = canonicalize_f32(gain);
        Ok(self)
    }

    /// Sets the muted flag of an existing bus.
    pub fn set_mute(&mut self, id: &str, muted: bool) -> Result<&mut Self, AudioBusGraphError> {
        let node = self
            .buses
            .get_mut(id)
            .ok_or_else(|| AudioBusGraphError::UnknownBus(id.to_owned()))?;
        node.muted = muted;
        Ok(self)
    }

    /// Sets the solo flag of an existing bus.
    pub fn set_solo(&mut self, id: &str, solo: bool) -> Result<&mut Self, AudioBusGraphError> {
        let node = self
            .buses
            .get_mut(id)
            .ok_or_else(|| AudioBusGraphError::UnknownBus(id.to_owned()))?;
        node.solo = solo;
        Ok(self)
    }

    /// Routes `id` into an optional parent submix bus, rejecting unknown targets and cycles.
    pub fn set_parent(
        &mut self,
        id: &str,
        parent: Option<&str>,
    ) -> Result<&mut Self, AudioBusGraphError> {
        if !self.buses.contains_key(id) {
            return Err(AudioBusGraphError::UnknownBus(id.to_owned()));
        }
        if let Some(parent_id) = parent {
            if parent_id == id {
                return Err(AudioBusGraphError::SelfRoute(id.to_owned()));
            }
            if !self.buses.contains_key(parent_id) {
                return Err(AudioBusGraphError::UnknownBus(parent_id.to_owned()));
            }
            let mut cursor = Some(parent_id);
            let mut visited = BTreeSet::new();
            while let Some(current) = cursor {
                if !visited.insert(current.to_owned()) {
                    return Err(AudioBusGraphError::ParentCycle(
                        visited.into_iter().collect(),
                    ));
                }
                if current == id {
                    visited.insert(id.to_owned());
                    return Err(AudioBusGraphError::ParentCycle(
                        visited.into_iter().collect(),
                    ));
                }
                cursor = self.buses.get(current).and_then(|n| n.parent.as_deref());
            }
        }
        if let Some(node) = self.buses.get_mut(id) {
            node.parent = parent.map(str::to_owned);
        }
        Ok(self)
    }

    /// Adds or updates an auxiliary send from `source` to `target` with linear `gain`.
    pub fn add_send(
        &mut self,
        source: &str,
        target: &str,
        gain: f32,
    ) -> Result<&mut Self, AudioBusGraphError> {
        if !self.buses.contains_key(source) {
            return Err(AudioBusGraphError::UnknownBus(source.to_owned()));
        }
        if !self.buses.contains_key(target) {
            return Err(AudioBusGraphError::UnknownBus(target.to_owned()));
        }
        if source == target {
            return Err(AudioBusGraphError::SelfSend(source.to_owned()));
        }
        if !gain.is_finite() || !(0.0..=MAX_BUS_GAIN).contains(&gain) {
            return Err(AudioBusGraphError::InvalidSendGain {
                from: source.to_owned(),
                target: target.to_owned(),
                gain,
            });
        }
        if let Some(node) = self.buses.get_mut(source) {
            let clean = canonicalize_f32(gain);
            if let Some(existing) = node.sends.iter_mut().find(|s| s.target == target) {
                existing.gain = clean;
            } else {
                node.sends.push(AudioBusSend {
                    target: target.to_owned(),
                    gain: clean,
                });
                node.sends.sort_by(|a, b| a.target.cmp(&b.target));
            }
        }
        Ok(self)
    }

    /// Validates bus names, gains, parent targets, acyclic routing, and sends.
    pub fn validate(&self) -> Result<(), AudioBusGraphError> {
        for (id, node) in &self.buses {
            if id.trim().is_empty() {
                return Err(AudioBusGraphError::InvalidBusName(id.clone()));
            }
            validate_gain(id, node.gain)?;
            if let Some(parent) = &node.parent {
                if parent == id {
                    return Err(AudioBusGraphError::SelfRoute(id.clone()));
                }
                if !self.buses.contains_key(parent) {
                    return Err(AudioBusGraphError::UnknownBus(parent.clone()));
                }
            }
            let mut seen = BTreeSet::new();
            let mut cursor = Some(id.as_str());
            while let Some(current) = cursor {
                if !seen.insert(current.to_owned()) {
                    return Err(AudioBusGraphError::ParentCycle(seen.into_iter().collect()));
                }
                cursor = self.buses.get(current).and_then(|n| n.parent.as_deref());
            }
            let mut send_targets = BTreeSet::new();
            for send in &node.sends {
                if send.target == *id {
                    return Err(AudioBusGraphError::SelfSend(id.clone()));
                }
                if !self.buses.contains_key(&send.target) {
                    return Err(AudioBusGraphError::UnknownBus(send.target.clone()));
                }
                if !send_targets.insert(send.target.as_str()) {
                    return Err(AudioBusGraphError::DuplicateSend {
                        from: id.clone(),
                        target: send.target.clone(),
                    });
                }
                if !send.gain.is_finite() || !(0.0..=MAX_BUS_GAIN).contains(&send.gain) {
                    return Err(AudioBusGraphError::InvalidSendGain {
                        from: id.clone(),
                        target: send.target.clone(),
                        gain: send.gain,
                    });
                }
            }
        }
        Ok(())
    }

    /// Returns the deterministic mix order for this graph.
    ///
    /// Every bus appears after all of its child buses, and buses that become ready at
    /// the same time are emitted in lexical identifier order. Returns an error if the
    /// graph is invalid or cyclic.
    pub fn topological_order(&self) -> Result<Vec<String>, AudioBusGraphError> {
        self.validate()?;
        let mut pending_children: BTreeMap<&str, usize> =
            self.buses.keys().map(|id| (id.as_str(), 0usize)).collect();
        for node in self.buses.values() {
            if let Some(parent) = node.parent.as_deref()
                && let Some(count) = pending_children.get_mut(parent)
            {
                *count += 1;
            }
        }
        let mut ready: BTreeSet<&str> = pending_children
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut order = Vec::with_capacity(self.buses.len());
        while let Some(next) = ready.iter().next().copied() {
            ready.remove(next);
            order.push(next.to_owned());
            if let Some(parent) = self.buses.get(next).and_then(|node| node.parent.as_deref())
                && let Some(count) = pending_children.get_mut(parent)
            {
                *count -= 1;
                if *count == 0 {
                    ready.insert(parent);
                }
            }
        }
        if order.len() != self.buses.len() {
            return Err(AudioBusGraphError::ParentCycle(
                self.buses
                    .keys()
                    .filter(|id| !order.iter().any(|seen| seen == *id))
                    .cloned()
                    .collect(),
            ));
        }
        Ok(order)
    }

    /// Returns the preferred master/root output bus identifier, if unambiguous.
    ///
    /// Prefers a bus literally named `master`; otherwise returns the single root bus
    /// (a bus with no parent). Returns `None` when no such bus can be determined.
    #[must_use]
    pub fn master_bus(&self) -> Option<&str> {
        if self.buses.contains_key("master") {
            return Some("master");
        }
        let mut roots = self
            .buses
            .iter()
            .filter(|(_, node)| node.parent.is_none())
            .map(|(id, _)| id.as_str());
        let first = roots.next()?;
        if roots.next().is_none() {
            Some(first)
        } else {
            None
        }
    }

    /// Computes a deterministic structural hash of the graph using FNV-1a.
    ///
    /// The hash covers canonical lexical bus order, canonicalized gain bits, parent
    /// links, mute/solo flags, and sends sorted by target.
    #[must_use]
    pub fn graph_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for (id, node) in &self.buses {
            feed_str(&mut hash, id);
            feed_bytes(
                &mut hash,
                &canonicalize_f32(node.gain).to_bits().to_le_bytes(),
            );
            match &node.parent {
                Some(parent) => {
                    feed_bytes(&mut hash, &[1]);
                    feed_str(&mut hash, parent);
                }
                None => feed_bytes(&mut hash, &[0]),
            }
            feed_bytes(&mut hash, &[u8::from(node.muted), u8::from(node.solo)]);
            let mut sends: Vec<&AudioBusSend> = node.sends.iter().collect();
            sends.sort_by(|a, b| a.target.cmp(&b.target));
            feed_bytes(&mut hash, &(sends.len() as u64).to_le_bytes());
            for send in sends {
                feed_str(&mut hash, &send.target);
                feed_bytes(
                    &mut hash,
                    &canonicalize_f32(send.gain).to_bits().to_le_bytes(),
                );
            }
        }
        hash
    }

    /// Returns a deterministic summary after validating the graph.
    pub fn summary(&self) -> Result<AudioBusGraphSummary, AudioBusGraphError> {
        let order = self.topological_order()?;
        let send_count = self.buses.values().map(|node| node.sends.len()).sum();
        Ok(AudioBusGraphSummary {
            bus_count: self.buses.len(),
            send_count,
            hash: self.graph_hash(),
            order,
        })
    }

    /// Mixes per-bus stereo inputs through the graph.
    ///
    /// Each returned entry is that bus's post-gain routed output (what the bus feeds to
    /// its parent and sends). Sends copy the post-gain signal to their destination
    /// without removing the dry signal, and are evaluated over `buses + 1` bounded
    /// passes so cyclic feedback sends remain finite and deterministic. Muted buses
    /// output silence; if any unmuted bus is soloed, only soloed buses and their
    /// parent chain remain audible.
    pub fn mix_channels(
        &self,
        inputs: &BTreeMap<String, [f32; 2]>,
    ) -> Result<BTreeMap<String, [f32; 2]>, AudioBusGraphError> {
        self.validate()?;
        for (id, frame) in inputs {
            if !self.buses.contains_key(id) {
                return Err(AudioBusGraphError::UnknownBus(id.clone()));
            }
            if !frame[0].is_finite() || !frame[1].is_finite() {
                return Err(AudioBusGraphError::NonFiniteInput { bus: id.clone() });
            }
        }
        if self.buses.is_empty() {
            return Ok(BTreeMap::new());
        }
        let order = self.topological_order()?;
        let audible = self.audible_set();
        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (id, node) in &self.buses {
            if let Some(parent) = node.parent.as_deref() {
                children.entry(parent).or_default().push(id.as_str());
            }
        }
        let mut send_buf: BTreeMap<String, [f32; 2]> = self
            .buses
            .keys()
            .map(|id| (id.clone(), [0.0, 0.0]))
            .collect();
        let mut post = send_buf.clone();
        for _ in 0..=self.buses.len() {
            let mut next: BTreeMap<String, [f32; 2]> = BTreeMap::new();
            for id in &order {
                if !audible.contains(id) {
                    next.insert(id.clone(), [0.0, 0.0]);
                    continue;
                }
                let node = &self.buses[id];
                let mut left = inputs.get(id).map_or(0.0, |frame| frame[0]);
                let mut right = inputs.get(id).map_or(0.0, |frame| frame[1]);
                if let Some(kids) = children.get(id.as_str()) {
                    for kid in kids {
                        if let Some(frame) = next.get(*kid) {
                            left += frame[0];
                            right += frame[1];
                        }
                    }
                }
                if let Some(frame) = send_buf.get(id) {
                    left += frame[0];
                    right += frame[1];
                }
                next.insert(
                    id.clone(),
                    [clean(node.gain * left), clean(node.gain * right)],
                );
            }
            send_buf = self
                .buses
                .keys()
                .map(|id| (id.clone(), [0.0, 0.0]))
                .collect();
            for (id, node) in &self.buses {
                let frame = next.get(id).copied().unwrap_or([0.0, 0.0]);
                let mut sends: Vec<&AudioBusSend> = node.sends.iter().collect();
                sends.sort_by(|a, b| a.target.cmp(&b.target));
                for send in sends {
                    if let Some(target) = send_buf.get_mut(&send.target) {
                        target[0] = clean(target[0] + frame[0] * send.gain);
                        target[1] = clean(target[1] + frame[1] * send.gain);
                    }
                }
            }
            post = next;
        }
        Ok(post)
    }

    /// Mixes a single stereo `frame` injected at `source_bus` and returns the master output.
    pub fn mix_source(
        &self,
        source_bus: &str,
        frame: [f32; 2],
    ) -> Result<[f32; 2], AudioBusGraphError> {
        self.validate()?;
        let master = self
            .master_bus()
            .ok_or(AudioBusGraphError::MissingMaster)?
            .to_owned();
        let mut inputs = BTreeMap::new();
        inputs.insert(source_bus.to_owned(), frame);
        let mixed = self.mix_channels(&inputs)?;
        mixed
            .get(&master)
            .copied()
            .ok_or(AudioBusGraphError::UnknownBus(master))
    }

    /// Mixes a stereo buffer injected at `source_bus` through the master output.
    pub fn mix_source_stereo(
        &self,
        source_bus: &str,
        frames: &[[f32; 2]],
    ) -> Result<Vec<[f32; 2]>, AudioBusGraphError> {
        self.validate()?;
        if !self.buses.contains_key(source_bus) {
            return Err(AudioBusGraphError::UnknownBus(source_bus.to_owned()));
        }
        let master = self
            .master_bus()
            .ok_or(AudioBusGraphError::MissingMaster)?
            .to_owned();
        let mut out = Vec::with_capacity(frames.len());
        for &frame in frames {
            let mut inputs = BTreeMap::new();
            inputs.insert(source_bus.to_owned(), frame);
            let mixed = self.mix_channels(&inputs)?;
            out.push(mixed.get(&master).copied().unwrap_or([0.0, 0.0]));
        }
        Ok(out)
    }

    fn audible_set(&self) -> BTreeSet<String> {
        let any_solo = self.buses.values().any(|node| node.solo && !node.muted);
        let mut allowed = BTreeSet::new();
        if any_solo {
            for (id, node) in &self.buses {
                if !node.solo || node.muted {
                    continue;
                }
                let mut cursor = Some(id.clone());
                while let Some(current) = cursor {
                    if !allowed.insert(current.clone()) {
                        break;
                    }
                    cursor = self.buses.get(&current).and_then(|n| n.parent.clone());
                }
            }
        }
        self.buses
            .keys()
            .filter(|id| {
                let node = &self.buses[*id];
                !node.muted && (!any_solo || allowed.contains(*id))
            })
            .cloned()
            .collect()
    }
}

fn validate_gain(id: &str, gain: f32) -> Result<(), AudioBusGraphError> {
    if !gain.is_finite() || !(0.0..=MAX_BUS_GAIN).contains(&gain) {
        return Err(AudioBusGraphError::InvalidGain {
            bus: id.to_owned(),
            gain,
        });
    }
    Ok(())
}

fn clean(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value)
    } else {
        0.0
    }
}

fn feed_bytes(hash: &mut u64, bytes: &[u8]) {
    for &byte in bytes {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn feed_str(hash: &mut u64, value: &str) {
    feed_bytes(hash, &(value.len() as u64).to_le_bytes());
    feed_bytes(hash, value.as_bytes());
}
