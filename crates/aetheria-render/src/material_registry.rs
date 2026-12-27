//! Deterministic runtime [`MaterialRegistry`] with hot-reload replacement and
//! 16-byte-aligned GPU uniform block packing.
//!
//! Registry storage is a [`BTreeMap`] keyed by material ID, so IDs, iteration,
//! revision tracking, and content hashing are reproducible across runs. Every
//! material mutation validates and canonicalizes the [`MaterialAsset`] first.

use std::collections::BTreeMap;

use aetheria_math::{StateHash, StateHasher};
use aetheria_spec::{
    MaterialAsset, MaterialBlendMode, MaterialError, SHADER_UNIFORM_ALIGNMENT_BYTES,
    SHADER_UNIFORM_LANES, ShaderUniformBlock,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::{BlendMode, MaterialEffect};

/// Domain separator used by [`MaterialRegistry::content_hash`].
pub const MATERIAL_REGISTRY_HASH_DOMAIN: &[u8] = b"aetheria.material_registry.v1";

/// Returns the renderer [`BlendMode`] corresponding to a spec [`MaterialBlendMode`].
#[must_use]
pub const fn blend_mode_for(mode: MaterialBlendMode) -> BlendMode {
    match mode {
        MaterialBlendMode::Alpha => BlendMode::Alpha,
        MaterialBlendMode::Additive => BlendMode::Additive,
        MaterialBlendMode::Multiply => BlendMode::Multiply,
    }
}

impl From<MaterialBlendMode> for BlendMode {
    fn from(mode: MaterialBlendMode) -> Self {
        blend_mode_for(mode)
    }
}

/// Error returned by registry registration, lookup, and uniform packing operations.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum MaterialRegistryError {
    /// The material asset failed spec validation.
    #[error("invalid material: {0}")]
    InvalidMaterial(#[from] MaterialError),
    /// A material with the same ID is already registered.
    #[error("material `{0}` is already registered")]
    DuplicateMaterial(String),
    /// No material with the requested ID exists in the registry.
    #[error("material `{0}` is not registered")]
    UnknownMaterial(String),
    /// The material exists but has no uniform block with the requested name.
    #[error("uniform block `{block}` not found in material `{material}`")]
    UnknownUniformBlock {
        /// Material ID that was queried.
        material: String,
        /// Missing uniform block name.
        block: String,
    },
}

/// Registry record for one registered material.
#[derive(Clone, Debug, PartialEq)]
pub struct RegisteredMaterial {
    /// Validated, canonicalized material asset.
    pub asset: MaterialAsset,
    /// Registry revision at which this material was last registered or replaced.
    pub revision: u64,
    /// Deterministic content hash of [`Self::asset`].
    pub content_hash: StateHash,
}

/// Binding metadata for a packed material uniform block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShaderUniformBinding {
    /// Material that owns this block.
    pub material_id: String,
    /// Unique uniform block name inside the material.
    pub block_name: String,
    /// Bind group index.
    pub group: u32,
    /// Binding index within the bind group.
    pub binding: u32,
    /// Number of packed uniform fields in the block.
    pub uniform_count: u32,
    /// Total GPU buffer size in bytes (always a multiple of 16).
    pub byte_len: u32,
}

/// One 16-byte-aligned packed uniform field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PackedUniformField {
    /// Uniform name from the source block.
    pub name: String,
    /// Byte offset from the start of the packed block (always a multiple of 16).
    pub offset_bytes: u32,
    /// Four `f32` lanes with trailing zero padding for narrower value kinds.
    pub lanes: [f32; SHADER_UNIFORM_LANES],
}

/// Packed GPU uniform block payload plus its binding metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PackedUniformBlock {
    /// Bind group / binding metadata and buffer size.
    pub binding: ShaderUniformBinding,
    /// Ordered fields matching the `data` lanes (sorted by uniform name).
    pub fields: Vec<PackedUniformField>,
    /// Flattened 16-byte-aligned `f32` lanes ready for GPU upload.
    pub data: Vec<f32>,
}

