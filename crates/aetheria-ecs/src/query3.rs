//! Deterministic three-component ECS join queries in canonical ascending [`EntityId`] order.

use std::iter::FusedIterator;

use crate::entity::EntityId;
use crate::schema::Component;
use crate::storage::SparseColumn;
use crate::world::World;

/// Borrowed tuple item yielded by [`Query3`].
pub type Query3Item<'a, A, B, C> = (EntityId, &'a A, &'a B, &'a C);

/// Deterministic three-component join query yielding `(EntityId, &A, &B, &C)`
/// in canonical ascending [`EntityId`] order.
#[derive(Clone, Debug)]
pub struct Query3<'a, A: Component, B: Component, C: Component> {
    entries: Vec<Query3Item<'a, A, B, C>>,
    cursor: usize,
}

impl<'a, A: Component, B: Component, C: Component> Query3<'a, A, B, C> {
    /// Builds a deterministic three-component join over all alive entities in `world`.
    #[must_use]
    pub fn new(world: &'a World) -> Self {
        let Some(col_a) = world.column::<A>() else {
            return Self::empty();
        };
        let Some(col_b) = world.column::<B>() else {
            return Self::empty();
        };
        let Some(col_c) = world.column::<C>() else {
            return Self::empty();
        };
        let mut entries = join_three_columns(col_a, col_b, col_c);
        entries.retain(|&(id, _, _, _)| world.is_alive(id));
        Self { entries, cursor: 0 }
    }

    /// Builds a deterministic three-component join directly from optional [`SparseColumn`]s.
    #[must_use]
    pub fn from_columns(
        col_a: Option<&'a SparseColumn<A>>,
        col_b: Option<&'a SparseColumn<B>>,
        col_c: Option<&'a SparseColumn<C>>,
    ) -> Self {
        let (Some(a), Some(b), Some(c)) = (col_a, col_b, col_c) else {
            return Self::empty();
        };
        Self {
            entries: join_three_columns(a, b, c),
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

    /// Returns the remaining matched `(EntityId, &A, &B, &C)` entries as a canonical slice.
    #[must_use]
    pub fn as_slice(&self) -> &[Query3Item<'a, A, B, C>] {
        &self.entries[self.cursor..]
    }

    /// Clones the remaining matched entries into an owned `Vec<(EntityId, A, B, C)>`.
    #[must_use]
    pub fn to_owned_vec(&self) -> Vec<(EntityId, A, B, C)> {
        self.as_slice()
            .iter()
            .map(|&(id, a, b, c)| (id, a.clone(), b.clone(), c.clone()))
            .collect()
    }
}

fn join_three_columns<'a, A: Component, B: Component, C: Component>(
    col_a: &'a SparseColumn<A>,
    col_b: &'a SparseColumn<B>,
    col_c: &'a SparseColumn<C>,
) -> Vec<Query3Item<'a, A, B, C>> {
    let len_a = col_a.len();
    let len_b = col_b.len();
    let len_c = col_c.len();

    if len_a <= len_b && len_a <= len_c {
        let mut entries = Vec::with_capacity(len_a);
        for (id, a) in col_a.iter_sorted() {
            if let (Some(b), Some(c)) = (col_b.get(id), col_c.get(id)) {
                entries.push((id, a, b, c));
            }
        }
        entries
    } else if len_b <= len_c {
        let mut entries = Vec::with_capacity(len_b);
        for (id, b) in col_b.iter_sorted() {
            if let (Some(a), Some(c)) = (col_a.get(id), col_c.get(id)) {
                entries.push((id, a, b, c));
            }
        }
        entries
    } else {
        let mut entries = Vec::with_capacity(len_c);
        for (id, c) in col_c.iter_sorted() {
            if let (Some(a), Some(b)) = (col_a.get(id), col_b.get(id)) {
                entries.push((id, a, b, c));
            }
        }
        entries
    }
}

impl<'a, A: Component, B: Component, C: Component> Iterator for Query3<'a, A, B, C> {
    type Item = Query3Item<'a, A, B, C>;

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

impl<A: Component, B: Component, C: Component> ExactSizeIterator for Query3<'_, A, B, C> {
    fn len(&self) -> usize {
        Query3::len(self)
    }
}

impl<A: Component, B: Component, C: Component> FusedIterator for Query3<'_, A, B, C> {}

impl World {
    /// Queries all live entities having `A`, `B`, and `C`, yielding
    /// `(EntityId, &A, &B, &C)` in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn query3<A: Component, B: Component, C: Component>(&self) -> Query3<'_, A, B, C> {
        Query3::new(self)
    }
}
