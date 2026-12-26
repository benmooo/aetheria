//! Deterministic typed [`EventBus`] and reactive [`ObserverRegistry`] for `aetheria-ecs`.
//!
//! All state here is strictly runtime-transient and excluded from v1 `WorldSnapshotPayload`,
//! `World::snapshot()`, and `World::state_hash()`. `EventBus::clear()` and `World::restore()`
//! reset sequence counters to `0` so post-rewind replay yields bit-for-bit identical `seq` values.

use crate::commands::CommandBuffer;
use crate::entity::EntityId;
use crate::schema::{Component, ComponentTypeId};
use aetheria_math::Tick;
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::fmt;

/// Default per-channel ring capacity for [`EventBus`].
pub const DEFAULT_MAX_EVENTS_PER_CHANNEL: usize = 4_096;

/// Default maximum cascade depth for [`crate::World::flush_observers`].
pub const DEFAULT_MAX_OBSERVER_DEPTH: usize = 16;

/// Timestamped, sequence-numbered event entry stored inside an [`EventBus`] channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRecord<E> {
    /// Simulation tick at which the event was published.
    pub tick: Tick,
    /// Monotonically increasing bus-wide sequence number.
    pub seq: u64,
    /// Event payload.
    pub event: E,
}

trait AnyChannel: Send + Sync {
    fn clear(&mut self);
    fn len(&self) -> usize;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

struct EventChannel<E> {
    records: Vec<EventRecord<E>>,
    head: usize,
}

impl<E> EventChannel<E> {
    const fn new() -> Self {
        Self {
            records: Vec::new(),
            head: 0,
        }
    }

    fn push_bounded(&mut self, record: EventRecord<E>, max_per_channel: usize) {
        while self.records.len().saturating_sub(self.head) >= max_per_channel {
            self.head += 1;
        }
        self.records.push(record);
        if self.head >= max_per_channel {
            self.records.drain(..self.head);
            self.head = 0;
        }
    }

    fn as_slice(&self) -> &[EventRecord<E>] {
        &self.records[self.head..]
    }

    fn drain_all(&mut self) -> Vec<EventRecord<E>> {
        let mut out = std::mem::take(&mut self.records);
        if self.head > 0 {
            out.drain(..self.head);
            self.head = 0;
        }
        out
    }
}

impl<E: 'static + Send + Sync> AnyChannel for EventChannel<E> {
    fn clear(&mut self) {
        self.records.clear();
        self.head = 0;
    }

    fn len(&self) -> usize {
        self.records.len().saturating_sub(self.head)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Deterministic bounded per-type event bus ordered by `(tick, seq)` insertion order.
///
/// `TypeId` is used solely for `O(log N)` single-type channel lookup and is never iterated
/// to produce cross-type observable order.
pub struct EventBus {
    channels: BTreeMap<TypeId, Box<dyn AnyChannel>>,
    max_per_channel: usize,
    next_seq: u64,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for EventBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventBus")
            .field("max_per_channel", &self.max_per_channel)
            .field("next_seq", &self.next_seq)
            .field("channel_count", &self.channels.len())
            .finish()
    }
}

impl EventBus {
    /// Creates an empty [`EventBus`] with [`DEFAULT_MAX_EVENTS_PER_CHANNEL`] capacity per channel.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_max_per_channel(DEFAULT_MAX_EVENTS_PER_CHANNEL)
    }

    /// Creates an empty [`EventBus`] with explicit per-channel ring capacity (clamped `>= 1`).
    #[must_use]
    pub const fn with_max_per_channel(max_per_channel: usize) -> Self {
        let cap = if max_per_channel == 0 {
            1
        } else {
            max_per_channel
        };
        Self {
            channels: BTreeMap::new(),
            max_per_channel: cap,
            next_seq: 0,
        }
    }

    /// Returns the configured maximum number of retained events per typed channel.
    #[must_use]
    pub const fn max_per_channel(&self) -> usize {
        self.max_per_channel
    }

