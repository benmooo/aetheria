//! Integration tests for `aetheria` CLI, clean-`stdio` MCP server, and `aetheriad` Unix daemon.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aetheria_cli::daemon::{DaemonConfig, run_daemon, run_daemon_with_addrs};
use aetheria_protocol::{CapabilitySet, SessionManager};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UnixStream};
use tokio::sync::{Notify, oneshot, watch};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aetheria")
}

#[test]
fn cli_spec_schema_emits_valid_json_schema_2020_12() {
    let output = Command::new(bin())
        .args(["--json", "spec", "schema"])
        .output()
        .expect("run aetheria spec schema");
    assert_eq!(output.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&output.stdout).expect("valid JSON on stdout");
    let schemas = body
        .get("command_schemas")
        .and_then(Value::as_object)
        .expect("command_schemas object");
    assert_eq!(schemas.len(), 55);
    let comp_schemas = body
        .get("component_schemas")
        .and_then(Value::as_object)
        .expect("component_schemas object");
    assert_eq!(comp_schemas.len(), 16);
    for (name, schema) in schemas {
        assert_eq!(
            schema.get("$schema").and_then(Value::as_str),
            Some("https://json-schema.org/draft/2020-12/schema"),
            "command {name} must emit JSON Schema 2020-12"
        );
    }
}

#[test]
fn cli_call_world_load_embedded_works_and_capability_denial_exits_5() {
    let ok = Command::new(bin())
        .args([
            "--json",
            "call",
            "world.load",
            "--params",
            r#"{"project_path":"embedded://blueprint"}"#,
        ])
        .output()
        .expect("run world.load");
    assert_eq!(ok.status.code(), Some(0));
    let loaded: Value = serde_json::from_slice(&ok.stdout).expect("valid JSON result");
    assert!(loaded.get("world_id").and_then(Value::as_str).is_some());
    assert_eq!(loaded.get("tick").and_then(Value::as_u64), Some(0));

    let denied = Command::new(bin())
        .args([
            "--json",
            "--capabilities",
            "read",
            "call",
            "world.load",
            "--params",
            r#"{"project_path":"embedded://blueprint"}"#,
        ])
        .output()
        .expect("run denied world.load");
    assert_eq!(denied.status.code(), Some(5));
    let err: Value = serde_json::from_slice(&denied.stdout).expect("structured error JSON");
    assert_eq!(
        err.get("code").and_then(Value::as_str),
        Some("ERR_CAPABILITY_DENIED")
    );
}

#[test]
fn mcp_stdio_child_process_framing_is_clean_and_executes_tools() {
    let mut child = Command::new(bin())
        .args(["mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn aetheria mcp --stdio");

    let mut stdin = child.stdin.take().expect("stdin");
    let messages = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test", "version": "0.1" } }
        }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "aetheria_world_load", "arguments": { "project_path": "embedded://blueprint" } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "aetheria_world_step", "arguments": { "world_id": "w_0001", "ticks": 3 } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": { "name": "aetheria_perceive_digest", "arguments": { "world_id": "w_0001" } }
        }),
        json!({ "jsonrpc": "2.0", "id": 7, "method": "resources/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "resources/read",
            "params": { "uri": "aetheria://schemas/commands" }
        }),
    ];

    for msg in &messages {
        let mut line = serde_json::to_string(msg).expect("encode");
        line.push('\n');
        stdin.write_all(line.as_bytes()).expect("write stdin");
    }
    stdin.flush().expect("flush");
    drop(stdin);

    let output = child.wait_with_output().expect("wait mcp");
    assert_eq!(output.status.code(), Some(0));

    let stdout_text = String::from_utf8(output.stdout).expect("utf8 stdout");
    let lines: Vec<&str> = stdout_text.lines().collect();
    // 8 requests expecting responses (notifications/initialized yields none).
    assert_eq!(lines.len(), 8, "stdout lines: {stdout_text}");

    let parsed: Vec<Value> = lines
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).expect("every stdout line must be valid JSON-RPC")
        })
        .collect();

    assert_eq!(parsed[0]["result"]["serverInfo"]["name"], "aetheria");
    assert_eq!(parsed[1]["result"], json!({}));

    let tools = parsed[2]["result"]["tools"]
        .as_array()
        .expect("tools array");
    assert_eq!(tools.len(), 55);
    for tool in tools {
        assert!(tool["name"].as_str().is_some());
        assert!(tool["inputSchema"].is_object());
    }

    assert_eq!(parsed[3]["result"]["isError"], false);
    assert_eq!(
        parsed[3]["result"]["structuredContent"]["world_id"],
        "w_0001"
    );
    assert_eq!(parsed[4]["result"]["isError"], false);
    assert_eq!(parsed[4]["result"]["structuredContent"]["tick"], 3);
    assert_eq!(parsed[5]["result"]["isError"], false);
    assert!(parsed[5]["result"]["structuredContent"]["digest"].is_object());
    assert_eq!(
        parsed[6]["result"]["resources"][0]["uri"],
        "aetheria://schemas/commands"
    );
    let schema_text = parsed[7]["result"]["contents"][0]["text"]
        .as_str()
        .expect("resource text");
    let schema_obj: Value = serde_json::from_str(schema_text).expect("valid schema JSON");
    assert_eq!(schema_obj.as_object().expect("map").len(), 55);
}

