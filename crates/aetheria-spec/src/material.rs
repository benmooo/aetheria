//! Data-driven `MaterialAsset` and `ShaderUniformBlock` schemas with validated,
//! deterministic TOML serialization.
//!
//! Materials are pure data: a material references a shader, declares one or more
//! uniform blocks (`group`/`binding` + deterministic [`BTreeMap`] uniforms), loose
//! material uniforms, texture slots, and render flags. All floating-point values are
//! canonicalized (`-0.0` -> `+0.0`) so hashes and canonical TOML are reproducible.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{StateHash, StateHasher, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::diagnostic::is_safe_relative_path;

/// Number of `f32` lanes reserved per shader uniform (16 bytes).
pub const SHADER_UNIFORM_LANES: usize = 4;

/// Byte alignment of every packed shader uniform field.
pub const SHADER_UNIFORM_ALIGNMENT_BYTES: u32 = 16;

/// Maximum accepted length of a material identifier.
pub const MAX_MATERIAL_ID_LEN: usize = 128;

/// Maximum accepted length of a shader reference.
pub const MAX_SHADER_REF_LEN: usize = 256;

/// Domain separator used by [`MaterialAsset::content_hash`].
pub const MATERIAL_HASH_DOMAIN: &[u8] = b"aetheria.material_asset.v1";

/// Material pipeline blend mode (maps to renderer `BlendMode`).
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MaterialBlendMode {
    /// Standard straight-alpha blending (default).
    #[default]
    Alpha,
    /// Additive glow blending.
    Additive,
    /// Multiplicative blending.
    Multiply,
}

impl MaterialBlendMode {
    /// Canonical lowercase string identifier used in TOML and hashes.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Additive => "additive",
            Self::Multiply => "multiply",
        }
    }
}

/// Optional render flags and built-in material effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialRenderFlags {
    /// Enables double-sided rasterization (overrides back-face culling).
    pub double_sided: bool,
    /// Enables back-face culling when not double-sided (default `true`).
    pub cull_back_faces: bool,
    /// Emissive intensity multiplier (`0.0` disables emission, must be finite and `>= 0`).
    pub emissive: f32,
    /// Hit-flash strength toward white (`0.0..=1.0`).
    pub hit_flash: f32,
    /// Enables a crisp pixel outline around SDF shapes or alpha-tested sprites.
    pub pixel_outline: bool,
    /// Outline thickness in pixels/world units.
    pub outline_width_px: u8,
    /// Procedural noise dissolve threshold (`0.0..=1.0`).
    pub dissolve: f32,
    /// Water ripple / refraction wave strength (`0.0..=1.0`).
    pub water_ripple: f32,
    /// Directional / edge rim-lighting intensity (`0.0..=1.0`).
    pub rim_light: f32,
}

impl Default for MaterialRenderFlags {
    fn default() -> Self {
        Self {
            double_sided: false,
            cull_back_faces: true,
            emissive: 0.0,
            hit_flash: 0.0,
            pixel_outline: false,
            outline_width_px: 0,
            dissolve: 0.0,
            water_ripple: 0.0,
            rim_light: 0.0,
        }
    }
}

impl MaterialRenderFlags {
    /// Canonicalizes signed zeros in all floating-point fields.
    pub fn canonicalize(&mut self) {
        self.emissive = canonicalize_f32(self.emissive);
        self.hit_flash = canonicalize_f32(self.hit_flash);
        self.dissolve = canonicalize_f32(self.dissolve);
        self.water_ripple = canonicalize_f32(self.water_ripple);
        self.rim_light = canonicalize_f32(self.rim_light);
    }

