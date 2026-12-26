//! Integration tests for `qa.audit`, `spec.diff`, and `world.query_filtered`.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use aetheria_protocol::{CapabilitySet, ErrorCode, JsonRpcRequest, SessionManager};
use serde_json::{Value, json};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_fixture(path: &Path, content: impl AsRef<[u8]>) {
    let mut file = std::fs::File::create(path).expect("create fixture file");
    file.write_all(content.as_ref())
        .expect("write fixture file");
}

fn dispatch_ok(mgr: &mut SessionManager, id: u64, method: &str, params: Value) -> Value {
    let caps = CapabilitySet::read_only();
    let resp = mgr.dispatch(&JsonRpcRequest::new(json!(id), method, params), &caps);
    assert!(
        resp.error.is_none(),
        "{method} unexpectedly failed: {:?}",
        resp.error
    );
    resp.result.expect("result payload")
}

#[test]
fn qa_audit_detects_loc_boundary_and_unused_ws_dep_violations() {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("aetheria-qa-audit-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    let sim_src = root.join("crates/aetheria-sim/src");
    let viewer_src = root.join("viewer/src");
    std::fs::create_dir_all(&sim_src).unwrap();
    std::fs::create_dir_all(&viewer_src).unwrap();

    write_fixture(
        &root.join("Cargo.toml"),
        r#"[workspace]
members = ["crates/aetheria-sim"]

[workspace.dependencies]
used_dep = "1.0"
unused_dep = "2.0"
tokio = "1.0"
"#,
    );
    write_fixture(
        &root.join("crates/aetheria-sim/Cargo.toml"),
        r#"[package]
name = "aetheria-sim"
version = "0.1.0"

[dependencies]
used_dep.workspace = true
tokio.workspace = true
"#,
    );
    // 10-line production Rust file + 20-line ignored test file.
    write_fixture(&sim_src.join("lib.rs"), "pub fn ok() {}\n".repeat(10));
    write_fixture(&sim_src.join("tests.rs"), "// ignored\n".repeat(20));
    write_fixture(&sim_src.join("tests_extra.rs"), "// ignored\n".repeat(20));
    // 12-line production TS file + 20-line ignored test file.
    write_fixture(
        &viewer_src.join("app.ts"),
        "export const x = 1;\n".repeat(12),
    );
    write_fixture(
        &viewer_src.join("app.test.ts"),
        "// ignored test\n".repeat(20),
    );

    let mut mgr = SessionManager::new();
    let res = dispatch_ok(
        &mut mgr,
        1,
        "qa.audit",
        json!({ "root_path": root.to_str().unwrap(), "max_loc": 8 }),
    );
    assert_eq!(res["ok"], false);
    assert_eq!(res["total_prod_files"], 2);
    assert_eq!(res["files_over_limit"].as_array().unwrap().len(), 2);
    assert_eq!(res["files_over_limit"][0]["path"], "viewer/src/app.ts");
    assert_eq!(res["files_over_limit"][0]["loc"], 12);
    assert_eq!(
        res["files_over_limit"][1]["path"],
        "crates/aetheria-sim/src/lib.rs"
    );
    assert_eq!(res["files_over_limit"][1]["loc"], 10);
    assert_eq!(res["boundary_violations"].as_array().unwrap().len(), 1);
    assert_eq!(res["boundary_violations"][0]["crate_name"], "aetheria-sim");
    assert_eq!(res["boundary_violations"][0]["forbidden_dep"], "tokio");
    assert_eq!(res["unused_workspace_deps"], json!(["unused_dep"]));

    // Path traversal rejected cleanly.
    let bad = mgr.dispatch(
        &JsonRpcRequest::new(json!(2), "qa.audit", json!({ "root_path": "../escape" })),
        &CapabilitySet::read_only(),
    );
    assert_eq!(bad.error.unwrap().data.code, ErrorCode::ErrPathEscape);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn spec_diff_works_inline_and_from_directories() {
    let mut mgr = SessionManager::new();
    let res = dispatch_ok(
        &mut mgr,
        1,
        "spec.diff",
        json!({
            "before": {
                "game.toml": "[player]\nhp = 100\nspeed = 5\n"
            },
            "after": {
                "game.toml": "[player]\nhp = 120\nspeed = 5\njump = 3\n"
            }
        }),
    );
    assert_eq!(res["valid"], true);
    assert_eq!(res["total_changes"], 2);
    assert_eq!(res["changed_files"], json!(["game.toml"]));
    assert_eq!(res["entries"][0]["path"], "player.hp");
    assert_eq!(res["entries"][0]["kind"], "modified");
    assert_eq!(res["entries"][1]["path"], "player.jump");
    assert_eq!(res["entries"][1]["kind"], "added");

    // Directory convenience fields also work.
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir_a = std::env::temp_dir().join(format!("aetheria-spec-a-{}-{seq}", std::process::id()));
    let dir_b = std::env::temp_dir().join(format!("aetheria-spec-b-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    write_fixture(&dir_a.join("game.toml"), "title = \"old\"\n");
    write_fixture(&dir_b.join("game.toml"), "title = \"new\"\n");

    let dir_res = dispatch_ok(
        &mut mgr,
        2,
        "spec.diff",
        json!({
            "before_dir": dir_a.to_str().unwrap(),
            "after_dir": dir_b.to_str().unwrap()
        }),
    );
    assert_eq!(dir_res["valid"], true);
    assert_eq!(dir_res["total_changes"], 1);
    assert_eq!(dir_res["entries"][0]["path"], "title");

    // Providing both inline and directory for the same side fails cleanly.
    let conflict = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "spec.diff",
            json!({
                "before": { "game.toml": "a = 1\n" },
                "before_dir": dir_a.to_str().unwrap(),
                "after": {}
            }),
        ),
        &CapabilitySet::read_only(),
    );
    assert_eq!(
        conflict.error.unwrap().data.code,
        ErrorCode::ErrInvalidParams
    );

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn world_query_filtered_supports_components_tags_radius_hp_and_limit() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({ "project_path": "embedded://blueprint" }),
        ),
        &all_caps,
    );
    assert!(load.error.is_none());
    let world_id = load.result.unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Unfiltered query returns entities strictly sorted by EntityId.
    let all = dispatch_ok(
        &mut mgr,
        2,
        "world.query_filtered",
        json!({ "world_id": world_id, "filter": {} }),
    );
    let total = all["total_matched"].as_u64().unwrap();
    assert!(total > 0);
    let entities = all["entities"].as_array().unwrap();
    let ids: Vec<(u64, u64)> = entities
        .iter()
        .map(|e| {
            (
                e["entity_id"]["index"].as_u64().unwrap(),
                e["entity_id"]["gen"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);

    // Filter by limit = 1 sets truncated = true when > 1 matched.
    let limited = dispatch_ok(
        &mut mgr,
        3,
        "world.query_filtered",
        json!({ "world_id": world_id, "filter": { "limit": 1 } }),
    );
    assert_eq!(limited["entities"].as_array().unwrap().len(), 1);
    assert_eq!(limited["total_matched"], total);
    assert_eq!(limited["truncated"], total > 1);

    // Filter by combat.health + required/excluded components.
    let health_only = dispatch_ok(
        &mut mgr,
        4,
        "world.query_filtered",
        json!({
            "world_id": world_id,
            "filter": {
                "required_components": ["combat.health", "core.transform2d"],
                "min_hp": 1
            }
        }),
    );
    let h_ents = health_only["entities"].as_array().unwrap();
    assert!(!h_ents.is_empty());
    let first_pos = h_ents[0]["position"].as_array().unwrap();
    let cx = first_pos[0].as_f64().unwrap();
    let cy = first_pos[1].as_f64().unwrap();
    let first_tag = h_ents[0]["tags"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    // Spatial radius 0 around the first entity matches at least itself.
    let near = dispatch_ok(
        &mut mgr,
        5,
        "world.query_filtered",
        json!({
            "world_id": world_id,
            "filter": {
                "required_components": ["combat.health", "core.transform2d"],
                "center": [cx, cy],
                "radius": 0.5
            }
        }),
    );
    assert!(near["total_matched"].as_u64().unwrap() >= 1);

    // Excluded component removes all entities having combat.health.
    let no_health = dispatch_ok(
        &mut mgr,
        6,
        "world.query_filtered",
        json!({
            "world_id": world_id,
            "filter": {
                "excluded_components": ["combat.health"]
            }
        }),
    );
    for e in no_health["entities"].as_array().unwrap() {
        let comps = e["components"].as_array().unwrap();
        assert!(!comps.iter().any(|c| c == "combat.health"));
    }

    if let Some(tag) = first_tag {
        let tagged = dispatch_ok(
            &mut mgr,
            7,
            "world.query_filtered",
            json!({
                "world_id": world_id,
                "filter": { "tag": tag }
            }),
        );
        assert!(tagged["total_matched"].as_u64().unwrap() >= 1);
    }

    // Invalid filter (center without radius) rejected.
    let invalid = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(8),
            "world.query_filtered",
            json!({ "world_id": world_id, "filter": { "center": [0.0, 0.0] } }),
        ),
        &CapabilitySet::read_only(),
    );
    assert_eq!(
        invalid.error.unwrap().data.code,
        ErrorCode::ErrInvalidParams
    );
}
