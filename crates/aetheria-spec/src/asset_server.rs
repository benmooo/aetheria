//! Deterministic in-memory virtual asset server with hot-reload invalidation.
//!
//! [`AssetServer`] hosts an [`AssetPack`], hands out copyable [`AssetHandle`]s, and
//! invalidates stale handles when a reload changes an entry's content hash. Reloading
//! identical content keeps existing handles valid. All state transitions are pure and
//! counter-driven with no clocks or ambient I/O, so behavior is identical on native and
//! `wasm32-unknown-unknown` targets.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::StateHash;
use serde::{Deserialize, Serialize};

use crate::asset_pack::{AssetHandle, AssetPack, AssetPackError};

/// Summary of a deterministic pack installation or hot-reload operation.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssetReloadReport {
    /// Paths newly added by this load, in canonical sorted order.
    pub added: Vec<String>,
    /// Paths present before and absent after, in canonical sorted order.
    pub removed: Vec<String>,
    /// Paths whose content hash changed, in canonical sorted order.
    pub changed: Vec<String>,
    /// Number of paths present before and after with identical content hashes.
    pub unchanged_count: usize,
    /// Total entries invalidated by this operation (`changed + removed`).
    pub invalidated: usize,
    /// Canonical pack hash after the operation.
    pub pack_hash: StateHash,
    /// Server operation revision after the operation.
    pub revision: u64,
}

/// Snapshot of [`AssetServer`] contents and lifetime counters.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssetServerStats {
    /// Number of manifest entries currently served.
    pub entry_count: usize,
    /// Number of deduplicated content blobs currently stored.
    pub blob_count: usize,
    /// Sum of current manifest entry sizes in bytes.
    pub total_entry_bytes: u64,
    /// Sum of deduplicated blob sizes in bytes.
    pub total_blob_bytes: u64,
    /// Monotonic operation revision, incremented on every load/reload operation.
    pub revision: u64,
    /// Number of successful initial/replacement pack loads.
    pub load_count: u64,
    /// Number of successful pack or single-entry reload operations.
    pub reload_count: u64,
    /// Total number of entries invalidated by content changes or removals.
    pub invalidation_count: u64,
}

/// Borrowed view of an asset resolved from a currently valid [`AssetHandle`].
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct ResolvedAsset<'a> {
    /// Canonical asset path.
    pub path: &'a str,
    /// Optional asset kind metadata.
    pub kind: Option<&'a str>,
    /// Content hash of the resolved revision.
    pub content_hash: StateHash,
    /// Per-path generation of the resolved revision.
    pub generation: u64,
    /// Borrowed payload bytes.
    pub bytes: &'a [u8],
}

/// In-memory virtual filesystem serving an [`AssetPack`] with handle invalidation.
#[derive(Clone, Debug)]
pub struct AssetServer {
    pack: AssetPack,
    generations: BTreeMap<String, u64>,
    path_index: BTreeMap<StateHash, String>,
    revision: u64,
    load_count: u64,
    reload_count: u64,
    invalidation_count: u64,
}

