//! Clean-`stdio` MCP server speaking JSON-RPC 2.0 newline-delimited frames
//! backed directly by [`aetheria_protocol::SessionManager`] and [`COMMAND_CATALOG`].

use std::io::{self, BufRead, Write};

use aetheria_protocol::{
    COMMAND_CATALOG, CapabilitySet, EMBEDDED_BLUEPRINT_URI, JsonRpcRequest, SessionManager,
    command_schemas,
};
use serde_json::{Value, json};

use crate::transport::StdoutFrameWriter;

/// Default MCP protocol version advertised during `initialize`.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// MCP resource URI exposing JSON Schema 2020-12 definitions for all commands.
pub const SCHEMAS_RESOURCE_URI: &str = "aetheria://schemas/commands";

/// Synchronous clean-`stdio` MCP server instance.
pub struct McpServer {
    sessions: SessionManager,
    caps: CapabilitySet,
    default_project: String,
}

impl McpServer {
    /// Creates a new [`McpServer`].
    #[must_use]
    pub fn new(sessions: SessionManager, caps: CapabilitySet, default_project: String) -> Self {
        Self {
            sessions,
            caps,
            default_project,
        }
    }

    /// Runs the blocking line-delimited JSON-RPC 2.0 loop until EOF on `reader`.
    pub fn serve_stdio<R: BufRead, W: Write>(&mut self, reader: R, writer: W) -> io::Result<()> {
        let mut frame_writer = StdoutFrameWriter::new(writer);
        tracing::info!(
            tools = COMMAND_CATALOG.len(),
            default_project = %self.default_project,
            "aetheria mcp stdio server ready"
        );
        for line_res in reader.lines() {
            let line = line_res?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(trimmed) {
                frame_writer.write_json_line(&response)?;
            }
        }
        Ok(())
    }

    /// Handles a single JSON-RPC 2.0 message line, returning `None` for notifications.
    pub fn handle_line(&mut self, raw_line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(raw_line) {
            Ok(v) => v,
            Err(err) => {
                return Some(jsonrpc_error(
                    Value::Null,
                    -32700,
                    format!("Parse error: {err}"),
                ));
            }
        };

        let method = match msg.get("method").and_then(Value::as_str) {
            Some(m) => m,
            None => {
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                return Some(jsonrpc_error(id, -32600, "Invalid Request: missing method"));
            }
        };

        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications carry no `id` and expect no response frame.
        if id.is_none() || method.starts_with("notifications/") {
            tracing::debug!(method = method, "received MCP notification");
            return None;
        }
        let req_id = id.unwrap_or(Value::Null);

        let response = match method {
            "initialize" => self.handle_initialize(req_id, &params),
            "ping" => jsonrpc_ok(req_id, json!({})),
            "tools/list" => self.handle_tools_list(req_id),
            "tools/call" => self.handle_tools_call(req_id, &params),
            "resources/list" => self.handle_resources_list(req_id),
            "resources/read" => self.handle_resources_read(req_id, &params),
            other => jsonrpc_error(req_id, -32601, format!("Method not found: `{other}`")),
        };
        Some(response)
    }

    fn handle_initialize(&self, id: Value, params: &Value) -> Value {
        let requested_version = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(MCP_PROTOCOL_VERSION);
        let negotiated = match requested_version {
            "2024-11-05" | "2025-03-26" | "2025-06-18" => requested_version,
            _ => MCP_PROTOCOL_VERSION,
        };
        jsonrpc_ok(
            id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "aetheria",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )
    }

    fn handle_tools_list(&self, id: Value) -> Value {
        let schemas = command_schemas();
        let tools: Vec<Value> = COMMAND_CATALOG
            .iter()
            .map(|meta| {
                let input_schema = schemas
                    .get(meta.name)
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object" }));
                json!({
                    "name": meta.mcp_tool_name,
                    "description": meta.summary,
                    "inputSchema": input_schema,
                })
            })
            .collect();
        jsonrpc_ok(id, json!({ "tools": tools }))
    }

    fn handle_tools_call(&mut self, id: Value, params: &Value) -> Value {
        let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "tools/call requires string `name`");
        };
        let Some(meta) = COMMAND_CATALOG
            .iter()
            .find(|c| c.mcp_tool_name == tool_name || c.name == tool_name)
        else {
            return jsonrpc_error(id, -32602, format!("Unknown MCP tool `{tool_name}`"));
        };

        let mut arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(obj) = arguments.as_object_mut() {
            let needs_project = ((meta.name == "world.load" || meta.name == "spec.validate")
                && !obj.contains_key("files"))
                || (meta.name == "audio.inspect"
                    && self.default_project != EMBEDDED_BLUEPRINT_URI
                    && !obj.contains_key("table_toml"))
                || ((meta.name == "ui.validate" || meta.name == "ui.inspect")
                    && self.default_project != EMBEDDED_BLUEPRINT_URI
                    && !obj.contains_key("screen_toml"))
                || (meta.name == "asset.ingest"
                    && self.default_project != EMBEDDED_BLUEPRINT_URI
                    && !obj.contains_key("inline_files"))
                || meta.name == "verify.feel"
                || meta.name == "verify.net_fuzz"
                || meta.name == "build.package"
                || meta.name == "profile.capture";
            if needs_project && !obj.contains_key("project_path") {
                obj.insert(
                    "project_path".to_string(),
                    Value::String(self.default_project.clone()),
                );
            }
        }

        let rpc_req = JsonRpcRequest::new(id.clone(), meta.name, arguments);
        let rpc_resp = self.sessions.dispatch(&rpc_req, &self.caps);
        if let Some(err) = rpc_resp.error {
            let text = serde_json::to_string(&err.data).unwrap_or_else(|_| err.message.clone());
            jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": true
                }),
            )
        } else {
            let result = rpc_resp.result.unwrap_or(Value::Null);
            let text = serde_json::to_string(&result).unwrap_or_else(|_| "null".to_string());
            jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": result,
                    "isError": false
                }),
            )
        }
    }

    fn handle_resources_list(&self, id: Value) -> Value {
        jsonrpc_ok(
            id,
            json!({
                "resources": [
                    {
                        "uri": SCHEMAS_RESOURCE_URI,
                        "name": "Aetheria Command Schemas",
                        "description": "JSON Schema 2020-12 definitions for all registered Aetheria commands.",
                        "mimeType": "application/json"
                    }
                ]
            }),
        )
    }

    fn handle_resources_read(&self, id: Value, params: &Value) -> Value {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "resources/read requires string `uri`");
        };
        if uri == SCHEMAS_RESOURCE_URI {
            let text =
                serde_json::to_string(&command_schemas()).unwrap_or_else(|_| "{}".to_string());
            jsonrpc_ok(
                id,
                json!({
                    "contents": [
                        {
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }
                    ]
                }),
            )
        } else {
            jsonrpc_error(id, -32002, format!("Resource not found: `{uri}`"))
        }
    }
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}
