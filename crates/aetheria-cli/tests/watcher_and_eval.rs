//! Integration tests for `SpecWatcher` polling hot-reload, `aetheriad` `/watch`,
//! live `spec.reload` session updates, and `aetheria --json bench mcp-eval`.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use aetheria_blueprint::default_project_files;
use aetheria_cli::daemon::{BoundAddresses, DaemonConfig, run_daemon_with_watcher};
use aetheria_cli::watcher::{SpecWatcher, SpecWatcherConfig};
use aetheria_protocol::{CapabilitySet, JsonRpcRequest, SessionManager};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{oneshot, watch};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aetheria")
}

fn write_project_files(dir: &Path, files: &BTreeMap<String, String>) {
    for (rel, content) in files {
        let full = dir.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create project subdir");
        }
        std::fs::write(&full, content).expect("write project file");
    }
}

async fn send_http(addr: std::net::SocketAddr, request: &str) -> (String, String) {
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

async fn get_watch(addr: std::net::SocketAddr) -> Value {
    let (headers, body) = send_http(
        addr,
        "GET /watch HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "headers: {headers}");
    serde_json::from_str(&body).expect("valid /watch JSON")
}

async fn post_rpc(addr: std::net::SocketAddr, payload: &Value) -> Value {
    let body = serde_json::to_string(payload).expect("encode rpc");
    let req = format!(
        "POST /rpc HTTP/1.1\r\n\
         Host: 127.0.0.1\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    let (headers, resp_body) = send_http(addr, &req).await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "headers: {headers}");
    serde_json::from_str(&resp_body).expect("valid JSON-RPC body")
}

#[test]
fn spec_watcher_poll_once_updates_live_session_and_preserves_on_invalid_toml() {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let proj_dir = std::env::temp_dir().join(format!(
        "aetheria-watcher-unit-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&proj_dir);
    let files = default_project_files();
    write_project_files(&proj_dir, &files);

    let caps = CapabilitySet::all();
    let mut sessions = SessionManager::new();
    let load_resp = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "files": files,
            }),
        ),
        &caps,
    );
    assert!(load_resp.error.is_none(), "load err: {:?}", load_resp.error);
    let load_res = load_resp.result.expect("load result");
    let world_id = load_res["world_id"].as_str().expect("world_id").to_string();
    let initial_hash = load_res["spec_hash"]
        .as_str()
        .expect("spec_hash")
        .to_string();

    let mut watcher = SpecWatcher::new(&proj_dir).expect("init SpecWatcher");
    assert_eq!(watcher.current_hash(), initial_hash);

    // No-op poll when disk matches baseline.
    let noop = watcher
        .poll_once(&mut sessions, &caps)
        .expect("poll_once noop");
    assert!(noop.is_none());

    // Valid .toml edit -> reloads session and updates world.status spec_hash.
    let weapons_path = proj_dir.join("tables/weapons.toml");
    let weapons_orig = std::fs::read_to_string(&weapons_path).expect("read weapons.toml");
    let weapons_updated = weapons_orig.replace("damage_bp = 1200", "damage_bp = 1500");
    assert_ne!(weapons_orig, weapons_updated);
    std::fs::write(&weapons_path, &weapons_updated).expect("write updated weapons.toml");

    let event1 = watcher
        .poll_once(&mut sessions, &caps)
        .expect("poll_once valid edit")
        .expect("expected SpecWatchEvent");
    assert!(event1.applied);
    assert_eq!(event1.revision, 1);
    assert!(event1.report.valid);
    assert!(event1.report.total_changes >= 1);
    assert_ne!(event1.report.after_hash, initial_hash);
    assert_eq!(watcher.current_hash(), event1.report.after_hash);

    let status1 = sessions.dispatch(
        &JsonRpcRequest::new(json!(2), "world.status", json!({ "world_id": world_id })),
        &caps,
    );
    let valid_hash = status1.result.expect("status")["spec_hash"]
        .as_str()
        .expect("spec_hash")
        .to_string();
    assert_eq!(valid_hash, event1.report.after_hash);

    // Invalid .toml edit -> rejected, previous known-good spec_hash preserved.
    std::fs::write(&weapons_path, "[broken_toml\n").expect("write invalid weapons.toml");
    let event2 = watcher
        .poll_once(&mut sessions, &caps)
        .expect("poll_once invalid edit")
        .expect("expected invalid SpecWatchEvent");
    assert!(!event2.applied);
    assert_eq!(event2.revision, 2);
    assert!(!event2.report.valid);
    assert!(!event2.report.diagnostics.is_empty());
    assert_eq!(watcher.current_hash(), valid_hash);

    // Polling again while broken file stays unchanged emits no duplicate event.
    let noop_broken = watcher
        .poll_once(&mut sessions, &caps)
        .expect("poll_once unchanged broken");
    assert!(noop_broken.is_none());

    let status2 = sessions.dispatch(
        &JsonRpcRequest::new(json!(3), "world.status", json!({ "world_id": world_id })),
        &caps,
    );
    assert_eq!(status2.result.expect("status2")["spec_hash"], valid_hash);
    assert_eq!(watcher.events().len(), 2);

    let _ = std::fs::remove_dir_all(&proj_dir);
}

#[tokio::test]
async fn daemon_http_watch_reloads_valid_toml_and_rejects_broken_toml() {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let proj_dir = std::env::temp_dir().join(format!(
        "aetheria-daemon-watch-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&proj_dir);
    let files = default_project_files();
    write_project_files(&proj_dir, &files);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (bound_tx, bound_rx) = oneshot::channel::<BoundAddresses>();
    let watch_dir = proj_dir.clone();

    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build rt");
        rt.block_on(run_daemon_with_watcher(
            DaemonConfig {
                socket_path: None,
                http_addr: Some("127.0.0.1:0".parse().expect("parse addr")),
                allow_remote: false,
                idle_ttl_secs: 60,
                caps: CapabilitySet::all(),
            },
            Some(SpecWatcherConfig {
                watch_dir,
                poll_interval_ms: 30,
            }),
            SessionManager::new(),
            shutdown_rx,
            None,
            Some(bound_tx),
        ))
    });

    let bound = bound_rx.await.expect("receive bound address");
    let addr = bound.http_addr.expect("http addr");

    let initial_watch = get_watch(addr).await;
    assert_eq!(initial_watch["watching"], true);
    assert_eq!(initial_watch["events"].as_array().unwrap().len(), 0);

    let load = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "world.load",
            "params": {
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "files": files,
            }
        }),
    )
    .await;
    let world_id = load["result"]["world_id"]
        .as_str()
        .expect("world_id")
        .to_string();
    let initial_hash = load["result"]["spec_hash"]
        .as_str()
        .expect("spec_hash")
        .to_string();

    // Edit weapons.toml with a valid change.
    let weapons_path = proj_dir.join("tables/weapons.toml");
    let weapons_orig = std::fs::read_to_string(&weapons_path).expect("read weapons.toml");
    std::fs::write(
        &weapons_path,
        weapons_orig.replace("damage_bp = 1200", "damage_bp = 1600"),
    )
    .expect("write valid edit");

    let mut events_after_valid = Vec::new();
    for _ in 0..80 {
        let watch = get_watch(addr).await;
        let arr = watch["events"].as_array().cloned().unwrap_or_default();
        if !arr.is_empty() {
            events_after_valid = arr;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        !events_after_valid.is_empty(),
        "expected /watch to record valid reload event"
    );
    assert_eq!(events_after_valid[0]["applied"], true);
    let updated_hash = events_after_valid[0]["report"]["after_hash"]
        .as_str()
        .expect("after_hash")
        .to_string();
    assert_ne!(updated_hash, initial_hash);

    let status1 = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "world.status",
            "params": { "world_id": world_id }
        }),
    )
    .await;
    assert_eq!(status1["result"]["spec_hash"], updated_hash);

    // Write broken TOML and verify applied == false and world.status stays on updated_hash.
    std::fs::write(&weapons_path, "[broken_toml\n").expect("write broken weapons.toml");
    let mut events_after_broken = Vec::new();
    for _ in 0..80 {
        let watch = get_watch(addr).await;
        let arr = watch["events"].as_array().cloned().unwrap_or_default();
        if arr.len() >= 2 {
            events_after_broken = arr;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        events_after_broken.len() >= 2,
        "expected /watch to record invalid edit event"
    );
    assert_eq!(events_after_broken[1]["applied"], false);

    let status2 = post_rpc(
        addr,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "world.status",
            "params": { "world_id": world_id }
        }),
    )
    .await;
    assert_eq!(status2["result"]["spec_hash"], updated_hash);

    let _ = shutdown_tx.send(true);
    let server_res = server.join().expect("join daemon");
    assert!(server_res.is_ok());
    let _ = std::fs::remove_dir_all(&proj_dir);
}

#[test]
fn cli_bench_mcp_eval_runs_deterministic_suite_and_reports_metrics() {
    let output = Command::new(bin())
        .args(["--json", "bench", "mcp-eval"])
        .output()
        .expect("run aetheria --json bench mcp-eval");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} stderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["total_tasks"], 4);
    assert_eq!(report["passed_total"], 4);
    assert_eq!(report["pass_at_1"], 0.75);
    assert!(
        report["total_retries"].as_u64().unwrap_or(0) >= 1,
        "expected >= 1 retry, got {report}"
    );
    assert!(
        report["total_tokens"].as_u64().unwrap_or(0) > 0,
        "expected > 0 tokens, got {report}"
    );
}