    /// Validates finite ranges for all render flag floats.
    pub fn validate(&self) -> Result<(), MaterialError> {
        if !self.emissive.is_finite() || self.emissive < 0.0 {
            return Err(MaterialError::InvalidRenderFlag(
                "emissive",
                format!("must be finite and >= 0, got {}", self.emissive),
            ));
        }
        for (field, value) in [
            ("hit_flash", self.hit_flash),
            ("dissolve", self.dissolve),
            ("water_ripple", self.water_ripple),
            ("rim_light", self.rim_light),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(MaterialError::InvalidRenderFlag(
                    field,
                    format!("must be finite and within 0.0..=1.0, got {value}"),
                ));
            }
        }
        Ok(())
    }
}

/// Typed shader uniform value.
///
/// Serializes as `{ kind = "<variant>", value = ... }` in TOML so every variant
/// round-trips deterministically through `toml::to_string` / `toml::from_str`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ShaderUniformValue {
    /// Scalar `f32` (packs into lane 0).
    Float(f32),
    /// Two-component vector (packs into lanes 0..2; lanes 2..4 are zero padding).
    Vec2([f32; 2]),
    /// Three-component vector (packs into lanes 0..3; lane 3 is zero padding).
    Vec3([f32; 3]),
    /// Four-component vector (packs into all four lanes).
    Vec4([f32; 4]),
    /// RGBA color (packs into all four lanes identically to [`Self::Vec4`]).
    Color([f32; 4]),
    /// Signed 32-bit integer (packs into lane 0 as `f32`).
    Int(i32),
    /// Boolean flag (packs into lane 0 as `1.0` or `0.0`).
    Bool(bool),
}

impl ShaderUniformValue {
    /// Canonical `kind` tag used in TOML and hashing.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Float(_) => "float",
            Self::Vec2(_) => "vec2",
            Self::Vec3(_) => "vec3",
            Self::Vec4(_) => "vec4",
            Self::Color(_) => "color",
            Self::Int(_) => "int",
            Self::Bool(_) => "bool",
        }
    }

    /// Returns `true` when every floating-point component is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        match self {
            Self::Float(v) => v.is_finite(),
            Self::Vec2(v) => v.iter().all(|x| x.is_finite()),
            Self::Vec3(v) => v.iter().all(|x| x.is_finite()),
            Self::Vec4(v) | Self::Color(v) => v.iter().all(|x| x.is_finite()),
            Self::Int(_) | Self::Bool(_) => true,
        }
    }

    /// Normalizes `-0.0` to `+0.0` in every floating-point component.
    pub fn canonicalize(&mut self) {
        match self {
            Self::Float(v) => *v = canonicalize_f32(*v),
            Self::Vec2(v) => v.iter_mut().for_each(|x| *x = canonicalize_f32(*x)),
            Self::Vec3(v) => v.iter_mut().for_each(|x| *x = canonicalize_f32(*x)),
            Self::Vec4(v) | Self::Color(v) => {
                v.iter_mut().for_each(|x| *x = canonicalize_f32(*x));
            }
            Self::Int(_) | Self::Bool(_) => {}
        }
    }

    /// Validates that the value is finite, reporting `name` on failure.
    pub fn validate(&self, name: &str) -> Result<(), MaterialError> {
        if self.is_finite() {
            Ok(())
        } else {
            Err(MaterialError::NonFiniteUniform(
                name.to_string(),
                self.kind_str(),
            ))
        }
    }

    /// Packs the value into four canonical `f32` lanes for 16-byte aligned GPU uploads.
    ///
    /// `Vec2` and `Vec3` zero-pad trailing lanes; `Int` converts to `f32`; `Bool`
    /// becomes `1.0` / `0.0`. Signed zeros are normalized.
    #[must_use]
    pub fn pack_lanes(&self) -> [f32; SHADER_UNIFORM_LANES] {
        match *self {
            Self::Float(v) => [canonicalize_f32(v), 0.0, 0.0, 0.0],
            Self::Vec2([x, y]) => [canonicalize_f32(x), canonicalize_f32(y), 0.0, 0.0],
            Self::Vec3([x, y, z]) => [
                canonicalize_f32(x),
                canonicalize_f32(y),
                canonicalize_f32(z),
                0.0,
            ],
            Self::Vec4([x, y, z, w]) | Self::Color([x, y, z, w]) => [
                canonicalize_f32(x),
                canonicalize_f32(y),
                canonicalize_f32(z),
                canonicalize_f32(w),
            ],
            Self::Int(v) => [v as f32, 0.0, 0.0, 0.0],
            Self::Bool(v) => [if v { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
        }
    }
}

/// Named uniform block bound to `(group, binding)` in a shader pipeline layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShaderUniformBlock {
    /// Unique block name within the material (e.g., `"FrameUniforms"`).
    pub name: String,
    /// Bind group index.
    #[serde(default)]
    pub group: u32,
    /// Binding index within the bind group.
    #[serde(default)]
    pub binding: u32,
    /// Named uniform values sorted deterministically by key.
    #[serde(default)]
    pub uniforms: BTreeMap<String, ShaderUniformValue>,
}