impl PackedUniformBlock {
    /// Packs a validated [`ShaderUniformBlock`] into 16-byte-aligned `f32` lanes.
    ///
    /// Each uniform occupies exactly one 16-byte slot (four `f32` lanes) in
    /// deterministic [`BTreeMap`] name order: `Float`/`Int`/`Bool` use lane 0,
    /// `Vec2` uses lanes 0..2, `Vec3` uses lanes 0..3, and `Vec4`/`Color` use all
    /// four lanes. Trailing lanes are always zero.
    pub fn from_uniform_block(
        material_id: &str,
        block: &ShaderUniformBlock,
    ) -> Result<Self, MaterialRegistryError> {
        block.validate()?;
        let mut fields = Vec::with_capacity(block.uniforms.len());
        let mut data = Vec::with_capacity(block.uniforms.len() * SHADER_UNIFORM_LANES);
        for (index, (name, value)) in block.uniforms.iter().enumerate() {
            let lanes = value.pack_lanes();
            let offset_bytes = u32::try_from(index)
                .unwrap_or(u32::MAX)
                .saturating_mul(SHADER_UNIFORM_ALIGNMENT_BYTES);
            fields.push(PackedUniformField {
                name: name.clone(),
                offset_bytes,
                lanes,
            });
            data.extend_from_slice(&lanes);
        }
        let uniform_count = u32::try_from(fields.len()).unwrap_or(u32::MAX);
        let byte_len = uniform_count.saturating_mul(SHADER_UNIFORM_ALIGNMENT_BYTES);
        let binding = ShaderUniformBinding {
            material_id: material_id.to_string(),
            block_name: block.name.clone(),
            group: block.group,
            binding: block.binding,
            uniform_count,
            byte_len,
        };
        Ok(Self {
            binding,
            fields,
            data,
        })
    }

    /// Total packed payload size in bytes (equals [`ShaderUniformBinding::byte_len`]).
    #[must_use]
    pub const fn byte_len(&self) -> u32 {
        self.binding.byte_len
    }

    /// Returns the packed field for `name`, if present.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&PackedUniformField> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// Returns the four packed lanes for `name`, if present.
    #[must_use]
    pub fn lanes(&self, name: &str) -> Option<&[f32; SHADER_UNIFORM_LANES]> {
        self.field(name).map(|field| &field.lanes)
    }

    /// Encodes the packed `f32` lanes as little-endian bytes.
    #[must_use]
    pub fn to_le_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * std::mem::size_of::<f32>());
        for lane in &self.data {
            out.extend_from_slice(&lane.to_le_bytes());
        }
        out
    }
}

/// Deterministic in-memory registry of validated [`MaterialAsset`]s.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialRegistry {
    materials: BTreeMap<String, RegisteredMaterial>,
    revision: u64,
    content_hash: StateHash,
}

impl Default for MaterialRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MaterialRegistry {
    /// Creates an empty registry at revision `0`.
    #[must_use]
    pub fn new() -> Self {
        let materials = BTreeMap::new();
        let content_hash = compute_registry_hash(&materials);
        Self {
            materials,
            revision: 0,
            content_hash,
        }
    }

    /// Monotonic registry revision incremented by every successful mutation.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Deterministic content hash over all registered materials in sorted ID order.
    #[must_use]
    pub const fn content_hash(&self) -> StateHash {
        self.content_hash
    }

    /// Number of registered materials.
    #[must_use]
    pub fn len(&self) -> usize {
        self.materials.len()
    }

