use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use aetheria_verify::{
    HttpLlmDriver, McpAgentDecision, McpAgentDriver, McpAgentEvalHarness, McpEvalConfig,
    McpEvalReport, McpEvalTask, McpEvalTaskResult, McpTurnRecord, ScriptedDeterministicDriver,
    default_mcp_eval_tasks, run_mcp_agent_eval,
};
use serde_json::{Value, json};

fn make_task_result(
    id: &str,
    passed_first_try: bool,
    passed: bool,
    retries: usize,
    total_tokens: u64,
    wall_ms: f64,
) -> McpEvalTaskResult {
    McpEvalTaskResult {
        task_id: id.into(),
        prompt: format!("prompt for {id}"),
        passed_first_try,
        passed,
        attempts: retries + 1,
        retries,
        tool_calls: 2,
        prompt_tokens: total_tokens / 2,
        completion_tokens: total_tokens - total_tokens / 2,
        total_tokens,
        wall_ms,
        error: (!passed).then(|| "failed".to_string()),
        turns: Vec::new(),
    }
}

fn mock_tools() -> Vec<Value> {
    [
        "aetheria.world.load",
        "aetheria.perceive.digest",
        "aetheria.world.query_filtered",
        "aetheria.world.step",
        "aetheria.verify.reachability",
        "aetheria.verify.invariants",
        "aetheria.entity.patch_component",
        "aetheria.spec.diff",
    ]
    .into_iter()
    .map(|name| {
        json!({
            "name": name,
            "inputSchema": {"type": "object"}
        })
    })
    .collect()
}