impl ShaderUniformBlock {
    /// Creates a new uniform block.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        group: u32,
        binding: u32,
        uniforms: BTreeMap<String, ShaderUniformValue>,
    ) -> Self {
        Self {
            name: name.into(),
            group,
            binding,
            uniforms,
        }
    }

    /// Canonicalizes signed zeros in all uniform values.
    pub fn canonicalize(&mut self) {
        for value in self.uniforms.values_mut() {
            value.canonicalize();
        }
    }

    /// Validates the block name, unique-symbol uniform names, and finite values.
    pub fn validate(&self) -> Result<(), MaterialError> {
        if !is_valid_symbol_name(&self.name) {
            return Err(MaterialError::InvalidBlockName(self.name.clone()));
        }
        for (name, value) in &self.uniforms {
            if !is_valid_symbol_name(name) {
                return Err(MaterialError::InvalidUniformName(name.clone()));
            }
            value.validate(name)?;
        }
        Ok(())
    }

    /// Total packed size in bytes when every uniform occupies a 16-byte aligned slot.
    #[must_use]
    pub fn packed_byte_len(&self) -> u32 {
        let count = u32::try_from(self.uniforms.len()).unwrap_or(u32::MAX);
        count.saturating_mul(SHADER_UNIFORM_ALIGNMENT_BYTES)
    }
}

/// Complete data-driven material definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialAsset {
    /// Stable material identifier (e.g., `"sprite.default"`).
    pub id: String,
    /// Shader reference (identifier or path-safe relative shader path).
    pub shader: String,
    /// Pipeline blend mode (defaults to [`MaterialBlendMode::Alpha`]).
    #[serde(default)]
    pub blend_mode: MaterialBlendMode,
    /// Declared uniform blocks with unique names and `(group, binding)` pairs.
    #[serde(default)]
    pub blocks: Vec<ShaderUniformBlock>,
    /// Loose material-level uniforms keyed by name.
    #[serde(default)]
    pub uniforms: BTreeMap<String, ShaderUniformValue>,
    /// Texture slot name -> safe relative texture path.
    #[serde(default)]
    pub texture_slots: BTreeMap<String, String>,
    /// Render flags and built-in material effects.
    #[serde(default)]
    pub render_flags: MaterialRenderFlags,
}