impl Default for AssetServer {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetServer {
    /// Creates an empty asset server with zeroed counters.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pack: AssetPack::new(),
            generations: BTreeMap::new(),
            path_index: BTreeMap::new(),
            revision: 0,
            load_count: 0,
            reload_count: 0,
            invalidation_count: 0,
        }
    }

    /// Creates a server and immediately loads `pack`.
    #[must_use]
    pub fn with_pack(pack: AssetPack) -> Self {
        let mut server = Self::new();
        let _report = server.load_pack(pack);
        server
    }

    /// Returns the hosted asset pack.
    #[must_use]
    pub fn pack(&self) -> &AssetPack {
        &self.pack
    }

    /// Consumes the server and returns the hosted asset pack.
    #[must_use]
    pub fn into_pack(self) -> AssetPack {
        self.pack
    }

    /// Loads or replaces the hosted pack, returning a diff report for prior entries.
    ///
    /// Initial loads mark all entries as added with generation `1`. Replacing a server's
    /// pack bumps the generation of changed entries and counts any changed or removed
    /// entries as invalidations.
    pub fn load_pack(&mut self, pack: AssetPack) -> AssetReloadReport {
        let report = self.install_pack(pack);
        self.load_count = self.load_count.saturating_add(1);
        report
    }

    /// Alias for [`AssetServer::apply_hot_reload`].
    pub fn reload_pack(&mut self, pack: AssetPack) -> AssetReloadReport {
        self.apply_hot_reload(pack)
    }

    /// Hot-reloads the hosted pack, preserving handles for unchanged content.
    ///
    /// Entries with changed content hashes get a bumped generation so previously issued
    /// handles become stale. Removed entries invalidate their handles. Entries with
    /// identical content hashes retain their generation and existing handles stay valid.
    pub fn apply_hot_reload(&mut self, pack: AssetPack) -> AssetReloadReport {
        let report = self.install_pack(pack);
        self.reload_count = self.reload_count.saturating_add(1);
        report
    }

    /// Reloads one existing entry's payload in place and returns its current handle.
    ///
    /// Returns [`AssetPackError::MissingEntry`] when `path` is not currently hosted.
    /// Identical bytes keep the entry generation (and existing handles valid); changed
    /// bytes bump the generation and invalidate old handles.
    pub fn reload_entry(
        &mut self,
        path: &str,
        bytes: &[u8],
    ) -> Result<AssetHandle, AssetPackError> {
        let Some(existing) = self.pack.entry(path) else {
            return Err(AssetPackError::MissingEntry(path.to_string()));
        };
        let old_hash = existing.hash;
        let kind = existing.kind.clone();
        let max_payload = u32::MAX as usize;
        if bytes.len() > max_payload {
            return Err(AssetPackError::AssetTooLarge {
                path: path.to_string(),
                size: bytes.len(),
                limit: max_payload,
            });
        }
        let new_hash = StateHash::from(blake3::hash(bytes));
        let changed = new_hash != old_hash;
        if changed {
            self.pack.insert(path, kind.as_deref(), bytes)?;
        }
        let current_generation = self.generations.get(path).copied().unwrap_or(1);
        let new_generation = if changed {
            current_generation.saturating_add(1)
        } else {
            current_generation
        };
        self.generations.insert(path.to_string(), new_generation);
        self.revision = self.revision.saturating_add(1);
        self.reload_count = self.reload_count.saturating_add(1);
        if changed {
            self.invalidation_count = self.invalidation_count.saturating_add(1);
        }
        Ok(AssetHandle::for_path(path, new_hash, new_generation))
    }

    /// Returns the current handle for `path`, or `None` if the path is not hosted.
    #[must_use]
    pub fn handle_for_path(&self, path: &str) -> Option<AssetHandle> {
        let entry = self.pack.entry(path)?;
        let generation = *self.generations.get(path)?;
        Some(AssetHandle::for_path(path, entry.hash, generation))
    }

    /// Resolves `handle` to its asset view, returning `None` if the handle is stale or
    /// its path is no longer hosted.
    #[must_use]
    pub fn resolve(&self, handle: AssetHandle) -> Option<ResolvedAsset<'_>> {
        let path = self.path_index.get(&handle.path_hash())?;
        let entry = self.pack.entry(path)?;
        let generation = *self.generations.get(path)?;
        if entry.hash != handle.content_hash() || generation != handle.generation() {
            return None;
        }
        let bytes = self.pack.get(path)?;
        Some(ResolvedAsset {
            path: entry.path.as_str(),
            kind: entry.kind.as_deref(),
            content_hash: entry.hash,
            generation,
            bytes,
        })
    }

    /// Returns `true` when `handle` still resolves to its original content and generation.
    #[must_use]
    pub fn is_valid(&self, handle: AssetHandle) -> bool {
        self.resolve(handle).is_some()
    }

    /// Reads payload bytes through `handle`, returning `None` if it is stale.
    #[must_use]
    pub fn read_bytes(&self, handle: AssetHandle) -> Option<&[u8]> {
        self.resolve(handle).map(|asset| asset.bytes)
    }

    /// Reads payload bytes directly by path, bypassing handle generation checks.
    #[must_use]
    pub fn read_path(&self, path: &str) -> Option<&[u8]> {
        self.pack.get(path)
    }

    /// Resolves a handle's path string, even if the handle is stale.
    #[must_use]
    pub fn path_of(&self, handle: AssetHandle) -> Option<&str> {
        self.path_index.get(&handle.path_hash()).map(String::as_str)
    }

    /// Returns the current generation of `path`, or `None` if it is not hosted.
    #[must_use]
    pub fn generation(&self, path: &str) -> Option<u64> {
        self.generations.get(path).copied()
    }

    /// Returns a snapshot of current contents and counters.
    #[must_use]
    pub fn stats(&self) -> AssetServerStats {
        AssetServerStats {
            entry_count: self.pack.len(),
            blob_count: self.pack.blob_count(),
            total_entry_bytes: self.pack.total_entry_bytes(),
            total_blob_bytes: self.pack.total_blob_bytes(),
            revision: self.revision,
            load_count: self.load_count,
            reload_count: self.reload_count,
            invalidation_count: self.invalidation_count,
        }
    }

    fn install_pack(&mut self, pack: AssetPack) -> AssetReloadReport {
        let mut paths = BTreeSet::new();
        for entry in self.pack.entries() {
            paths.insert(entry.path.clone());
        }
        for entry in pack.entries() {
            paths.insert(entry.path.clone());
        }

        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut changed = Vec::new();
        let mut unchanged_count = 0_usize;
        let mut new_generations = BTreeMap::new();

        for path in paths {
            let old = self.pack.entry(&path).map(|entry| entry.hash);
            let new = pack.entry(&path).map(|entry| entry.hash);
            match (old, new) {
                (None, Some(_)) => {
                    new_generations.insert(path.clone(), 1);
                    added.push(path);
                }
                (Some(_), None) => {
                    removed.push(path);
                }
                (Some(old_hash), Some(new_hash)) => {
                    let old_generation = self.generations.get(&path).copied().unwrap_or(1);
                    if old_hash == new_hash {
                        new_generations.insert(path, old_generation);
                        unchanged_count += 1;
                    } else {
                        new_generations.insert(path.clone(), old_generation.saturating_add(1));
                        changed.push(path);
                    }
                }
                (None, None) => {}
            }
        }

        let invalidated = changed.len() + removed.len();
        self.pack = pack;
        self.generations = new_generations;
        self.rebuild_path_index();
        self.revision = self.revision.saturating_add(1);
        self.invalidation_count = self.invalidation_count.saturating_add(invalidated as u64);

        AssetReloadReport {
            added,
            removed,
            changed,
            unchanged_count,
            invalidated,
            pack_hash: self.pack.pack_hash(),
            revision: self.revision,
        }
    }

    fn rebuild_path_index(&mut self) {
        self.path_index = self
            .pack
            .entries()
            .map(|entry| (AssetHandle::path_digest(&entry.path), entry.path.clone()))
            .collect();
    }
}