#[tokio::test]
async fn daemon_unix_socket_round_trip_permissions_and_cleanup() {
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_dir =
        std::env::temp_dir().join(format!("aetheria-daemon-test-{}-{seq}", std::process::id()));
    let sock_path = tmp_dir.join("run.sock");

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let ready = Arc::new(Notify::new());
    let ready_wait = Arc::clone(&ready);
    let sock_clone = sock_path.clone();

    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build current_thread runtime");
        rt.block_on(run_daemon(
            DaemonConfig {
                socket_path: Some(sock_clone),
                http_addr: None,
                allow_remote: false,
                idle_ttl_secs: 60,
                caps: CapabilitySet::all(),
            },
            SessionManager::new(),
            shutdown_rx,
            Some(ready),
        ))
    });

    ready_wait.notified().await;
    assert!(sock_path.exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&sock_path)
            .expect("stat socket")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "daemon socket must be 0600, got {mode:o}");
    }

    let stream = UnixStream::connect(&sock_path).await.expect("connect");
    let (r, mut w) = stream.into_split();
    let mut reader = BufReader::new(r);

    // 1. world.load
    let req1 = r#"{"jsonrpc":"2.0","id":1,"method":"world.load","params":{"project_path":"embedded://blueprint"}}"#;
    w.write_all(format!("{req1}\n").as_bytes())
        .await
        .expect("write load");
    w.flush().await.expect("flush load");

    let mut line = String::new();
    reader.read_line(&mut line).await.expect("read load resp");
    let resp1: Value = serde_json::from_str(&line).expect("parse load resp");
    let world_id = resp1["result"]["world_id"]
        .as_str()
        .expect("world_id")
        .to_string();

    // 2. world.step
    let req2 = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "world.step",
        "params": { "world_id": world_id, "ticks": 5 }
    });
    w.write_all(format!("{req2}\n").as_bytes())
        .await
        .expect("write step");
    w.flush().await.expect("flush step");

    line.clear();
    reader.read_line(&mut line).await.expect("read step resp");
    let resp2: Value = serde_json::from_str(&line).expect("parse step resp");
    assert_eq!(resp2["result"]["tick"], 5);
    assert!(resp2["result"]["hash"].as_str().is_some());

    drop(w);
    drop(reader);

    // Trigger graceful shutdown and verify socket unlink.
    let _ = shutdown_tx.send(true);
    let server_res = server.join().expect("join server");
    assert!(server_res.is_ok());
    assert!(
        !sock_path.exists(),
        "socket file must be unlinked on shutdown"
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

async fn send_raw_http(addr: std::net::SocketAddr, request: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect tcp");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write http");
    stream.flush().await.expect("flush http");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read http resp");
    let text = String::from_utf8(buf).expect("utf8 http resp");
    let (headers, body) = text
        .split_once("\r\n\r\n")
        .expect("http header/body separator");
    (headers.to_string(), body.to_string())
}

