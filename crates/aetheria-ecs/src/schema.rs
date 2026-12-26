//! Deterministic `ComponentTypeId`, `SchemaRegistry`, canonical JSON, and JSON Schema validation.

mod json;
mod registry;
mod types;
mod validate;

pub use json::{canonicalize_json, diff_json_values, sort_json_keys};
pub use registry::SchemaRegistry;
pub use types::{COMPONENT_TYPE_ID_DOMAIN, Component, ComponentMeta, ComponentTypeId, FieldDiff};
pub use validate::merge_and_validate_patch;
