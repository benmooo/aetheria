use super::json::{canonicalize_json, diff_json_values, sort_json_keys};
use super::types::{Component, ComponentMeta, ComponentTypeId};
use crate::error::EcsError;
use crate::storage::SparseColumn;
use std::any::TypeId;
use std::collections::BTreeMap;

/// Registry mapping canonical component names and deterministic [`ComponentTypeId`]s
/// to reflection metadata, schemas, and type-erased serialization hooks.
///
/// `std::any::TypeId` is used solely as an internal in-memory dispatch map from Rust
/// generic calls (e.g., `world.get::<T>(id)`) to [`ComponentTypeId`] and is never
/// persisted, serialized, or hashed.
#[derive(Clone, Debug)]
pub struct SchemaRegistry {
    by_type_id: BTreeMap<ComponentTypeId, ComponentMeta>,
    by_name: BTreeMap<&'static str, ComponentTypeId>,
    by_rust_type: BTreeMap<TypeId, ComponentTypeId>,
    cached_schema_hash: [u8; 32],
}

impl Default for SchemaRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SchemaRegistry {
    /// Creates an empty [`SchemaRegistry`].
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Self {
            by_type_id: BTreeMap::new(),
            by_name: BTreeMap::new(),
            by_rust_type: BTreeMap::new(),
            cached_schema_hash: [0u8; 32],
        };
        registry.recompute_schema_hash();
        registry
    }

    /// Registers component type `T`, generating its JSON Schema 2020-12 and updating `schema_hash`.
    ///
    /// # Panics
    ///
    /// Panics immediately on a [`ComponentTypeId`] hash collision between distinct
    /// canonical names, or if the same canonical name is registered with a different Rust type.
    pub fn register<T: Component>(&mut self) -> ComponentTypeId {
        let type_id = T::type_id();
        let rust_type = TypeId::of::<T>();

        if let Some(&existing_id) = self.by_rust_type.get(&rust_type) {
            assert_eq!(
                existing_id,
                type_id,
                "Rust type `{}` already registered under ComponentTypeId {existing_id}, not {type_id}",
                std::any::type_name::<T>()
            );
            return existing_id;
        }

        let schema = schemars::schema_for!(T);
        let raw_schema = serde_json::to_value(&schema)
            .unwrap_or_else(|e| panic!("failed to serialize schema for `{}`: {e}", T::NAME));
        let json_schema = canonicalize_json(&raw_schema);
        let canonical_schema_json = serde_json::to_string(&json_schema)
            .unwrap_or_else(|e| panic!("failed to encode canonical schema for `{}`: {e}", T::NAME));

        let meta = ComponentMeta {
            type_id,
            canonical_name: T::NAME,
            json_schema,
            canonical_schema_json,
            make_column: || Box::new(SparseColumn::<T>::new()),
            serialize_json_to_postcard: |value| {
                let normalized = canonicalize_json(value);
                let mut typed: T = serde_json::from_value(normalized)
                    .map_err(|e| EcsError::Json(e.to_string()))?;
                typed.canonicalize();
                postcard::to_allocvec(&typed).map_err(|e| EcsError::Postcard(e.to_string()))
            },
            deserialize_postcard_to_json: |bytes| {
                let typed: T =
                    postcard::from_bytes(bytes).map_err(|e| EcsError::Postcard(e.to_string()))?;
                let raw =
                    serde_json::to_value(&typed).map_err(|e| EcsError::Json(e.to_string()))?;
                Ok(sort_json_keys(&raw))
            },
            diff_values: diff_json_values,
        };

        self.insert_meta_checked(meta, rust_type);
        type_id
    }

    /// Inserts a [`ComponentMeta`] entry, panicking immediately on any [`ComponentTypeId`]
    /// hash collision or duplicate canonical name.
    pub(crate) fn insert_meta_checked(&mut self, meta: ComponentMeta, rust_type: TypeId) {
        if let Some(existing) = self.by_type_id.get(&meta.type_id) {
            if existing.canonical_name != meta.canonical_name {
                panic!(
                    "ComponentTypeId collision ({}): `{}` collides with `{}`",
                    meta.type_id, meta.canonical_name, existing.canonical_name
                );
            }
            panic!(
                "component `{}` ({}) already registered with a different Rust type",
                meta.canonical_name, meta.type_id
            );
        }
        if let Some(&existing_id) = self.by_name.get(meta.canonical_name) {
            panic!(
                "component name `{}` already registered under ComponentTypeId {existing_id}",
                meta.canonical_name
            );
        }

        let id = meta.type_id;
        let name = meta.canonical_name;
        self.by_type_id.insert(id, meta);
        self.by_name.insert(name, id);
        self.by_rust_type.insert(rust_type, id);
        self.recompute_schema_hash();
    }

    fn recompute_schema_hash(&mut self) {
        // `by_type_id` is a `BTreeMap`, so iteration is strictly ascending by `ComponentTypeId.0`.
        let mut hasher = blake3::Hasher::new();
        for (type_id, meta) in &self.by_type_id {
            hasher.update(&type_id.0.to_le_bytes());
            let schema_bytes = meta.canonical_schema_json.as_bytes();
            let len = u32::try_from(schema_bytes.len()).unwrap_or(u32::MAX);
            hasher.update(&len.to_le_bytes());
            hasher.update(schema_bytes);
        }
        self.cached_schema_hash = *hasher.finalize().as_bytes();
    }

    /// Returns the deterministic `BLAKE3` schema hash over all registered components.
    #[must_use]
    pub const fn schema_hash(&self) -> [u8; 32] {
        self.cached_schema_hash
    }

    /// Returns the number of registered component types.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_type_id.len()
    }

    /// Returns `true` when no component types are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_type_id.is_empty()
    }

    /// Looks up component metadata by [`ComponentTypeId`].
    #[must_use]
    pub fn get_by_id(&self, id: ComponentTypeId) -> Option<&ComponentMeta> {
        self.by_type_id.get(&id)
    }

    /// Looks up component metadata by canonical name.
    #[must_use]
    pub fn get_by_name(&self, name: &str) -> Option<&ComponentMeta> {
        let id = self.by_name.get(name)?;
        self.by_type_id.get(id)
    }

    /// Looks up the [`ComponentTypeId`] for a registered Rust type `T`.
    #[must_use]
    pub fn type_id_of<T: Component>(&self) -> Option<ComponentTypeId> {
        self.by_rust_type.get(&TypeId::of::<T>()).copied()
    }

    /// Iterates over all registered components in ascending [`ComponentTypeId`] order.
    pub fn iter(&self) -> impl Iterator<Item = &ComponentMeta> {
        self.by_type_id.values()
    }
}
