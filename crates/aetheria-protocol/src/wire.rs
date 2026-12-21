//! JSON-RPC 2.0 wire envelopes and token-budget pagination contract (`ADR-0004` §3, §6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ProtocolError;

/// Default page size for paginated queries.
pub const DEFAULT_PAGE_LIMIT: usize = 50;

/// Maximum permitted page size for paginated queries.
pub const MAX_PAGE_LIMIT: usize = 500;

/// JSON-RPC 2.0 request envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcRequest {
    /// Protocol version (always `"2.0"`).
    pub jsonrpc: String,
    /// Optional request identifier (number, string, or null).
    #[serde(default)]
    pub id: Value,
    /// Dotted method name (`"<namespace>.<command>"`).
    pub method: String,
    /// Typed parameter object (defaults to `{}`).
    #[serde(default = "empty_object")]
    pub params: Value,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

impl JsonRpcRequest {
    /// Constructs a JSON-RPC 2.0 request envelope.
    #[must_use]
    pub fn new(id: Value, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

/// JSON-RPC 2.0 error object carrying structured Aetheria recovery metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcError {
    /// Standard or server-defined numeric code (`-32603`, `-32010`, etc.).
    pub code: i32,
    /// Human-readable error message.
    pub message: String,
    /// Structured [`ProtocolError`] payload.
    pub data: ProtocolError,
}

impl From<ProtocolError> for JsonRpcError {
    fn from(err: ProtocolError) -> Self {
        Self {
            code: err.jsonrpc_code,
            message: err.message.clone(),
            data: err,
        }
    }
}

/// JSON-RPC 2.0 response envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcResponse {
    /// Protocol version (always `"2.0"`).
    pub jsonrpc: String,
    /// Echoed request identifier.
    pub id: Value,
    /// Success payload (mutually exclusive with `error`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Error payload (mutually exclusive with `result`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// Builds a success JSON-RPC 2.0 response.
    #[must_use]
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    /// Builds an error JSON-RPC 2.0 response from [`ProtocolError`].
    #[must_use]
    pub fn err(id: Value, err: ProtocolError) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result: None,
            error: Some(JsonRpcError::from(err)),
        }
    }
}

/// Streaming JSON-RPC 2.0 notification (`method = "aetheria/event"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcNotification {
    /// Protocol version (always `"2.0"`).
    pub jsonrpc: String,
    /// Notification method name (`"aetheria/event"`).
    pub method: String,
    /// Structured event payload.
    pub params: Value,
}

impl JsonRpcNotification {
    /// Constructs an `aetheria/event` notification.
    #[must_use]
    pub fn event(params: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            method: "aetheria/event".to_string(),
            params,
        }
    }
}

/// Token-budget pagination request parameters (`ADR-0004` §6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PageParams {
    /// Maximum items returned (`1..=500`, default `50`).
    #[serde(default = "default_page_limit")]
    pub limit: usize,
    /// Optional opaque decimal offset cursor returned by a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Optional soft token budget hint.
    #[serde(default)]
    pub max_tokens: Option<usize>,
}

const fn default_page_limit() -> usize {
    DEFAULT_PAGE_LIMIT
}

impl Default for PageParams {
    fn default() -> Self {
        Self {
            limit: DEFAULT_PAGE_LIMIT,
            cursor: None,
            max_tokens: None,
        }
    }
}

impl PageParams {
    /// Returns effective clamped limit (`1..=500`).
    #[must_use]
    pub fn effective_limit(&self) -> usize {
        let base = if self.limit == 0 {
            DEFAULT_PAGE_LIMIT
        } else {
            self.limit
        };
        base.min(MAX_PAGE_LIMIT)
    }

    /// Parses the opaque decimal offset cursor (defaults to `0`).
    pub fn start_offset(&self) -> Result<usize, ProtocolError> {
        match self.cursor.as_deref() {
            None | Some("") => Ok(0),
            Some(c) => c
                .parse::<usize>()
                .map_err(|_| ProtocolError::invalid_params(format!("Invalid page cursor `{c}`"))),
        }
    }
}

/// Paginated response envelope (`ADR-0004` §6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Page<T> {
    /// Deterministically sorted slice of items.
    pub items: Vec<T>,
    /// Total number of matching items across all pages.
    pub total_count: usize,
    /// Number of items in this page.
    pub returned_count: usize,
    /// `true` when additional items remain after this page.
    pub truncated: bool,
    /// Opaque cursor for requesting the next page when `truncated == true`.
    pub next_cursor: Option<String>,
}

/// Slices an already canonically sorted vector according to `params`.
pub fn paginate<T>(items: Vec<T>, params: &PageParams) -> Result<Page<T>, ProtocolError> {
    let total_count = items.len();
    let offset = params.start_offset()?;
    let limit = params.effective_limit();
    if offset >= total_count {
        return Ok(Page {
            items: Vec::new(),
            total_count,
            returned_count: 0,
            truncated: false,
            next_cursor: None,
        });
    }
    let end = (offset + limit).min(total_count);
    let page_items: Vec<T> = items.into_iter().skip(offset).take(end - offset).collect();
    let returned_count = page_items.len();
    let truncated = end < total_count;
    let next_cursor = truncated.then(|| end.to_string());
    Ok(Page {
        items: page_items,
        total_count,
        returned_count,
        truncated,
        next_cursor,
    })
}