    /// Publishes `event` at `tick`, evicting the oldest record in that channel if at capacity,
    /// and returns its assigned monotonic `seq`.
    pub fn publish<E: 'static + Clone + Send + Sync>(&mut self, tick: Tick, event: E) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let type_id = TypeId::of::<E>();
        let channel = self
            .channels
            .entry(type_id)
            .or_insert_with(|| Box::new(EventChannel::<E>::new()));
        let typed = channel
            .as_any_mut()
            .downcast_mut::<EventChannel<E>>()
            .expect("EventBus channel TypeId mismatch");
        typed.push_bounded(EventRecord { tick, seq, event }, self.max_per_channel);
        seq
    }

    /// Returns all currently retained records of type `E` in `(tick, seq)` order.
    #[must_use]
    pub fn read<E: 'static>(&self) -> &[EventRecord<E>] {
        let Some(channel) = self.channels.get(&TypeId::of::<E>()) else {
            return &[];
        };
        channel
            .as_any()
            .downcast_ref::<EventChannel<E>>()
            .map_or(&[], EventChannel::as_slice)
    }

    /// Returns all retained records of type `E` with `seq >= since_seq` in `(tick, seq)` order.
    #[must_use]
    pub fn read_since<E: 'static + Clone>(&self, since_seq: u64) -> Vec<EventRecord<E>> {
        let records = self.read::<E>();
        let start = records.partition_point(|record| record.seq < since_seq);
        records[start..].to_vec()
    }

    /// Drains and returns all retained records of type `E` in `(tick, seq)` order.
    pub fn drain<E: 'static>(&mut self) -> Vec<EventRecord<E>> {
        let Some(channel) = self.channels.get_mut(&TypeId::of::<E>()) else {
            return Vec::new();
        };
        channel
            .as_any_mut()
            .downcast_mut::<EventChannel<E>>()
            .map_or_else(Vec::new, EventChannel::drain_all)
    }

    /// Clears all retained records in channel `E` without resetting the bus sequence counter.
    pub fn clear_channel<E: 'static>(&mut self) {
        if let Some(channel) = self.channels.get_mut(&TypeId::of::<E>()) {
            channel.clear();
        }
    }

    /// Clears all channels and resets the internal monotonic sequence counter to `0`.
    pub fn clear(&mut self) {
        self.channels.clear();
        self.next_seq = 0;
    }

    /// Returns the number of currently retained records in channel `E`.
    #[must_use]
    pub fn len<E: 'static>(&self) -> usize {
        self.channels
            .get(&TypeId::of::<E>())
            .map_or(0, |channel| channel.len())
    }

    /// Returns `true` if channel `E` currently retains no records.
    #[must_use]
    pub fn is_empty<E: 'static>(&self) -> bool {
        self.len::<E>() == 0
    }

    /// Returns the total number of events published since creation or the last [`EventBus::clear`].
    #[must_use]
    pub const fn total_published(&self) -> u64 {
        self.next_seq
    }
}

/// Lifecycle transition kind observed on a component column.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ObserverKind {
    /// Component was newly inserted on an entity that did not previously hold it.
    OnInsert,
    /// Existing component on an entity was overwritten or JSON-patched.
    OnReplace,
    /// Existing component was removed from an entity (explicitly or via `despawn`).
    OnRemove,
}

/// Deterministic component lifecycle event passed to matching [`ComponentObserver`] hooks.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserverEvent {
    /// Lifecycle transition kind.
    pub kind: ObserverKind,
    /// Target entity handle.
    pub entity: EntityId,
    /// Deterministic [`ComponentTypeId`] of the mutated component.
    pub type_id: ComponentTypeId,
    /// World simulation tick at which the mutation occurred.
    pub tick: Tick,
    /// Monotonically increasing observer sequence number (reset on `World::restore`).
    pub seq: u64,
}

/// Reactive hook invoked deterministically on component insert, replace, or remove.
pub trait ComponentObserver: Send + Sync {
    /// Handles `event`, optionally enqueuing deferred structural mutations in `commands`
    /// or publishing domain events to `bus`.
    fn on_event(&mut self, event: &ObserverEvent, commands: &mut CommandBuffer, bus: &mut EventBus);
}

