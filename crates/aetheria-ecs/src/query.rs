//! Deterministic two-component ECS join queries in canonical ascending [`EntityId`] order.

use std::iter::FusedIterator;

use crate::entity::EntityId;
use crate::schema::Component;
use crate::storage::SparseColumn;
use crate::world::World;

/// Borrowed tuple item yielded by [`Query2`].
pub type Query2Item<'a, A, B> = (EntityId, &'a A, &'a B);

/// Deterministic two-component join query yielding `(EntityId, &A, &B)`
/// in canonical ascending [`EntityId`] order.
#[derive(Clone, Debug)]
pub struct Query2<'a, A: Component, B: Component> {
    entries: Vec<Query2Item<'a, A, B>>,
    cursor: usize,
}

impl<'a, A: Component, B: Component> Query2<'a, A, B> {
    /// Builds a deterministic two-component join over all alive entities in `world`.
    #[must_use]
    pub fn new(world: &'a World) -> Self {
        let Some(col_a) = world.column::<A>() else {
            return Self::empty();
        };
        let Some(col_b) = world.column::<B>() else {
            return Self::empty();
        };
        let mut entries = join_columns(col_a, col_b);
        entries.retain(|&(id, _, _)| world.is_alive(id));
        Self { entries, cursor: 0 }
    }

    /// Builds a deterministic two-component join directly from optional [`SparseColumn`]s.
    #[must_use]
    pub fn from_columns(
        col_a: Option<&'a SparseColumn<A>>,
        col_b: Option<&'a SparseColumn<B>>,
    ) -> Self {
        let (Some(a), Some(b)) = (col_a, col_b) else {
            return Self::empty();
        };
        Self {
            entries: join_columns(a, b),
            cursor: 0,
        }
    }

    #[must_use]
    const fn empty() -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
        }
    }

    /// Returns the number of remaining matched entities.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len().saturating_sub(self.cursor)
    }

    /// Returns `true` when no matched entities remain.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the remaining matched `(EntityId, &A, &B)` entries as a canonical slice.
    #[must_use]
    pub fn as_slice(&self) -> &[Query2Item<'a, A, B>] {
        &self.entries[self.cursor..]
    }

    /// Clones the remaining matched entries into an owned `Vec<(EntityId, A, B)>`.
    #[must_use]
    pub fn to_owned_vec(&self) -> Vec<(EntityId, A, B)> {
        self.as_slice()
            .iter()
            .map(|&(id, a, b)| (id, a.clone(), b.clone()))
            .collect()
    }
}

fn join_columns<'a, A: Component, B: Component>(
    col_a: &'a SparseColumn<A>,
    col_b: &'a SparseColumn<B>,
) -> Vec<Query2Item<'a, A, B>> {
    if col_a.len() <= col_b.len() {
        let mut entries = Vec::with_capacity(col_a.len());
        for (id, a) in col_a.iter_sorted() {
            if let Some(b) = col_b.get(id) {
                entries.push((id, a, b));
            }
        }
        entries
    } else {
        let mut entries = Vec::with_capacity(col_b.len());
        for (id, b) in col_b.iter_sorted() {
            if let Some(a) = col_a.get(id) {
                entries.push((id, a, b));
            }
        }
        entries
    }
}

impl<'a, A: Component, B: Component> Iterator for Query2<'a, A, B> {
    type Item = Query2Item<'a, A, B>;

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.entries.get(self.cursor).copied()?;
        self.cursor += 1;
        Some(item)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.len();
        (rem, Some(rem))
    }
}

impl<A: Component, B: Component> ExactSizeIterator for Query2<'_, A, B> {
    fn len(&self) -> usize {
        Query2::len(self)
    }
}

impl<A: Component, B: Component> FusedIterator for Query2<'_, A, B> {}

impl World {
    /// Queries all live entities having both `A` and `B`, yielding
    /// `(EntityId, &A, &B)` in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn query2<A: Component, B: Component>(&self) -> Query2<'_, A, B> {
        Query2::new(self)
    }
}