    /// Returns `true` when no materials are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.materials.is_empty()
    }

    /// Looks up a material by ID.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&MaterialAsset> {
        self.materials.get(id).map(|entry| &entry.asset)
    }

    /// Looks up the full registration record (asset, revision, content hash).
    #[must_use]
    pub fn registration(&self, id: &str) -> Option<&RegisteredMaterial> {
        self.materials.get(id)
    }

    /// Returns `true` if `id` is registered.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.materials.contains_key(id)
    }

    /// Returns registered material IDs sorted lexicographically.
    #[must_use]
    pub fn ids(&self) -> Vec<&str> {
        self.materials.keys().map(String::as_str).collect()
    }

    /// Iterates `(id, asset)` pairs in deterministic sorted ID order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &MaterialAsset)> {
        self.materials
            .iter()
            .map(|(id, entry)| (id.as_str(), &entry.asset))
    }

    /// Iterates registered assets in deterministic sorted ID order.
    pub fn assets(&self) -> impl Iterator<Item = &MaterialAsset> {
        self.materials.values().map(|entry| &entry.asset)
    }

    /// Validates and registers a new material, rejecting duplicate IDs.
    ///
    /// Returns the registry revision after insertion. Duplicate or invalid assets
    /// leave the registry, revision, and content hash unchanged.
    pub fn register(&mut self, mut asset: MaterialAsset) -> Result<u64, MaterialRegistryError> {
        asset.canonicalize();
        asset.validate()?;
        let id = asset.id.clone();
        if self.materials.contains_key(&id) {
            return Err(MaterialRegistryError::DuplicateMaterial(id));
        }
        self.revision = self.revision.saturating_add(1);
        let content_hash = asset.content_hash();
        self.materials.insert(
            id,
            RegisteredMaterial {
                asset,
                revision: self.revision,
                content_hash,
            },
        );
        self.content_hash = compute_registry_hash(&self.materials);
        Ok(self.revision)
    }

    /// Validates and replaces an existing material in place (hot reload).
    ///
    /// Returns the new registry revision. Rejects unknown IDs and invalid assets
    /// without mutating existing state.
    pub fn replace(&mut self, mut asset: MaterialAsset) -> Result<u64, MaterialRegistryError> {
        asset.canonicalize();
        asset.validate()?;
        let id = asset.id.clone();
        if !self.materials.contains_key(&id) {
            return Err(MaterialRegistryError::UnknownMaterial(id));
        }
        self.revision = self.revision.saturating_add(1);
        let content_hash = asset.content_hash();
        self.materials.insert(
            id,
            RegisteredMaterial {
                asset,
                revision: self.revision,
                content_hash,
            },
        );
        self.content_hash = compute_registry_hash(&self.materials);
        Ok(self.revision)
    }

    /// Removes a material by ID, returning it when present.
    ///
    /// Removing an unknown ID is a no-op and does not advance the revision.
    pub fn remove(&mut self, id: &str) -> Option<MaterialAsset> {
        let removed = self.materials.remove(id)?;
        self.revision = self.revision.saturating_add(1);
        self.content_hash = compute_registry_hash(&self.materials);
        Some(removed.asset)
    }

    /// Removes all materials, advancing the revision only if the registry was non-empty.
    pub fn clear(&mut self) {
        if self.materials.is_empty() {
            return;
        }
        self.materials.clear();
        self.revision = self.revision.saturating_add(1);
        self.content_hash = compute_registry_hash(&self.materials);
    }

    /// Packs a single named uniform block for `material_id` with binding metadata.
    pub fn bind_block(
        &self,
        material_id: &str,
        block_name: &str,
    ) -> Result<PackedUniformBlock, MaterialRegistryError> {
        let asset = self
            .get(material_id)
            .ok_or_else(|| MaterialRegistryError::UnknownMaterial(material_id.to_string()))?;
        let block = asset
            .blocks
            .iter()
            .find(|block| block.name == block_name)
            .ok_or_else(|| MaterialRegistryError::UnknownUniformBlock {
                material: material_id.to_string(),
                block: block_name.to_string(),
            })?;
        PackedUniformBlock::from_uniform_block(material_id, block)
    }

    /// Packs every declared uniform block for `material_id` in canonical sorted order.
    pub fn pack_material_blocks(
        &self,
        material_id: &str,
    ) -> Result<Vec<PackedUniformBlock>, MaterialRegistryError> {
        let asset = self
            .get(material_id)
            .ok_or_else(|| MaterialRegistryError::UnknownMaterial(material_id.to_string()))?;
        asset
            .blocks
            .iter()
            .map(|block| PackedUniformBlock::from_uniform_block(material_id, block))
            .collect()
    }

    /// Total packed uniform buffer bytes across all blocks of `material_id`.
    pub fn total_uniform_buffer_bytes(
        &self,
        material_id: &str,
    ) -> Result<u32, MaterialRegistryError> {
        let blocks = self.pack_material_blocks(material_id)?;
        Ok(blocks
            .iter()
            .fold(0u32, |total, block| total.saturating_add(block.byte_len())))
    }

    /// Maps a registered material's blend mode to the renderer [`BlendMode`].
    #[must_use]
    pub fn blend_mode(&self, material_id: &str) -> Option<BlendMode> {
        self.get(material_id)
            .map(|asset| blend_mode_for(asset.blend_mode))
    }

    /// Builds a renderer [`MaterialEffect`] from a material's render flags and blend mode.
    #[must_use]
    pub fn material_effect(&self, material_id: &str) -> Option<MaterialEffect> {
        let asset = self.get(material_id)?;
        let flags = &asset.render_flags;
        let mut effect =
            MaterialEffect::default().with_blend_mode(blend_mode_for(asset.blend_mode));
        if flags.hit_flash != 0.0 {
            effect = effect.with_hit_flash(flags.hit_flash);
        }
        if flags.pixel_outline {
            effect = effect.with_pixel_outline(flags.outline_width_px);
        }
        if flags.dissolve != 0.0 {
            effect = effect.with_dissolve(flags.dissolve);
        }
        if flags.water_ripple != 0.0 {
            effect = effect.with_water_ripple(flags.water_ripple);
        }
        if flags.rim_light != 0.0 {
            effect = effect.with_rim_light(flags.rim_light);
        }
        Some(effect)
    }
}

fn compute_registry_hash(materials: &BTreeMap<String, RegisteredMaterial>) -> StateHash {
    let mut hasher = StateHasher::new();
    hasher.update_bytes(MATERIAL_REGISTRY_HASH_DOMAIN);
    hasher.update_u64(materials.len() as u64);
    for (id, entry) in materials {
        hasher.update_str(id);
        hasher.update_hash(entry.content_hash);
    }
    hasher.finalize()
}
