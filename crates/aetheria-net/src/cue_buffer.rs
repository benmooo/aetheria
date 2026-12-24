//! Presentation cue buffering and deduplication across rollback resimulations.

use std::collections::BTreeSet;

use aetheria_ecs::EntityId;
use aetheria_math::Tick;
use aetheria_sim::PresentationCue;

/// Canonical deduplication key `(tick, cue_id, entity_id)` (ADR-0012 §2.2).
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct CueKey {
    /// Tick on which the cue was emitted.
    pub tick: Tick,
    /// Stable cue identifier.
    pub cue_id: String,
    /// Optional associated entity.
    pub entity_id: Option<EntityId>,
}

impl CueKey {
    /// Extracts the canonical deduplication key from a [`PresentationCue`].
    #[must_use]
    pub fn from_cue(cue: &PresentationCue) -> Self {
        Self {
            tick: cue.tick,
            cue_id: cue.cue_id.clone(),
            entity_id: cue.entity_id,
        }
    }
}

/// Buffers downstream [`PresentationCue`]s and suppresses duplicates triggered during
/// rollback replay by tracking emitted `(tick, cue_id, entity_id)` keys.
#[derive(Clone, Debug, Default)]
pub struct CueDedupBuffer {
    seen_keys: BTreeSet<CueKey>,
    pending: Vec<PresentationCue>,
    suppressed_count: u64,
}

impl CueDedupBuffer {
    /// Creates an empty cue deduplication buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a single cue, returning `true` if it was newly accepted or `false` if suppressed.
    pub fn record(&mut self, cue: PresentationCue) -> bool {
        let key = CueKey::from_cue(&cue);
        if self.seen_keys.insert(key) {
            self.pending.push(cue);
            true
        } else {
            self.suppressed_count = self.suppressed_count.saturating_add(1);
            false
        }
    }

    /// Records a batch of cues emitted during a step or rollback replay tick.
    pub fn record_batch(&mut self, cues: impl IntoIterator<Item = PresentationCue>) -> usize {
        let mut accepted = 0usize;
        for cue in cues {
            if self.record(cue) {
                accepted += 1;
            }
        }
        accepted
    }

    /// Drains all accepted, deduplicated cues ready for audio/VFX presentation.
    pub fn drain_pending(&mut self) -> Vec<PresentationCue> {
        std::mem::take(&mut self.pending)
    }

    /// Returns the number of accepted cues currently waiting to be drained.
    #[inline]
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Returns the number of duplicate cues suppressed across rollback replays.
    #[inline]
    #[must_use]
    pub const fn suppressed_count(&self) -> u64 {
        self.suppressed_count
    }

    /// Returns the number of active deduplication keys retained in the window.
    #[inline]
    #[must_use]
    pub fn tracked_keys_len(&self) -> usize {
        self.seen_keys.len()
    }

    /// Drops tracking keys strictly older than `confirmed_tick` so memory stays bounded.
    pub fn prune_before(&mut self, confirmed_tick: Tick) {
        self.seen_keys.retain(|k| k.tick >= confirmed_tick);
    }

    /// Clears all buffered cues and seen keys.
    pub fn clear(&mut self) {
        self.seen_keys.clear();
        self.pending.clear();
        self.suppressed_count = 0;
    }
}
