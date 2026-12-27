//! CLI and MCP integration tests for `ui.inspect` and interactive widget inspection.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aetheria")
}

const SCREEN_TOML: &str = r#"
[screen]
id = "login"
layer = "menu"
safe_margin_px = 12
blocks_gameplay_input = true

[[widget]]
id = "name_label"
kind = "label"
anchor = "top_left"
offset = [8, 8]
size = [120, 16]
text = "Name"
"#;

fn widgets_params() -> Value {
    json!({
        "widgets": [
            {
                "id": "name_input",
                "kind": "text_input",
                "text_input": { "text": "Ad", "max_length": 16 },
                "actions": [
                    { "action": "focus" },
                    { "action": "move_caret_end", "select": false },
                    { "action": "insert_text", "text": "a" }
                ]
            },
            {
                "id": "volume",
                "kind": "slider",
                "slider": { "min": 0.0, "max": 100.0, "value": 0.0, "step": 5.0 },
                "actions": [
                    { "action": "drag_to", "ratio": 0.25 },
                    { "action": "end_drag" }
                ]
            },
            {
                "id": "log_scroll",
                "kind": "scroll_view",
                "scroll_view": {
                    "viewport_w": 100,
                    "viewport_h": 50,
                    "content_w": 100,
                    "content_h": 200
                },
                "actions": [{ "action": "scroll_by", "dx": 0, "dy": 500 }]
            }
        ]
    })
}

#[test]
fn cli_ui_inspect_defaults_inline_widgets_and_disk_project() {
    // 1. Default no-arg inspection succeeds with the built-in screen.
    let default_out = Command::new(bin())
        .args(["--json", "ui", "inspect"])
        .output()
        .expect("run ui inspect");
    assert_eq!(default_out.status.code(), Some(0));
    let default_json: Value = serde_json::from_slice(&default_out.stdout).expect("json");
    assert_eq!(default_json["ok"], true);
    assert_eq!(default_json["screen_id"], "inspect_default");

    // 2. Inline screen + stateful widget actions via --params.
    let params = widgets_params().to_string();
    let inline_out = Command::new(bin())
        .args([
            "--json",
            "ui",
            "inspect",
            "--screen-toml",
            SCREEN_TOML,
            "--viewport-w",
            "640",
            "--viewport-h",
            "360",
            "--params",
            &params,
        ])
        .output()
        .expect("run ui inspect inline");
    assert_eq!(
        inline_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&inline_out.stderr)
    );
    let inline_json: Value = serde_json::from_slice(&inline_out.stdout).expect("json");
    assert_eq!(inline_json["ok"], true);
    assert_eq!(inline_json["screen_id"], "login");
    assert_eq!(inline_json["widget_bounds"].as_array().unwrap().len(), 1);
    assert_eq!(
        inline_json["widget_bounds"][0]["rect"],
        json!({ "x": 8, "y": 8, "w": 120, "h": 16 })
    );
    assert_eq!(
        inline_json["interactive_widgets"][0]["text_input"]["state"]["text"],
        "Ada"
    );
    assert_eq!(
        inline_json["interactive_widgets"][1]["slider"]["state"]["value"],
        25.0
    );
    assert_eq!(
        inline_json["interactive_widgets"][2]["scroll_view"]["state"]["offset_y"],
        150
    );

    // 3. Disk project injection: `--project` supplies `project_path` when screen-toml absent.
    let tmp = std::env::temp_dir().join(format!("aetheria-ui-inspect-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("ui")).unwrap();
    let mut file = std::fs::File::create(tmp.join("ui/hud.toml")).unwrap();
    file.write_all(SCREEN_TOML.as_bytes()).unwrap();
    let disk_out = Command::new(bin())
        .args([
            "--json",
            "--project",
            tmp.to_str().unwrap(),
            "ui",
            "inspect",
        ])
        .output()
        .expect("run ui inspect disk");
    assert_eq!(disk_out.status.code(), Some(0));
    let disk_json: Value = serde_json::from_slice(&disk_out.stdout).expect("json");
    assert_eq!(disk_json["ok"], true);
    assert_eq!(disk_json["screen_id"], "login");

    // 4. Path escape rejected cleanly.
    let escape_out = Command::new(bin())
        .args([
            "--json",
            "--project",
            tmp.to_str().unwrap(),
            "ui",
            "inspect",
            "--screen",
            "../escape.toml",
        ])
        .output()
        .expect("run ui inspect escape");
    assert_eq!(escape_out.status.code(), Some(5));
    let escape_json: Value = serde_json::from_slice(&escape_out.stdout).expect("json error");
    assert_eq!(escape_json["code"], "ERR_PATH_ESCAPE");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_tools_list_and_call_expose_aetheria_ui_inspect() {
    let mut child = Command::new(bin())
        .args(["--capabilities", "read", "mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    let mut stdin = child.stdin.take().expect("stdin");

    let mut arguments = widgets_params();
    arguments["screen_toml"] = Value::String(SCREEN_TOML.to_string());
    let messages = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "aetheria_ui_inspect", "arguments": arguments }
        }),
    ];
    for msg in &messages {
        let mut line = serde_json::to_string(msg).expect("encode");
        line.push('\n');
        stdin.write_all(line.as_bytes()).expect("write");
    }
    stdin.flush().expect("flush");
    drop(stdin);

    let output = child.wait_with_output().expect("wait mcp");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("json-rpc line"))
        .collect();
    assert_eq!(lines.len(), 2);

    let tools = lines[0]["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|t| t["name"] == "aetheria_ui_inspect"));
    let inspect_tool = tools
        .iter()
        .find(|t| t["name"] == "aetheria_ui_inspect")
        .expect("inspect tool");
    assert!(
        inspect_tool["inputSchema"]["properties"]
            .get("widgets")
            .is_some()
    );

    assert_eq!(lines[1]["result"]["isError"], false);
    let structured = &lines[1]["result"]["structuredContent"];
    assert_eq!(structured["ok"], true);
    assert_eq!(structured["screen_id"], "login");
    assert_eq!(
        structured["interactive_widgets"][0]["text_input"]["state"]["text"],
        "Ada"
    );
}