fn find_aetheria_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) {
        "aetheria.exe"
    } else {
        "aetheria"
    };
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            let candidate = base.join(profile).join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent()?.parent()?;
    for profile in ["debug", "release"] {
        let candidate = workspace_root.join("target").join(profile).join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn default_mcp_eval_tasks_produces_four_canonical_tasks() {
    let project_dir = Path::new("/tmp/aetheria_sample_project");
    let tasks = default_mcp_eval_tasks(project_dir);
    assert_eq!(tasks.len(), 4);

    let expected = [
        ("eval_01_load_digest_query", "query_filtered"),
        (
            "eval_02_verify_reachability_invariants",
            "verify_invariants",
        ),
        ("eval_03_patch_knob_and_spec_diff", "spec_diff"),
        ("eval_04_validation_error_recovery", "verify_reachability"),
    ];

    for (task, (id, sub)) in tasks.iter().zip(expected) {
        assert_eq!(task.task_id, id);
        assert_eq!(task.max_turns, 8);
        assert_eq!(task.expected_tool_substring.as_deref(), Some(sub));
        assert!(task.prompt.contains("aetheria_sample_project"));
        assert!(task.prompt.contains(sub));
    }
}

#[test]
fn mcp_eval_report_aggregates_metrics_accurately() {
    let empty = McpEvalReport::from_tasks(Vec::new(), false);
    assert_eq!(empty.total_tasks, 0);
    assert_eq!(empty.passed_first_try, 0);
    assert_eq!(empty.passed_total, 0);
    assert_eq!(empty.pass_at_1, 0.0);
    assert_eq!(empty.pass_rate, 0.0);
    assert_eq!(empty.total_retries, 0);
    assert_eq!(empty.total_tokens, 0);
    assert_eq!(empty.median_wall_ms, 0.0);
    assert!(!empty.live_endpoint_used);

    // Even number of tasks: median averages the two middle sorted values (20.0 and 40.0 -> 30.0).
    let tasks_even = vec![
        make_task_result("t1", true, true, 0, 120, 40.0),
        make_task_result("t2", false, true, 1, 280, 10.0),
        make_task_result("t3", true, true, 0, 100, 90.0),
        make_task_result("t4", false, false, 1, 50, 20.0),
    ];
    let report = McpEvalReport::from_tasks(tasks_even, true);
    assert_eq!(report.total_tasks, 4);
    assert_eq!(report.passed_first_try, 2);
    assert_eq!(report.passed_total, 3);
    assert!((report.pass_at_1 - 0.5).abs() < 1e-9);
    assert!((report.pass_rate - 0.75).abs() < 1e-9);
    assert_eq!(report.total_retries, 2);
    assert_eq!(report.total_tokens, 550);
    assert!((report.median_wall_ms - 30.0).abs() < 1e-9);
    assert!(report.live_endpoint_used);

    let json = serde_json::to_string(&report).expect("serialize McpEvalReport");
    let decoded: McpEvalReport = serde_json::from_str(&json).expect("deserialize McpEvalReport");
    assert_eq!(report, decoded);

    // Odd number of tasks: median picks exact center sorted value (25.0).
    let tasks_odd = vec![
        make_task_result("a", true, true, 0, 10, 75.0),
        make_task_result("b", true, true, 0, 20, 12.0),
        make_task_result("c", true, true, 0, 30, 25.0),
    ];
    let odd_report = McpEvalReport::from_tasks(tasks_odd, false);
    assert!((odd_report.median_wall_ms - 25.0).abs() < 1e-9);
    assert!((odd_report.pass_at_1 - 1.0).abs() < 1e-9);
}

#[test]
fn scripted_deterministic_driver_executes_retry_recovery_and_token_accounting() {
    let dir = Path::new("examples/blueprint");
    let tasks = default_mcp_eval_tasks(dir);
    let tools = mock_tools();
    let mut driver = ScriptedDeterministicDriver::new(dir);

    // Task 4 attempt 1: deliberate invalid call then Finish(passed: false).
    let t4 = &tasks[3];
    let d_att1_turn0 = driver
        .next_action(t4, &tools, &[])
        .expect("task 4 attempt 1 turn 0");
    let (tool0, args0, pt0, ct0) = match d_att1_turn0 {
        McpAgentDecision::CallTool {
            tool_name,
            arguments,
            prompt_tokens,
            completion_tokens,
        } => (tool_name, arguments, prompt_tokens, completion_tokens),
        other => panic!("expected CallTool, got {other:?}"),
    };
    assert_eq!(tool0, "aetheria.verify.reachability");
    assert_eq!(args0, json!({"level_id": "bad"}));
    assert!(pt0 > 0);
    assert!(ct0 > 0);

    let att1_hist = vec![McpTurnRecord {
        turn: 0,
        tool_name: tool0,
        arguments: args0,
        is_error: true,
        response_summary: r#"{"error":"ERR_INVALID_ARGS: missing world_id"}"#.into(),
        prompt_tokens: pt0,
        completion_tokens: ct0,
    }];
    let d_att1_turn1 = driver
        .next_action(t4, &tools, &att1_hist)
        .expect("task 4 attempt 1 finish");
    match d_att1_turn1 {
        McpAgentDecision::Finish {
            passed,
            prompt_tokens,
            completion_tokens,
            ..
        } => {
            assert!(!passed);
            assert!(prompt_tokens > pt0);
            assert_eq!(completion_tokens, 14);
        }
        other => panic!("expected Finish(passed=false), got {other:?}"),
    }

    // Task 4 attempt 2: recovery -> world_load -> verify_reachability -> Finish(passed: true).
    let d_att2_turn0 = driver
        .next_action(t4, &tools, &[])
        .expect("task 4 attempt 2 turn 0");
    let (load_tool, load_args, lpt, lct) = match d_att2_turn0 {
        McpAgentDecision::CallTool {
            tool_name,
            arguments,
            prompt_tokens,
            completion_tokens,
        } => (tool_name, arguments, prompt_tokens, completion_tokens),
        other => panic!("expected world load CallTool, got {other:?}"),
    };
    assert_eq!(load_tool, "aetheria.world.load");
    let mut att2_hist = vec![McpTurnRecord {
        turn: 0,
        tool_name: load_tool,
        arguments: load_args,
        is_error: false,
        response_summary: r#"{"world_id":"w_rec_42"}"#.into(),
        prompt_tokens: lpt,
        completion_tokens: lct,
    }];

    let d_att2_turn1 = driver
        .next_action(t4, &tools, &att2_hist)
        .expect("task 4 attempt 2 turn 1");
    let (reach_tool, reach_args, rpt, rct) = match d_att2_turn1 {
        McpAgentDecision::CallTool {
            tool_name,
            arguments,
            prompt_tokens,
            completion_tokens,
        } => (tool_name, arguments, prompt_tokens, completion_tokens),
        other => panic!("expected reachability CallTool, got {other:?}"),
    };
    assert_eq!(reach_tool, "aetheria.verify.reachability");
    assert_eq!(
        reach_args,
        json!({"world_id": "w_rec_42", "level_id": "floor_01_benchmark"})
    );
    att2_hist.push(McpTurnRecord {
        turn: 1,
        tool_name: reach_tool,
        arguments: reach_args,
        is_error: false,
        response_summary: r#"{"reachable":true}"#.into(),
        prompt_tokens: rpt,
        completion_tokens: rct,
    });

    let d_att2_turn2 = driver
        .next_action(t4, &tools, &att2_hist)
        .expect("task 4 attempt 2 finish");
    match d_att2_turn2 {
        McpAgentDecision::Finish {
            passed,
            prompt_tokens,
            completion_tokens,
            ..
        } => {
            assert!(passed);
            assert!(prompt_tokens >= lpt);
            assert_eq!(completion_tokens, 14);
        }
        other => panic!("expected Finish(passed=true), got {other:?}"),
    }

    // Task 3 with entity_id in query response exercises entity_patch_component and spec_diff.
    let t3 = &tasks[2];
    let t3_hist = vec![
        McpTurnRecord {
            turn: 0,
            tool_name: "aetheria.world.load".into(),
            arguments: json!({}),
            is_error: false,
            response_summary: r#"{"world_id":"w_t3"}"#.into(),
            prompt_tokens: 10,
            completion_tokens: 5,
        },
        McpTurnRecord {
            turn: 1,
            tool_name: "aetheria.world.query_filtered".into(),
            arguments: json!({}),
            is_error: false,
            response_summary: r#"{"entities":[{"entity_id":77}]}"#.into(),
            prompt_tokens: 12,
            completion_tokens: 5,
        },
    ];
    match driver
        .next_action(t3, &tools, &t3_hist)
        .expect("task 3 patch")
    {
        McpAgentDecision::CallTool {
            tool_name,
            arguments,
            ..
        } => {
            assert_eq!(tool_name, "aetheria.entity.patch_component");
            assert_eq!(arguments["world_id"], json!("w_t3"));
            assert_eq!(arguments["entity_id"], json!(77));
        }
        other => panic!("expected patch_component CallTool, got {other:?}"),
    }
}

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp).expect("read http request");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(sep) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let hdr = String::from_utf8_lossy(&buf[..sep]);
            let content_len = hdr
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= sep + 4 + content_len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn http_llm_driver_validates_urls_and_parses_loopback_openai_responses() {
    let task = McpEvalTask {
        task_id: "eval_http".into(),
        prompt: "Inspect world and verify invariants.".into(),
        max_turns: 4,
        expected_tool_substring: Some("world_load".into()),
    };
    let tools = mock_tools();

    let mut bad_scheme = HttpLlmDriver::new("https://127.0.0.1:8080", "gpt-test", None);
    let err = bad_scheme
        .next_action(&task, &tools, &[])
        .expect_err("https rejected");
    assert_eq!(err.code(), "ERR_INVALID_ARGS");

    let mut bad_host = HttpLlmDriver::new("http:///v1/chat/completions", "gpt-test", None);
    let err = bad_host
        .next_action(&task, &tools, &[])
        .expect_err("missing host rejected");
    assert_eq!(err.code(), "ERR_INVALID_ARGS");

    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return,
        Err(e) => panic!("unexpected TcpListener::bind failure: {e}"),
    };
    let addr = listener.local_addr().expect("local addr");

    let responses = vec![
        json!({
            "usage": {"prompt_tokens": 111, "completion_tokens": 22},
            "choices": [{
                "message": {
                    "role": "assistant",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "aetheria.world.load",
                            "arguments": "{\"project_path\":\"embedded://blueprint\"}"
                        }
                    }]
                }
            }]
        }),
        json!({
            "usage": {"prompt_tokens": 150, "completion_tokens": 19},
            "choices": [{
                "message": {
                    "role": "assistant",
                    "tool_calls": [{
                        "id": "call_2",
                        "type": "function",
                        "function": {
                            "name": "aetheria.verify.invariants",
                            "arguments": {"world_id": "w_001"}
                        }
                    }]
                }
            }]
        }),
        json!({
            "usage": {"prompt_tokens": 210, "completion_tokens": 35},
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "All invariants verified cleanly."
                }
            }]
        }),
        json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "Task failed: invariant violation."
                }
            }]
        }),
    ];

    let server = thread::spawn(move || {
        let mut captured_requests = Vec::new();
        for body_json in responses {
            let (mut stream, _) = listener.accept().expect("accept client");
            let req_text = read_http_request(&mut stream);
            captured_requests.push(req_text);
            let body = serde_json::to_string(&body_json).expect("serialize response");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(resp.as_bytes())
                .expect("write mock http response");
        }
        captured_requests
    });

    let mut driver = HttpLlmDriver::new(
        format!("http://{addr}/v1/chat/completions"),
        "local-eval-model",
        Some("secret-token".into()),
    );
    driver.timeout = Duration::from_secs(5);

    // 1) Stringified tool call arguments + explicit token usage.
    let dec1 = driver
        .next_action(&task, &tools, &[])
        .expect("turn 1 CallTool");
    assert_eq!(
        dec1,
        McpAgentDecision::CallTool {
            tool_name: "aetheria.world.load".into(),
            arguments: json!({"project_path": "embedded://blueprint"}),
            prompt_tokens: 111,
            completion_tokens: 22,
        }
    );

    // 2) Object tool call arguments + turn history forwarding.
    let hist1 = vec![McpTurnRecord {
        turn: 0,
        tool_name: "aetheria.world.load".into(),
        arguments: json!({"project_path": "embedded://blueprint"}),
        is_error: false,
        response_summary: r#"{"world_id":"w_001"}"#.into(),
        prompt_tokens: 111,
        completion_tokens: 22,
    }];
    let dec2 = driver
        .next_action(&task, &tools, &hist1)
        .expect("turn 2 CallTool");
    assert_eq!(
        dec2,
        McpAgentDecision::CallTool {
            tool_name: "aetheria.verify.invariants".into(),
            arguments: json!({"world_id": "w_001"}),
            prompt_tokens: 150,
            completion_tokens: 19,
        }
    );

    // 3) Passing assistant message.
    let dec3 = driver
        .next_action(&task, &tools, &hist1)
        .expect("turn 3 Finish(passed=true)");
    assert_eq!(
        dec3,
        McpAgentDecision::Finish {
            passed: true,
            summary: "All invariants verified cleanly.".into(),
            prompt_tokens: 210,
            completion_tokens: 35,
        }
    );

    // 4) Failing assistant message + byte-based fallback token estimation when `usage` omitted.
    let dec4 = driver
        .next_action(&task, &tools, &[])
        .expect("turn 4 Finish(passed=false)");
    match dec4 {
        McpAgentDecision::Finish {
            passed,
            summary,
            prompt_tokens,
            completion_tokens,
        } => {
            assert!(!passed);
            assert!(summary.contains("failed"));
            assert!(prompt_tokens > 0);
            assert!(completion_tokens > 0);
        }
        other => panic!("expected Finish(passed=false), got {other:?}"),
    }

    let captured = server.join().expect("join mock http server");
    assert_eq!(captured.len(), 4);
    assert!(captured[0].starts_with("POST /v1/chat/completions HTTP/1.1"));
    assert!(captured[0].contains("Authorization: Bearer secret-token"));
    assert!(captured[0].contains("\"model\":\"local-eval-model\""));
    assert!(captured[1].contains("aetheria.world.load"));
    assert!(captured[1].contains("w_001"));
}