async fn post_rpc(addr: std::net::SocketAddr, payload: &Value) -> Value {
    let body = serde_json::to_string(payload).expect("encode rpc");
    let req = format!(
        "POST /rpc HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         Origin: http://localhost:5173\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    let (headers, resp_body) = send_raw_http(addr, &req).await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "headers: {headers}");
    assert!(
        headers.contains("Access-Control-Allow-Origin: http://localhost:5173"),
        "missing CORS origin header: {headers}"
    );
    serde_json::from_str(&resp_body).expect("valid JSON-RPC body")
}

#[tokio::test]
async fn daemon_http_rpc_health_cors_and_non_loopback_refusal() {
    // Non-loopback bind without allow_remote must fail with PermissionDenied.
    let (_tx_refuse, rx_refuse) = watch::channel(false);
    let refuse_err = run_daemon(
        DaemonConfig {
            socket_path: None,
            http_addr: Some("0.0.0.0:0".parse().expect("parse")),
            allow_remote: false,
            idle_ttl_secs: 10,
            caps: CapabilitySet::all(),
        },
        SessionManager::new(),
        rx_refuse,
        None,
    )
    .await
    .expect_err("non-loopback bind must be refused");
    assert_eq!(refuse_err.kind(), std::io::ErrorKind::PermissionDenied);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (bound_tx, bound_rx) = oneshot::channel();

    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build rt");
        rt.block_on(run_daemon_with_addrs(
            DaemonConfig {
                socket_path: None,
                http_addr: Some("127.0.0.1:0".parse().expect("parse")),
                allow_remote: false,
                idle_ttl_secs: 60,
                caps: CapabilitySet::all(),
            },
            SessionManager::new(),
            shutdown_rx,
            None,
            Some(bound_tx),
        ))
    });

    let bound = bound_rx.await.expect("receive bound addr");
    let addr = bound.http_addr.expect("http addr bound");

    // 1. OPTIONS /rpc CORS preflight
    let (opt_headers, _) = send_raw_http(
        addr,
        "OPTIONS /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1:5173\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        opt_headers.starts_with("HTTP/1.1 204"),
        "headers: {opt_headers}"
    );
    assert!(opt_headers.contains("Access-Control-Allow-Origin: http://127.0.0.1:5173"));
    assert!(opt_headers.contains("Access-Control-Allow-Methods: POST, GET, OPTIONS"));
    assert!(opt_headers.contains("Access-Control-Allow-Headers: Content-Type"));

    // 2. GET /health before load
    let (h_headers, h_body) = send_raw_http(
        addr,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(h_headers.starts_with("HTTP/1.1 200 OK"));
    let health: Value = serde_json::from_str(&h_body).expect("health json");
    assert_eq!(health, json!({ "ok": true, "sessions": 0 }));

    // 3. POST /rpc: world.load -> world.step -> perceive.frame (base64 + layer_mask) -> perceive.digest -> world.rewind
    let load = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "world.load",
            "params": { "project_path": "embedded://blueprint", "level_id": "floor_01_hub" }
        }),
    )
    .await;
    let world_id = load["result"]["world_id"]
        .as_str()
        .expect("world_id")
        .to_string();

    let (_, h_body2) = send_raw_http(
        addr,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    let health2: Value = serde_json::from_str(&h_body2).expect("health json");
    assert_eq!(health2, json!({ "ok": true, "sessions": 1 }));

    let step = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "world.step",
            "params": { "world_id": world_id, "ticks": 4 }
        }),
    )
    .await;
    assert_eq!(step["result"]["tick"], 4);

    let frame = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "perceive.frame",
            "params": {
                "world_id": world_id,
                "width": 160,
                "height": 120,
                "layer_mask": 3,
                "include_png_base64": true
            }
        }),
    )
    .await;
    let b64 = frame["result"]["png_base64"].as_str().expect("png_base64");
    assert!(
        b64.starts_with("iVBORw0KGgo"),
        "expected PNG base64 prefix, got {b64}"
    );

    let digest = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "perceive.digest",
            "params": { "world_id": world_id }
        }),
    )
    .await;
    assert!(digest["result"]["digest"].is_object());

    let rewind = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "world.rewind",
            "params": { "world_id": world_id, "target_tick": 0 }
        }),
    )
    .await;
    assert_eq!(rewind["result"]["tick"], 0);
    assert_eq!(rewind["result"]["hash"], load["result"]["hash"]);

    let _ = shutdown_tx.send(true);
    let server_res = server.join().expect("join http server");
    assert!(server_res.is_ok());
}