impl<F> ComponentObserver for F
where
    F: FnMut(&ObserverEvent, &mut CommandBuffer, &mut EventBus) + Send + Sync,
{
    fn on_event(
        &mut self,
        event: &ObserverEvent,
        commands: &mut CommandBuffer,
        bus: &mut EventBus,
    ) {
        self(event, commands, bus);
    }
}

struct ObserverEntry {
    registration_id: u64,
    priority: i32,
    observer: Box<dyn ComponentObserver>,
}

/// Deterministic registry of [`ComponentObserver`] hooks keyed by `(ComponentTypeId, ObserverKind)`.
///
/// Matching observers always execute strictly ordered by `(priority: i32, registration_id: u64)`.
#[derive(Default)]
pub struct ObserverRegistry {
    hooks: BTreeMap<(ComponentTypeId, ObserverKind), Vec<ObserverEntry>>,
    index: BTreeMap<u64, (ComponentTypeId, ObserverKind)>,
    next_registration_id: u64,
}

impl fmt::Debug for ObserverRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObserverRegistry")
            .field("observer_count", &self.index.len())
            .field("next_registration_id", &self.next_registration_id)
            .finish()
    }
}

impl ObserverRegistry {
    /// Creates an empty [`ObserverRegistry`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hooks: BTreeMap::new(),
            index: BTreeMap::new(),
            next_registration_id: 0,
        }
    }

    /// Registers an observer for component `T` and lifecycle `kind` with `priority`.
    ///
    /// Derives [`ComponentTypeId`] deterministically from `T::NAME` via
    /// [`crate::COMPONENT_TYPE_ID_DOMAIN`].
    pub fn register<T: Component>(
        &mut self,
        kind: ObserverKind,
        priority: i32,
        observer: impl ComponentObserver + 'static,
    ) -> u64 {
        self.register_by_type_id(T::type_id(), kind, priority, observer)
    }

    /// Registers an observer by explicit deterministic [`ComponentTypeId`].
    pub fn register_by_type_id(
        &mut self,
        type_id: ComponentTypeId,
        kind: ObserverKind,
        priority: i32,
        observer: impl ComponentObserver + 'static,
    ) -> u64 {
        let registration_id = self.next_registration_id;
        self.next_registration_id = self.next_registration_id.saturating_add(1);

        let entries = self.hooks.entry((type_id, kind)).or_default();
        entries.push(ObserverEntry {
            registration_id,
            priority,
            observer: Box::new(observer),
        });
        entries.sort_by_key(|entry| (entry.priority, entry.registration_id));
        self.index.insert(registration_id, (type_id, kind));
        registration_id
    }

    /// Unregisters the observer identified by `registration_id`.
    ///
    /// Returns `true` if an observer was removed, or `false` if unknown.
    pub fn unregister(&mut self, registration_id: u64) -> bool {
        let Some(key) = self.index.remove(&registration_id) else {
            return false;
        };
        if let Some(entries) = self.hooks.get_mut(&key) {
            entries.retain(|entry| entry.registration_id != registration_id);
            if entries.is_empty() {
                self.hooks.remove(&key);
            }
        }
        true
    }

    /// Returns the total number of currently registered observers.
    #[must_use]
    pub fn observer_count(&self) -> usize {
        self.index.len()
    }

    /// Returns `true` if at least one observer is registered for `(type_id, kind)`.
    #[must_use]
    pub fn has_observers(&self, type_id: ComponentTypeId, kind: ObserverKind) -> bool {
        self.hooks
            .get(&(type_id, kind))
            .is_some_and(|entries| !entries.is_empty())
    }

    /// Emits `event` to all matching observers in ascending `(priority, registration_id)` order.
    pub fn emit(&mut self, event: ObserverEvent, commands: &mut CommandBuffer, bus: &mut EventBus) {
        if let Some(entries) = self.hooks.get_mut(&(event.type_id, event.kind)) {
            for entry in entries {
                entry.observer.on_event(&event, commands, bus);
            }
        }
    }
}