impl MaterialAsset {
    /// Creates a minimal material with default blend mode, blocks, and render flags.
    #[must_use]
    pub fn new(id: impl Into<String>, shader: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            shader: shader.into(),
            blend_mode: MaterialBlendMode::default(),
            blocks: Vec::new(),
            uniforms: BTreeMap::new(),
            texture_slots: BTreeMap::new(),
            render_flags: MaterialRenderFlags::default(),
        }
    }

    /// Canonicalizes all float values and sorts uniform blocks by `(group, binding, name)`.
    pub fn canonicalize(&mut self) {
        self.render_flags.canonicalize();
        for value in self.uniforms.values_mut() {
            value.canonicalize();
        }
        self.blocks.sort_by(|a, b| {
            (a.group, a.binding, a.name.as_str()).cmp(&(b.group, b.binding, b.name.as_str()))
        });
        for block in &mut self.blocks {
            block.canonicalize();
        }
    }

    /// Validates identifiers, shader reference, blocks, uniforms, texture slots, and flags.
    pub fn validate(&self) -> Result<(), MaterialError> {
        validate_material_id(&self.id)?;
        validate_shader_ref(&self.shader)?;

        let mut block_names = BTreeSet::new();
        let mut block_bindings = BTreeSet::new();
        for block in &self.blocks {
            block.validate()?;
            if !block_names.insert(block.name.as_str()) {
                return Err(MaterialError::DuplicateBlockName(block.name.clone()));
            }
            if !block_bindings.insert((block.group, block.binding)) {
                return Err(MaterialError::DuplicateBlockBinding(
                    block.group,
                    block.binding,
                ));
            }
        }

        for (name, value) in &self.uniforms {
            if !is_valid_symbol_name(name) {
                return Err(MaterialError::InvalidUniformName(name.clone()));
            }
            value.validate(name)?;
        }

        for (slot, path) in &self.texture_slots {
            if !is_valid_symbol_name(slot) {
                return Err(MaterialError::InvalidTextureSlotName(slot.clone()));
            }
            if !is_valid_relative_asset_path(path) {
                return Err(MaterialError::InvalidTexturePath(
                    slot.clone(),
                    path.clone(),
                ));
            }
        }

        self.render_flags.validate()?;
        Ok(())
    }

    /// Deterministic content hash over the canonicalized material definition.
    ///
    /// Uses canonical JSON over sorted [`BTreeMap`] fields and sorted uniform blocks,
    /// so reordered but semantically identical assets hash identically.
    #[must_use]
    pub fn content_hash(&self) -> StateHash {
        let mut canonical = self.clone();
        canonical.canonicalize();
        let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
        let mut hasher = StateHasher::new();
        hasher.update_bytes(MATERIAL_HASH_DOMAIN);
        hasher.update_bytes(&bytes);
        hasher.finalize()
    }

    /// Parses and validates a single-material TOML document.
    pub fn parse_material_toml(source: &str) -> Result<Self, MaterialError> {
        parse_material_toml(source)
    }

    /// Serializes this material into deterministic canonical TOML.
    ///
    /// The asset is validated first so non-finite values and invalid identifiers are
    /// rejected rather than silently written.
    pub fn to_canonical_toml(&self) -> Result<String, MaterialError> {
        let mut canonical = self.clone();
        canonical.canonicalize();
        canonical.validate()?;
        toml::to_string_pretty(&canonical).map_err(|e| MaterialError::TomlSerialize(e.to_string()))
    }
}

/// Multi-material TOML document (`[[material]]` entries).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialFile {
    /// Materials declared in this file.
    #[serde(default)]
    pub material: Vec<MaterialAsset>,
}

impl MaterialFile {
    /// Canonicalizes every material and sorts them by `id`.
    pub fn canonicalize(&mut self) {
        for asset in &mut self.material {
            asset.canonicalize();
        }
        self.material.sort_by(|a, b| a.id.cmp(&b.id));
    }

    /// Validates each material and rejects duplicate material IDs.
    pub fn validate(&self) -> Result<(), MaterialError> {
        let mut ids = BTreeSet::new();
        for asset in &self.material {
            asset.validate()?;
            if !ids.insert(asset.id.as_str()) {
                return Err(MaterialError::DuplicateMaterialId(asset.id.clone()));
            }
        }
        Ok(())
    }

    /// Serializes the file into deterministic canonical TOML.
    pub fn to_canonical_toml(&self) -> Result<String, MaterialError> {
        let mut canonical = self.clone();
        canonical.canonicalize();
        canonical.validate()?;
        toml::to_string_pretty(&canonical).map_err(|e| MaterialError::TomlSerialize(e.to_string()))
    }
}

