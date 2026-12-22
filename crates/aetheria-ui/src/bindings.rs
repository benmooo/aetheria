//! Read-only data binding context mapping dotted paths (e.g., `"player.hp_bp"`) to values.

use aetheria_perception::SemanticDigest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Item payload rendered inside a `SlotGrid` cell.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiSlotItem {
    /// Item or icon identifier.
    pub item_id: String,
    /// Optional stack count badge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// Immutable read-only data store queried during UI layout solving.
///
/// Never holds mutable references to simulation state or ECS worlds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiDataContext {
    root: Value,
}

impl UiDataContext {
    /// Creates an empty data context.
    pub fn new() -> Self {
        Self {
            root: Value::Object(serde_json::Map::new()),
        }
    }

    /// Creates a context from any serialized JSON value (e.g., a UI signal bag).
    pub fn from_json(root: Value) -> Self {
        Self { root }
    }

    /// Creates a read-only context from a Tier-0 [`SemanticDigest`].
    pub fn from_semantic_digest(digest: &SemanticDigest) -> Self {
        let root = serde_json::to_value(digest).unwrap_or(Value::Null);
        Self { root }
    }

    /// Sets a top-level or nested dotted value in this local read-only snapshot before layout.
    pub fn set_path(&mut self, path: &str, value: Value) {
        if !self.root.is_object() {
            self.root = Value::Object(serde_json::Map::new());
        }
        let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            return;
        }
        let mut cursor = &mut self.root;
        for seg in &segments[..segments.len() - 1] {
            if !cursor.is_object() {
                *cursor = Value::Object(serde_json::Map::new());
            }
            if let Value::Object(map) = cursor {
                cursor = map
                    .entry((*seg).to_string())
                    .or_insert_with(|| Value::Object(serde_json::Map::new()));
            }
        }
        if let Value::Object(map) = cursor {
            map.insert(segments[segments.len() - 1].to_string(), value);
        }
    }

    /// Looks up a read-only dotted path (supporting numeric array indices).
    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut current = &self.root;
        for segment in path.split('.').filter(|s| !s.is_empty()) {
            match current {
                Value::Object(map) => current = map.get(segment)?,
                Value::Array(items) => {
                    let idx: usize = segment.parse().ok()?;
                    current = items.get(idx)?;
                }
                _ => return None,
            }
        }
        Some(current)
    }

    /// Resolves a binding path as a finite `i64` (integers directly, floats truncated toward zero).
    pub fn get_i64(&self, path: &str) -> Option<i64> {
        let value = self.get(path)?;
        match value {
            Value::Number(n) => n
                .as_i64()
                .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
                .or_else(|| {
                    n.as_f64()
                        .filter(|f| f.is_finite())
                        .map(|f| f.trunc() as i64)
                }),
            Value::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }

    /// Resolves a binding path as a boolean.
    pub fn get_bool(&self, path: &str) -> Option<bool> {
        let value = self.get(path)?;
        match value {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => n.as_i64().map(|v| v != 0),
            _ => None,
        }
    }

    /// Resolves a binding path as display text.
    pub fn get_text(&self, path: &str) -> Option<String> {
        let value = self.get(path)?;
        match value {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }

    /// Resolves a binding path into a list of optional slot items for `SlotGrid`.
    pub fn get_slot_items(&self, path: &str) -> Option<Vec<Option<UiSlotItem>>> {
        let items = self.get(path)?.as_array()?;
        let mut out = Vec::with_capacity(items.len());
        for entry in items {
            match entry {
                Value::Null => out.push(None),
                Value::String(id) => out.push(Some(UiSlotItem {
                    item_id: id.clone(),
                    count: None,
                })),
                Value::Object(map) => {
                    let item_id = map
                        .get("item_id")
                        .or_else(|| map.get("id"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    let count = map
                        .get("count")
                        .and_then(Value::as_u64)
                        .and_then(|c| u32::try_from(c).ok());
                    out.push(item_id.map(|id| UiSlotItem { item_id: id, count }));
                }
                _ => out.push(None),
            }
        }
        Some(out)
    }
}
