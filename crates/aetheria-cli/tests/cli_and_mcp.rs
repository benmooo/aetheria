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
    assert_eq!(schemas.len(), 36);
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
    assert_eq!(tools.len(), 36);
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
    assert_eq!(schema_obj.as_object().expect("map").len(), 36);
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