#[test]
fn mcp_agent_eval_harness_handles_missing_binary_and_runs_if_built() {
    let project_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("examples/blueprint"))
        .unwrap_or_else(|| PathBuf::from("examples/blueprint"));
    let tasks = default_mcp_eval_tasks(&project_dir);

    let missing_cfg = McpEvalConfig::new("/nonexistent/aetheria_missing_bin", &project_dir);
    let missing_harness =
        McpAgentEvalHarness::new(missing_cfg.clone()).with_live_endpoint_used(true);
    let mut driver = ScriptedDeterministicDriver::new(&project_dir);
    let err = missing_harness
        .run(&tasks, &mut driver)
        .expect_err("missing binary must fail");
    assert_eq!(err.code(), "ERR_PLAYTEST_FAILED");

    let err_fn = run_mcp_agent_eval(&missing_cfg, &tasks, &mut driver)
        .expect_err("run_mcp_agent_eval missing binary must fail");
    assert_eq!(err_fn.code(), "ERR_PLAYTEST_FAILED");

    let Some(bin) = find_aetheria_binary() else {
        return;
    };
    let cfg = McpEvalConfig::new(bin, &project_dir);
    let harness = McpAgentEvalHarness::new(cfg);
    let mut live_driver = ScriptedDeterministicDriver::new(&project_dir);
    let report = harness
        .run(&tasks, &mut live_driver)
        .expect("run McpAgentEvalHarness against built aetheria binary");

    assert_eq!(report.total_tasks, 4);
    assert_eq!(report.passed_first_try, 3);
    assert_eq!(report.passed_total, 4);
    assert!((report.pass_at_1 - 0.75).abs() < 1e-9);
    assert!((report.pass_rate - 1.0).abs() < 1e-9);
    assert_eq!(report.total_retries, 1);
    assert!(report.total_tokens > 0);
    assert!(!report.live_endpoint_used);

    let task4 = &report.tasks[3];
    assert_eq!(task4.task_id, "eval_04_validation_error_recovery");
    assert!(!task4.passed_first_try);
    assert!(task4.passed);
    assert_eq!(task4.attempts, 2);
    assert_eq!(task4.retries, 1);
}
