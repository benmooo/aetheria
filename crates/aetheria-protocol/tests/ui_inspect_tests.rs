//! Integration tests for the stateful `ui.inspect` command.

use aetheria_protocol::{
    Capability, CapabilitySet, ErrorCode, JsonRpcRequest, SessionManager, command_schemas,
    lookup_command,
};
use serde_json::{Value, json};

const SCREEN_TOML: &str = r##"
[screen]
id = "settings"
layer = "menu"
safe_margin_px = 12
blocks_gameplay_input = true

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [10, 10]
size = [160, 16]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"

[[widget]]
id = "volume"
kind = "bar"
anchor = "top_left"
offset = [10, 40]
size = [100, 12]
"##;

#[test]
fn ui_inspect_catalog_and_schema_are_registered() {
    let meta = lookup_command("ui.inspect").expect("ui.inspect registered");
    assert_eq!(meta.namespace, "ui");
    assert_eq!(meta.mcp_tool_name, "aetheria_ui_inspect");
    assert_eq!(meta.required_capability, Capability::Read);
    assert!(!meta.mutates_world);

    let schemas = command_schemas();
    let schema = schemas.get("ui.inspect").expect("ui.inspect schema");
    assert!(schema["$schema"].as_str().unwrap_or("").contains("2020-12"));
    assert!(schema["properties"].get("widgets").is_some());
    assert!(schema["properties"].get("screen_toml").is_some());
}

#[test]
fn ui_inspect_layout_and_stateful_widget_transitions_are_deterministic() {
    let mut sessions = SessionManager::new();
    let caps = CapabilitySet::read_only();
    let params = json!({
        "screen_toml": SCREEN_TOML,
        "viewport_w": 640,
        "viewport_h": 360,
        "context_json": "{\"player\":{\"hp_bp\":7500,\"max_hp_bp\":10000}}",
        "widgets": [
            {
                "id": "chat_scroll",
                "kind": "scroll_view",
                "scroll_view": {
                    "viewport_w": 100,
                    "viewport_h": 80,
                    "content_w": 300,
                    "content_h": 200
                },
                "actions": [
                    { "action": "scroll_by", "dx": 400, "dy": -10 },
                    { "action": "scroll_to_visible", "x": 10, "y": 150, "width": 30, "height": 20 }
                ]
            },
            {
                "id": "name_input",
                "kind": "text_input",
                "text_input": { "text": "hi", "max_length": 8, "focused": true },
                "actions": [
                    { "action": "set_text", "text": "héllo" },
                    { "action": "move_caret_left", "select": false },
                    { "action": "move_caret_left", "select": true },
                    { "action": "insert_text", "text": "X" }
                ]
            },
            {
                "id": "volume",
                "kind": "slider",
                "slider": { "min": 0.0, "max": 100.0, "value": 0.0, "step": 10.0 },
                "actions": [
                    { "action": "drag_to", "ratio": 0.4 },
                    { "action": "step_by", "steps": 2 },
                    { "action": "decrement" },
                    { "action": "end_drag" }
                ]
            }
        ]
    });

    let resp = sessions.dispatch(
        &JsonRpcRequest::new(json!(1), "ui.inspect", params.clone()),
        &caps,
    );
    assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
    let res = resp.result.expect("result");
    assert_eq!(res["ok"], true);
    assert_eq!(res["screen_id"], "settings");
    assert_eq!(res["viewport"], json!({ "width": 640, "height": 360 }));
    assert_eq!(res["widget_bounds"].as_array().unwrap().len(), 2);
    assert_eq!(res["widget_bounds"][0]["id"], "hp_bar");
    assert_eq!(
        res["widget_bounds"][0]["rect"],
        json!({ "x": 10, "y": 10, "w": 160, "h": 16 })
    );
    assert!(res["draw_command_count"].as_u64().unwrap() >= 2);

    let widgets = res["interactive_widgets"].as_array().unwrap();
    assert_eq!(widgets.len(), 4);
    assert_eq!(widgets[0]["id"], "hp_bar");
    assert_eq!(widgets[0]["derived_from_layout"], true);
    assert_eq!(widgets[0]["slider"]["state"]["value"], 75.0);

    assert_eq!(widgets[1]["id"], "chat_scroll");
    assert_eq!(widgets[1]["scroll_view"]["state"]["offset_x"], 10);
    assert_eq!(widgets[1]["scroll_view"]["state"]["offset_y"], 90);
    assert_eq!(widgets[1]["scroll_view"]["max_offset_x"], 200);
    assert_eq!(widgets[1]["scroll_view"]["max_offset_y"], 120);
    assert!(widgets[1]["scroll_view"]["vertical_thumb"].is_object());
    assert_eq!(
        widgets[1]["scroll_view_events"].as_array().unwrap().len(),
        2
    );

    assert_eq!(widgets[2]["id"], "name_input");
    assert_eq!(widgets[2]["text_input"]["state"]["text"], "hélXo");
    assert_eq!(widgets[2]["text_input"]["state"]["caret"], 4);
    assert_eq!(widgets[2]["text_input"]["caret_byte_index"], 5);
    assert_eq!(widgets[2]["text_input"]["char_count"], 5);
    assert_eq!(widgets[2]["text_input"]["selection"], Value::Null);
    assert_eq!(widgets[2]["text_input_events"].as_array().unwrap().len(), 4);

    assert_eq!(widgets[3]["id"], "volume");
    assert_eq!(widgets[3]["slider"]["state"]["value"], 50.0);
    assert_eq!(widgets[3]["slider"]["state"]["dragging"], false);
    assert_eq!(widgets[3]["slider"]["ratio"], 0.5);
    assert_eq!(widgets[3]["slider"]["bounds"]["w"], 100);
    assert_eq!(widgets[3]["slider_events"].as_array().unwrap().len(), 5);

    // Repeating the same command yields byte-identical deterministic output.
    let resp2 = sessions.dispatch(&JsonRpcRequest::new(json!(2), "ui.inspect", params), &caps);
    assert_eq!(resp2.result.expect("second result"), res);
}