#[test]
fn cli_slice_export_writes_playable_bundle() {
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let out_dir =
        std::env::temp_dir().join(format!("aetheria-slice-test-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);

    let output = Command::new(bin())
        .args([
            "--json",
            "slice",
            "export",
            "--output",
            out_dir.to_str().expect("utf8 path"),
            "--level",
            "floor_01_hub",
            "--seed",
            "42",
        ])
        .output()
        .expect("run aetheria slice export");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let html = std::fs::read_to_string(out_dir.join("index.html")).expect("read index.html");
    assert!(html.contains("<canvas"));
    assert!(html.contains("./aetheria_wasm.wasm"));
    assert!(html.contains("floor_01_hub"));

    let manifest_raw =
        std::fs::read_to_string(out_dir.join("manifest.json")).expect("read manifest.json");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("valid manifest json");
    assert_eq!(manifest["level_id"], "floor_01_hub");
    assert_eq!(manifest["seed"], 42);
    assert_eq!(manifest["target"], "wasm32-unknown-unknown");
    assert!(manifest["files"].is_array());

    let replay_raw =
        std::fs::read_to_string(out_dir.join("replay.json")).expect("read replay.json");
    let replay: Value = serde_json::from_str(&replay_raw).expect("valid replay json");
    assert_eq!(replay["level_id"], "floor_01_hub");
    assert_eq!(replay["seed"], 42);

    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn cli_studio_audit_worktree_subcommand() {
    let ok = Command::new(bin())
        .args([
            "--json",
            "studio",
            "audit-worktree",
            "--role",
            "level_design",
            "--files",
            "levels/floor_01_hub.toml,prefabs/actors.toml",
        ])
        .output()
        .expect("run studio audit-worktree");
    assert_eq!(ok.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&ok.stdout).expect("valid JSON");
    assert_eq!(body["report"]["passed"], true);
}

#[test]
fn cli_audio_inspect_and_ui_validate_subcommands_and_path_escape() {
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let base =
        std::env::temp_dir().join(format!("aetheria-h4-cli-test-{}-{seq}", std::process::id()));
    let proj = base.join("proj");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(proj.join("tables")).unwrap();
    std::fs::create_dir_all(proj.join("ui")).unwrap();
    std::fs::create_dir_all(proj.join("i18n")).unwrap();

    let audio_toml = r#"
[buses]
master_gain = 1.0
bgm_gain = 0.7
sfx_gain = 0.9
ui_gain = 0.8

[cue.sfx_hit]
asset = "audio_hit"
bus = "sfx"
gain = 0.8
"#;
    let ui_toml = r#"
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 12
blocks_gameplay_input = false

[[widget]]
id = "hp"
kind = "label"
anchor = "top_left"
offset = [12, 12]
size = [64, 16]
text_key = "hud.hp"
"#;
    let en_toml = "[hud]\nhp = \"HP\"\n";
    std::fs::write(proj.join("tables/audio.toml"), audio_toml).unwrap();
    std::fs::write(proj.join("ui/hud.toml"), ui_toml).unwrap();
    std::fs::write(proj.join("i18n/en.toml"), en_toml).unwrap();

    // 1. aetheria audio inspect --dry-run
    let audio_out = Command::new(bin())
        .args([
            "--json",
            "--project",
            proj.to_str().unwrap(),
            "audio",
            "inspect",
            "--dry-run",
        ])
        .output()
        .expect("run aetheria audio inspect");
    assert_eq!(audio_out.status.code(), Some(0));
    let audio_json: Value = serde_json::from_slice(&audio_out.stdout).expect("valid JSON");
    assert_eq!(audio_json["ok"], true);
    assert_eq!(audio_json["dry_run_events"].as_array().unwrap().len(), 1);

    // 2. aetheria ui validate
    let ui_out = Command::new(bin())
        .args([
            "--json",
            "--project",
            proj.to_str().unwrap(),
            "ui",
            "validate",
            "--viewport-w",
            "640",
            "--viewport-h",
            "360",
        ])
        .output()
        .expect("run aetheria ui validate");
    assert_eq!(ui_out.status.code(), Some(0));
    let ui_json: Value = serde_json::from_slice(&ui_out.stdout).expect("valid JSON");
    assert_eq!(ui_json["ok"], true);
    assert_eq!(ui_json["screens"].as_array().unwrap().len(), 1);
    assert_eq!(ui_json["center_occlusion_pct"], 0.0);

    // 3. Path traversal rejection returns exit code 5 and ERR_PATH_ESCAPE.
    let esc_audio = Command::new(bin())
        .args([
            "--json",
            "--project",
            proj.to_str().unwrap(),
            "audio",
            "inspect",
            "--table",
            "../outside.toml",
        ])
        .output()
        .expect("run escaped audio inspect");
    assert_eq!(esc_audio.status.code(), Some(5));
    let esc_json: Value = serde_json::from_slice(&esc_audio.stdout).expect("error JSON");
    assert_eq!(esc_json["code"], "ERR_PATH_ESCAPE");

    let esc_ui = Command::new(bin())
        .args([
            "--json",
            "--project",
            proj.to_str().unwrap(),
            "ui",
            "validate",
            "--screen",
            "../outside.toml",
        ])
        .output()
        .expect("run escaped ui validate");
    assert_eq!(esc_ui.status.code(), Some(5));
    let esc_ui_json: Value = serde_json::from_slice(&esc_ui.stdout).expect("error JSON");
    assert_eq!(esc_ui_json["code"], "ERR_PATH_ESCAPE");

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn mcp_and_daemon_expose_audio_inspect_and_ui_validate() {
    let audio_toml = r#"
[buses]
master_gain = 1.0
bgm_gain = 0.7
sfx_gain = 0.9
ui_gain = 0.8

[cue.sfx_jump]
asset = "audio_jump"
bus = "sfx"
gain = 0.75
"#;
    let ui_toml = r#"
[screen]
id = "title"
layer = "menu"
safe_margin_px = 12
blocks_gameplay_input = true

[[widget]]
id = "play_btn"
kind = "button"
anchor = "center"
offset = [0, 0]
size = [120, 32]
text = "PLAY"
"#;

    // 1. Clean-stdio MCP round-trip for both tools.
    let mut child = Command::new(bin())
        .args(["--capabilities", "read", "mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    let mut stdin = child.stdin.take().unwrap();
    for msg in [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "aetheria_audio_inspect",
                "arguments": { "table_toml": audio_toml, "dry_run": true }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "aetheria_ui_validate",
                "arguments": { "screen_toml": ui_toml, "viewport_w": 640, "viewport_h": 360 }
            }
        }),
    ] {
        let mut line = serde_json::to_string(&msg).unwrap();
        line.push('\n');
        stdin.write_all(line.as_bytes()).unwrap();
    }
    stdin.flush().unwrap();
    drop(stdin);

    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("clean JSON-RPC frame on stdout"))
        .collect();
    assert_eq!(lines.len(), 3);

    let tools = lines[0]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "aetheria_audio_inspect"));
    assert!(tools.iter().any(|t| t["name"] == "aetheria_ui_validate"));

    assert_eq!(lines[1]["result"]["isError"], false);
    assert_eq!(lines[1]["result"]["structuredContent"]["ok"], true);
    assert_eq!(
        lines[1]["result"]["structuredContent"]["dry_run_events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    assert_eq!(lines[2]["result"]["isError"], false);
    assert_eq!(lines[2]["result"]["structuredContent"]["ok"], true);
    assert!(
        lines[2]["result"]["structuredContent"]["center_occlusion_pct"]
            .as_f64()
            .unwrap()
            > 0.0
    );

    // 2. JSON-RPC daemon HTTP `/rpc` round-trip.
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (bound_tx, bound_rx) = oneshot::channel();
    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(run_daemon_with_addrs(
            DaemonConfig {
                socket_path: None,
                http_addr: Some("127.0.0.1:0".parse().unwrap()),
                allow_remote: false,
                idle_ttl_secs: 60,
                caps: CapabilitySet::read_only(),
            },
            SessionManager::new(),
            shutdown_rx,
            None,
            Some(bound_tx),
        ))
    });
    let addr = bound_rx.await.unwrap().http_addr.unwrap();

    let audio_rpc = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "audio.inspect",
            "params": { "table_toml": audio_toml, "dry_run": true }
        }),
    )
    .await;
    assert_eq!(audio_rpc["result"]["ok"], true);

    let ui_rpc = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "ui.validate",
            "params": { "screen_toml": ui_toml, "viewport_w": 640, "viewport_h": 360 }
        }),
    )
    .await;
    assert_eq!(ui_rpc["result"]["ok"], true);

    let _ = shutdown_tx.send(true);
    assert!(server.join().unwrap().is_ok());
}