/// Validation / parsing error for material assets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum MaterialError {
    /// Material ID was empty.
    #[error("material id must not be empty")]
    EmptyMaterialId,
    /// Material ID contained disallowed characters or exceeded the length limit.
    #[error("invalid material id `{0}`")]
    InvalidMaterialId(String),
    /// Shader reference was empty.
    #[error("material shader must not be empty")]
    EmptyShaderRef,
    /// Shader reference was not a safe identifier or relative path.
    #[error("invalid shader reference `{0}`")]
    InvalidShaderRef(String),
    /// Uniform block name was not a valid symbol.
    #[error("invalid uniform block name `{0}`")]
    InvalidBlockName(String),
    /// Uniform name was not a valid symbol.
    #[error("invalid uniform name `{0}`")]
    InvalidUniformName(String),
    /// Texture slot name was not a valid symbol.
    #[error("invalid texture slot name `{0}`")]
    InvalidTextureSlotName(String),
    /// Texture slot path was not a safe relative path (slot name, rejected path).
    #[error("invalid texture path `{1}` for slot `{0}`")]
    InvalidTexturePath(String, String),
    /// Uniform value contained `NaN` or infinity (uniform name, value kind).
    #[error("uniform `{0}` ({1}) must be finite")]
    NonFiniteUniform(String, &'static str),
    /// Two uniform blocks shared the same name.
    #[error("duplicate uniform block name `{0}`")]
    DuplicateBlockName(String),
    /// Two uniform blocks shared the same `(group, binding)` pair.
    #[error("duplicate uniform block binding group={0} binding={1}")]
    DuplicateBlockBinding(u32, u32),
    /// Render flag value was non-finite or out of range (field, reason).
    #[error("invalid render flag `{0}`: {1}")]
    InvalidRenderFlag(&'static str, String),
    /// TOML deserialization failed.
    #[error("material TOML parse error: {0}")]
    TomlParse(String),
    /// TOML serialization failed.
    #[error("material TOML serialize error: {0}")]
    TomlSerialize(String),
    /// A multi-material file declared the same ID more than once.
    #[error("duplicate material id `{0}`")]
    DuplicateMaterialId(String),
}

/// Parses and validates a single-material TOML document.
pub fn parse_material_toml(source: &str) -> Result<MaterialAsset, MaterialError> {
    let mut asset: MaterialAsset =
        toml::from_str(source).map_err(|e| MaterialError::TomlParse(e.to_string()))?;
    asset.canonicalize();
    asset.validate()?;
    Ok(asset)
}

/// Parses and validates a multi-material TOML document (`[[material]]` entries).
pub fn parse_materials_toml(source: &str) -> Result<MaterialFile, MaterialError> {
    let mut file: MaterialFile =
        toml::from_str(source).map_err(|e| MaterialError::TomlParse(e.to_string()))?;
    file.canonicalize();
    file.validate()?;
    Ok(file)
}

fn is_valid_symbol_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_material_id(id: &str) -> Result<(), MaterialError> {
    let mut chars = id.chars();
    let valid = id.len() <= MAX_MATERIAL_ID_LEN
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if valid {
        Ok(())
    } else if id.is_empty() {
        Err(MaterialError::EmptyMaterialId)
    } else {
        Err(MaterialError::InvalidMaterialId(id.to_string()))
    }
}

fn validate_shader_ref(shader: &str) -> Result<(), MaterialError> {
    if shader.is_empty() {
        return Err(MaterialError::EmptyShaderRef);
    }
    if shader.len() > MAX_SHADER_REF_LEN || !is_valid_relative_asset_path(shader) {
        return Err(MaterialError::InvalidShaderRef(shader.to_string()));
    }
    Ok(())
}

fn is_valid_relative_asset_path(path: &str) -> bool {
    !path.is_empty()
        && is_safe_relative_path(path)
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}