#[test]
fn ui_inspect_defaults_and_error_paths() {
    let mut sessions = SessionManager::new();
    let caps = CapabilitySet::read_only();

    // Default call uses the built-in minimal screen.
    let default_resp = sessions.dispatch(
        &JsonRpcRequest::new(json!(1), "ui.inspect", json!({})),
        &caps,
    );
    assert!(default_resp.error.is_none());
    let default_res = default_resp.result.unwrap();
    assert_eq!(default_res["ok"], true);
    assert_eq!(default_res["screen_id"], "inspect_default");
    assert_eq!(
        default_res["viewport"],
        json!({ "width": 640, "height": 360 })
    );
    assert_eq!(default_res["widget_bounds"].as_array().unwrap().len(), 0);
    assert_eq!(default_res["draw_command_count"], 0);

    // Malformed screen TOML returns an error diagnostic with ok=false.
    let parse_resp = sessions.dispatch(
        &JsonRpcRequest::new(json!(2), "ui.inspect", json!({ "screen_toml": "[screen" })),
        &caps,
    );
    assert!(parse_resp.error.is_none());
    let parse_res = parse_resp.result.unwrap();
    assert_eq!(parse_res["ok"], false);
    assert_eq!(parse_res["diagnostics"][0]["code"], "toml_parse");

    // Action mismatched to widget kind is rejected as invalid params.
    for bad in [
        json!({
            "widgets": [{
                "id": "s",
                "kind": "scroll_view",
                "actions": [{ "action": "insert_text", "text": "x" }]
            }]
        }),
        json!({
            "widgets": [
                { "id": "dup", "kind": "slider" },
                { "id": "dup", "kind": "text_input" }
            ]
        }),
        json!({ "context_json": "{not json" }),
        json!({ "screen_path": "ui/hud.toml" }),
    ] {
        let resp = sessions.dispatch(&JsonRpcRequest::new(json!(3), "ui.inspect", bad), &caps);
        let err = resp.error.expect("expected protocol error");
        assert!(
            err.data.code == ErrorCode::ErrInvalidParams
                || err.data.code == ErrorCode::ErrPathEscape,
            "unexpected code: {:?}",
            err.data.code
        );
    }
}