#[test]
fn cli_h6_and_h7_subcommands_end_to_end() {
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("aetheria-h6h7-cli-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. aetheria bench agent --list
    let bench_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/agent_tasks");
    let bench_out = Command::new(bin())
        .args([
            "--json",
            "bench",
            "agent",
            "--list",
            "--suite-dir",
            bench_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run bench agent --list");
    assert_eq!(
        bench_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&bench_out.stderr)
    );
    let bench_json: Value = serde_json::from_slice(&bench_out.stdout).expect("bench json");
    assert_eq!(bench_json["total_tasks"], 12);

    // 2. aetheria verify feel
    let feel_out = Command::new(bin())
        .args([
            "--json",
            "verify",
            "feel",
            "--seed",
            "42",
            "--seeds",
            "1",
            "--max-ticks",
            "90",
        ])
        .output()
        .expect("run verify feel");
    assert_eq!(feel_out.status.code(), Some(0));
    let feel_json: Value = serde_json::from_slice(&feel_out.stdout).expect("feel json");
    assert!(feel_json.get("input_to_cue_latency_ticks").is_some());
    assert!(feel_json.get("contrast_score_wcag").is_some());

    // 3. aetheria verify net_fuzz --profile lan_clean --ticks 60
    let fuzz_out = Command::new(bin())
        .args([
            "--json",
            "verify",
            "net_fuzz",
            "--profile",
            "lan_clean",
            "--ticks",
            "60",
            "--players",
            "2",
        ])
        .output()
        .expect("run verify net_fuzz");
    assert_eq!(fuzz_out.status.code(), Some(0));
    let fuzz_json: Value = serde_json::from_slice(&fuzz_out.stdout).expect("fuzz json");
    assert_eq!(fuzz_json["passed"], true);
    assert!(fuzz_json["peer_ticks"].as_u64().unwrap() >= 100);

    // 4. aetheria net session start
    let net_out = Command::new(bin())
        .args([
            "--json",
            "net",
            "session",
            "start",
            "--players",
            "2",
            "--profile",
            "lan_clean",
        ])
        .output()
        .expect("run net session start");
    assert_eq!(net_out.status.code(), Some(0));
    let net_json: Value = serde_json::from_slice(&net_out.stdout).expect("net json");
    assert_eq!(net_json["status"], "active");
    assert_eq!(net_json["num_players"], 2);

    // 5. aetheria build --project embedded://blueprint --target web --profile release --out ...
    let dist_dir = tmp.join("dist_web");
    let build_out = Command::new(bin())
        .args([
            "--json",
            "--project",
            "embedded://blueprint",
            "build",
            "--target",
            "web",
            "--profile",
            "release",
            "--out",
            dist_dir.to_str().unwrap(),
        ])
        .output()
        .expect("run build");
    assert_eq!(
        build_out.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );
    let build_json: Value = serde_json::from_slice(&build_out.stdout).expect("build json");
    assert_eq!(build_json["target"], "web");
    assert_eq!(build_json["size_budget_passed"], true);
    assert!(dist_dir.join("release_manifest.json").is_file());

    // 6. aetheria profile --ticks 15 --render-frames 2 --out ...
    let trace_file = tmp.join("out.trace.json");
    let prof_out = Command::new(bin())
        .args([
            "--json",
            "profile",
            "--ticks",
            "15",
            "--render-frames",
            "2",
            "--out",
            trace_file.to_str().unwrap(),
        ])
        .output()
        .expect("run profile");
    assert_eq!(prof_out.status.code(), Some(0));
    let prof_json: Value = serde_json::from_slice(&prof_out.stdout).expect("profile json");
    assert_eq!(prof_json["determinism_verified"], true);
    assert!(trace_file.is_file());

    // 7. MCP tools/list exposes all 7 new H6/H7 tools.
    let mut child = Command::new(bin())
        .args(["mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    let mut stdin = child.stdin.take().unwrap();
    let req = format!(
        "{}\n",
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
    );
    stdin.write_all(req.as_bytes()).unwrap();
    stdin.flush().unwrap();
    drop(stdin);
    let mcp_out = child.wait_with_output().unwrap();
    assert_eq!(mcp_out.status.code(), Some(0));
    let line = String::from_utf8(mcp_out.stdout).unwrap();
    let resp: Value = serde_json::from_str(line.trim()).unwrap();
    let tools = resp["result"]["tools"].as_array().unwrap();
    for expected_tool in [
        "aetheria_asset_ingest",
        "aetheria_bench_agent",
        "aetheria_verify_feel",
        "aetheria_net_session",
        "aetheria_verify_net_fuzz",
        "aetheria_build_package",
        "aetheria_profile_capture",
    ] {
        assert!(
            tools.iter().any(|t| t["name"] == expected_tool),
            "missing MCP tool {expected_tool}"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_exposes_world_trace_and_world_batch_end_to_end() {
    let mut child = Command::new(bin())
        .args(["mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn aetheria mcp --stdio");

    let mut stdin = child.stdin.take().expect("stdin");
    let messages = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "aetheria_world_load",
                "arguments": { "project_path": "embedded://blueprint", "level_id": "floor_01_hub" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "aetheria_world_batch",
                "arguments": {
                    "world_id": "w_0001",
                    "commands": [
                        { "method": "world.step", "params": { "ticks": 2 } },
                        { "method": "world.trace", "params": {} }
                    ]
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "aetheria_world_trace",
                "arguments": { "world_id": "w_0001" }
            }
        }),
    ];

    for msg in &messages {
        let mut line = serde_json::to_string(msg).expect("encode");
        line.push('\n');
        stdin.write_all(line.as_bytes()).expect("write stdin");
    }
    stdin.flush().expect("flush");
    drop(stdin);

    let output = child.wait_with_output().expect("wait mcp");
    assert_eq!(output.status.code(), Some(0));

    let stdout_text = String::from_utf8(output.stdout).expect("utf8 stdout");
    let parsed: Vec<Value> = stdout_text
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("valid JSON-RPC"))
        .collect();
    assert_eq!(parsed.len(), 4);

    let tools = parsed[0]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "aetheria_world_trace"));
    assert!(tools.iter().any(|t| t["name"] == "aetheria_world_batch"));

    assert_eq!(parsed[1]["result"]["isError"], false);
    assert_eq!(parsed[2]["result"]["isError"], false);
    let batch_sc = &parsed[2]["result"]["structuredContent"];
    assert_eq!(batch_sc["ok"], true);
    assert_eq!(batch_sc["committed"], true);
    assert_eq!(batch_sc["executed_count"], 2);
    assert_eq!(batch_sc["outcomes"][0]["result"]["tick"], 2);
    assert_eq!(batch_sc["outcomes"][1]["result"]["report"]["to_tick"], 2);

    assert_eq!(parsed[3]["result"]["isError"], false);
    let trace_sc = &parsed[3]["result"]["structuredContent"];
    assert_eq!(trace_sc["world_id"], "w_0001");
    assert_eq!(trace_sc["report"]["from_tick"], 0);
    assert_eq!(trace_sc["report"]["to_tick"], 2);
}

#[test]
fn cli_and_mcp_expose_qa_audit_spec_diff_and_world_query_filtered() {
    // 1. CLI `aetheria qa audit` against an isolated temp repo.
    let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("aetheria-cli-qa-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let src_dir = tmp.join("crates/demo/src");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(
        tmp.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/demo\"]\n[workspace.dependencies]\nfoo = \"1\"\n",
    )
    .unwrap();
    std::fs::write(
        tmp.join("crates/demo/Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n[dependencies]\nfoo.workspace = true\n",
    )
    .unwrap();
    std::fs::write(src_dir.join("lib.rs"), "pub fn demo() {}\n").unwrap();

    let qa_out = Command::new(bin())
        .args([
            "--json",
            "qa",
            "audit",
            "--root",
            tmp.to_str().unwrap(),
            "--max-loc",
            "600",
        ])
        .output()
        .expect("run aetheria qa audit");
    assert_eq!(qa_out.status.code(), Some(0));
    let qa_body: Value = serde_json::from_slice(&qa_out.stdout).expect("valid JSON");
    assert_eq!(qa_body["ok"], true);
    assert_eq!(qa_body["total_prod_files"], 1);
    let _ = std::fs::remove_dir_all(&tmp);

    // 2. CLI `aetheria spec diff`.
    let diff_out = Command::new(bin())
        .args([
            "--json",
            "spec",
            "diff",
            "--params",
            r#"{"before":{"a.toml":"hp = 10\n"},"after":{"a.toml":"hp = 20\n"}}"#,
        ])
        .output()
        .expect("run aetheria spec diff");
    assert_eq!(diff_out.status.code(), Some(0));
    let diff_body: Value = serde_json::from_slice(&diff_out.stdout).expect("valid JSON");
    assert_eq!(diff_body["valid"], true);
    assert_eq!(diff_body["total_changes"], 1);
    assert_eq!(diff_body["entries"][0]["path"], "hp");

    // 3. MCP tools list + world.query_filtered round-trip.
    let mut child = Command::new(bin())
        .args(["mcp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");

    let mut stdin = child.stdin.take().expect("stdin");
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "aetheria_world_load",
            "arguments": {"project_path": "embedded://blueprint"}
        }}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "aetheria_world_query_filtered",
            "arguments": {
                "world_id": "w_0001",
                "filter": { "required_components": ["combat.health"], "limit": 5 }
            }
        }}),
    ];
    for req in requests {
        let mut line = serde_json::to_string(&req).expect("serialize");
        line.push('\n');
        stdin.write_all(line.as_bytes()).expect("write stdin");
    }
    stdin.flush().expect("flush");
    drop(stdin);

    let output = child.wait_with_output().expect("wait mcp");
    assert_eq!(output.status.code(), Some(0));
    let stdout_text = String::from_utf8(output.stdout).expect("utf8 stdout");
    let parsed: Vec<Value> = stdout_text
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("valid JSON-RPC"))
        .collect();
    let tools = parsed[0]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "aetheria_qa_audit"));
    assert!(tools.iter().any(|t| t["name"] == "aetheria_spec_diff"));
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "aetheria_world_query_filtered")
    );
    assert_eq!(parsed[2]["result"]["isError"], false);
    assert!(
        parsed[2]["result"]["structuredContent"]["total_matched"]
            .as_u64()
            .unwrap()
            >= 1
    );
}
