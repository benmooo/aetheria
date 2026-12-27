//! Live MCP agent evaluation harness over `stdio` JSON-RPC 2.0.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::VerifyError;

/// Single evaluation task executed against an MCP `stdio` server.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpEvalTask {
    pub task_id: String,
    pub prompt: String,
    pub max_turns: usize,
    pub expected_tool_substring: Option<String>,
}

/// Returns the canonical 4-task MCP agent evaluation suite.
#[must_use]
pub fn default_mcp_eval_tasks(project_dir: &Path) -> Vec<McpEvalTask> {
    let d = project_dir.display();
    let e = |id: &str, sub: &str| McpEvalTask {
        task_id: id.into(),
        prompt: format!("Project `{d}`: run `{sub}`."),
        max_turns: 8,
        expected_tool_substring: Some(sub.into()),
    };
    vec![
        e("eval_01_load_digest_query", "query_filtered"),
        e(
            "eval_02_verify_reachability_invariants",
            "verify_invariants",
        ),
        e("eval_03_patch_knob_and_spec_diff", "spec_diff"),
        e("eval_04_validation_error_recovery", "verify_reachability"),
    ]
}

/// Recorded `tools/call` turn produced during an evaluation task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpTurnRecord {
    pub turn: usize,
    pub tool_name: String,
    pub arguments: Value,
    pub is_error: bool,
    pub response_summary: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

/// Next action chosen by an [`McpAgentDriver`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum McpAgentDecision {
    CallTool {
        tool_name: String,
        arguments: Value,
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    Finish {
        passed: bool,
        summary: String,
        prompt_tokens: u64,
        completion_tokens: u64,
    },
}

/// Agent policy driving multi-turn MCP tool selection.
pub trait McpAgentDriver {
    /// Chooses the next tool call or finishes the current attempt.
    fn next_action(
        &mut self,
        task: &McpEvalTask,
        tools_json: &[Value],
        history: &[McpTurnRecord],
    ) -> Result<McpAgentDecision, VerifyError>;
}

/// Configuration for [`McpAgentEvalHarness`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpEvalConfig {
    pub aetheria_bin: PathBuf,
    pub project_dir: PathBuf,
    pub max_attempts_per_task: usize,
}

impl McpEvalConfig {
    /// Creates a new [`McpEvalConfig`] with `max_attempts_per_task = 2`.
    #[must_use]
    pub fn new(aetheria_bin: impl Into<PathBuf>, project_dir: impl Into<PathBuf>) -> Self {
        Self {
            aetheria_bin: aetheria_bin.into(),
            project_dir: project_dir.into(),
            max_attempts_per_task: 2,
        }
    }
}

/// Per-task evaluation result produced by [`McpAgentEvalHarness`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpEvalTaskResult {
    pub task_id: String,
    pub prompt: String,
    pub passed_first_try: bool,
    pub passed: bool,
    pub attempts: usize,
    pub retries: usize,
    pub tool_calls: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub wall_ms: f64,
    pub error: Option<String>,
    pub turns: Vec<McpTurnRecord>,
}

/// Aggregate MCP evaluation report (`pass_at_1`, `pass_rate`, `retries`, `total_tokens`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpEvalReport {
    pub total_tasks: usize,
    pub passed_first_try: usize,
    pub passed_total: usize,
    pub pass_at_1: f64,
    pub pass_rate: f64,
    pub total_retries: usize,
    pub total_tokens: u64,
    pub median_wall_ms: f64,
    pub live_endpoint_used: bool,
    pub tasks: Vec<McpEvalTaskResult>,
}

impl McpEvalReport {
    /// Aggregates [`McpEvalTaskResult`] entries into an [`McpEvalReport`].
    #[must_use]
    pub fn from_tasks(tasks: Vec<McpEvalTaskResult>, live_endpoint_used: bool) -> Self {
        let (total_tasks, div) = (tasks.len(), tasks.len().max(1) as f64);
        let p1 = tasks.iter().filter(|t| t.passed_first_try).count();
        let pt = tasks.iter().filter(|t| t.passed).count();
        let mut w: Vec<f64> = tasks.iter().map(|t| t.wall_ms).collect();
        w.sort_by(f64::total_cmp);
        let med = w
            .first()
            .map_or(0.0, |_| (w[(w.len() - 1) / 2] + w[w.len() / 2]) * 0.5);
        Self {
            total_tasks,
            passed_first_try: p1,
            passed_total: pt,
            pass_at_1: aetheria_math::canonicalize_f64(p1 as f64 / div),
            pass_rate: aetheria_math::canonicalize_f64(pt as f64 / div),
            total_retries: tasks.iter().map(|t| t.retries).sum(),
            total_tokens: tasks.iter().map(|t| t.total_tokens).sum(),
            median_wall_ms: aetheria_math::canonicalize_f64(med),
            live_endpoint_used,
            tasks,
        }
    }
}

/// Deterministic offline driver exercising all canonical MCP tasks and retry recovery.
#[derive(Clone, Debug, Default)]
pub struct ScriptedDeterministicDriver {
    project_dir: PathBuf,
    attempts: std::collections::BTreeMap<String, usize>,
}

impl ScriptedDeterministicDriver {
    /// Creates a deterministic driver targeting `project_dir`.
    #[must_use]
    pub fn new(project_dir: impl Into<PathBuf>) -> Self {
        Self {
            project_dir: project_dir.into(),
            attempts: std::collections::BTreeMap::new(),
        }
    }
}

impl McpAgentDriver for ScriptedDeterministicDriver {
    fn next_action(
        &mut self,
        task: &McpEvalTask,
        tools: &[Value],
        hist: &[McpTurnRecord],
    ) -> Result<McpAgentDecision, VerifyError> {
        let att = if hist.is_empty() {
            let e = self.attempts.entry(task.task_id.clone()).or_insert(0);
            *e += 1;
            *e
        } else {
            self.attempts.get(&task.task_id).copied().unwrap_or(1)
        };
        let k = task.task_id.chars().nth(6).unwrap_or('1');
        let hb: usize = hist.iter().map(|h| h.response_summary.len() + 24).sum();
        let pt = est(task.prompt.len() + hb);
        let wid = hist_ptr(hist, "/world_id");
        let w = wid.as_ref().and_then(Value::as_str).unwrap_or("w_0001");
        let eid = hist_ptr(hist, "/entities/0/entity_id");
        let has = |s: &str| hist.iter().any(|t| t.tool_name.contains(s));
        let r = json!({"world_id": w, "level_id": "floor_01_benchmark"});
        let q = json!({"world_id": w, "filter": {"required_components": ["combat.health"], "limit": 8}});
        let p = json!({"world_id": w, "entity_id": eid, "component": "combat.health", "patch": {"hp_bp": 9000}});
        let d = json!({"before": {"a.toml": "x=10\n"}, "after": {"a.toml": "x=15\n"}});
        let step = match (k, att, hist.len()) {
            ('4', 1, 0) => Some(("verify_reachability", json!({"level_id": "bad"}))),
            ('4', 1, _) => None,
            (_, _, 0) => Some(("world_load", load_args(&self.project_dir))),
            ('4' | '2', _, 1) => Some(("verify_reachability", r)),
            ('2', _, 2) => Some(("world_step", json!({"world_id": w, "ticks": 4}))),
            ('2', _, 3) => Some(("verify_invariants", json!({"world_id": w}))),
            ('3', _, 1) | ('1', _, 2) => Some(("world_query_filtered", q)),
            ('3', _, _) if eid.is_some() && !has("patch") => Some(("entity_patch_component", p)),
            ('3', _, _) if !has("spec_diff") => Some(("spec_diff", d)),
            ('1', _, 1) => Some(("perceive_digest", json!({"world_id": w}))),
            _ => None,
        };
        let Some((short, arguments)) = step else {
            let passed = !(k == '4' && att == 1) && !hist.iter().any(|t| t.is_error);
            return Ok(McpAgentDecision::Finish {
                passed,
                summary: "Done".into(),
                prompt_tokens: pt,
                completion_tokens: 14,
            });
        };
        let name = format!("aetheria_{short}");
        let mut names = tools.iter().filter_map(|t| t["name"].as_str());
        let found = names.find(|n| *n == name || n.replace('.', "_") == name);
        let tool_name = found.unwrap_or(&name).to_string();
        let ct = est(arguments.to_string().len() + tool_name.len());
        Ok(McpAgentDecision::CallTool {
            tool_name,
            arguments,
            prompt_tokens: pt,
            completion_tokens: ct,
        })
    }
}

/// Optional live OpenAI-compatible HTTP LLM driver over `std::net::TcpStream`.
#[derive(Clone, Debug)]
pub struct HttpLlmDriver {
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout: Duration,
}

impl HttpLlmDriver {
    /// Constructs a new [`HttpLlmDriver`].
    #[must_use]
    pub fn new(
        endpoint: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            model: model.into(),
            api_key,
            timeout: Duration::from_secs(30),
        }
    }
    /// Reads `AETHERIA_LLM_ENDPOINT`, `AETHERIA_LLM_MODEL`, and `AETHERIA_LLM_API_KEY`.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let g = |k| {
            let s = std::env::var_os(k)?.to_string_lossy().trim().to_owned();
            (!s.is_empty()).then_some(s)
        };
        let model = g("AETHERIA_LLM_MODEL").unwrap_or_else(|| "gpt-4o-mini".into());
        let (ep, key) = (g("AETHERIA_LLM_ENDPOINT")?, g("AETHERIA_LLM_API_KEY"));
        Some(Self::new(ep, model, key))
    }
    fn post(&self, body: &[u8]) -> Result<(Value, usize), VerifyError> {
        let rest = self.endpoint.trim().strip_prefix("http://").unwrap_or("");
        let (host, p) = rest.split_once('/').unwrap_or((rest, ""));
        if rest.is_empty() || host.is_empty() {
            return Err(VerifyError::InvalidArgs("Bad http:// URL".into()));
        }
        let hp = format!("{host}{}", if host.contains(':') { "" } else { ":80" });
        let dflt = "v1/chat/completions";
        let path = if p.is_empty() { dflt } else { p };
        let mut addrs = hp.to_socket_addrs().map_err(pf)?;
        let addr = addrs.next().ok_or_else(|| pf("No addr"))?;
        let mut s = TcpStream::connect_timeout(&addr, self.timeout).map_err(pf)?;
        let to = Some(self.timeout);
        let _ = (s.set_read_timeout(to), s.set_write_timeout(to));
        let k_opt = self.api_key.as_deref();
        let auth = k_opt.map_or_else(String::new, |k| format!("Authorization: Bearer {k}\r\n"));
        write!(s, "POST /{path} HTTP/1.1\r\nHost: {hp}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{auth}\r\n", body.len()).map_err(pf)?;
        s.write_all(body).map_err(pf)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(pf)?;
        let pos = raw.windows(4).position(|w| w == b"\r\n\r\n");
        let sep = pos.ok_or_else(|| pf("Bad header"))?;
        let h = std::str::from_utf8(&raw[..sep]).map_err(pf)?;
        let s1 = h.split_whitespace().nth(1);
        let code: u16 = s1.and_then(|x| x.parse().ok()).unwrap_or(0);
        if !(200..300).contains(&code) {
            return Err(pf(format!("HTTP {code}")));
        }
        let rb = &raw[sep + 4..];
        Ok((serde_json::from_slice(rb).map_err(jf)?, rb.len()))
    }
}

impl McpAgentDriver for HttpLlmDriver {
    fn next_action(
        &mut self,
        task: &McpEvalTask,
        tools: &[Value],
        hist: &[McpTurnRecord],
    ) -> Result<McpAgentDecision, VerifyError> {
        let role = |r, c| json!({"role": r, "content": c});
        let mut msgs = vec![role("system", "MCP agent."), role("user", &task.prompt)];
        for t in hist {
            msgs.push(role("assistant", &t.tool_name));
            msgs.push(role("user", &t.response_summary));
        }
        let fns: Vec<Value> = tools.iter().filter_map(|t| Some(json!({"type":"function","function":{"name":t["name"].as_str()?,"parameters":t["inputSchema"]}}))).collect();
        let req = json!({"model":self.model,"temperature":0.0,"messages":msgs,"tools":fns});
        let body = serde_json::to_vec(&req).map_err(jf)?;
        let (jb, rb_len) = self.post(&body)?;
        let tok = |k: &str, n: usize| jb["usage"][k].as_u64().unwrap_or_else(|| est(n));
        let pt = tok("prompt_tokens", body.len());
        let ct = tok("completion_tokens", rb_len);
        let msg = &jb["choices"][0]["message"];
        if msg.is_null() {
            return Err(jf("Missing message"));
        }
        let tc = &msg["tool_calls"][0]["function"];
        if let Some(name) = tc["name"].as_str() {
            let av = &tc["arguments"];
            let arguments = match av.as_str() {
                Some(st) => serde_json::from_str(st).map_err(jf)?,
                None if av.is_null() => json!({}),
                None => av.clone(),
            };
            return Ok(McpAgentDecision::CallTool {
                tool_name: name.into(),
                arguments,
                prompt_tokens: pt,
                completion_tokens: ct,
            });
        }
        let summary = msg["content"].as_str().unwrap_or("Completed").to_string();
        let passed = !summary.to_ascii_lowercase().contains("fail");
        Ok(McpAgentDecision::Finish {
            passed,
            summary,
            prompt_tokens: pt,
            completion_tokens: ct,
        })
    }
}

/// Harness spawning `<aetheria_bin> mcp --stdio` and executing multi-turn agent evals.
#[derive(Clone, Debug)]
pub struct McpAgentEvalHarness {
    config: McpEvalConfig,
    live_endpoint_used: bool,
}

impl McpAgentEvalHarness {
    /// Creates a new [`McpAgentEvalHarness`] for `config`.
    #[must_use]
    pub fn new(config: McpEvalConfig) -> Self {
        Self {
            config,
            live_endpoint_used: false,
        }
    }
    /// Marks whether the run uses a live HTTP LLM endpoint.
    #[must_use]
    pub const fn with_live_endpoint_used(mut self, used: bool) -> Self {
        self.live_endpoint_used = used;
        self
    }
    /// Evaluates all `tasks` sequentially and aggregates an [`McpEvalReport`].
    pub fn run(
        &self,
        tasks: &[McpEvalTask],
        driver: &mut dyn McpAgentDriver,
    ) -> Result<McpEvalReport, VerifyError> {
        let mut res = Vec::with_capacity(tasks.len());
        for t in tasks {
            res.push(self.run_task(t, driver)?);
        }
        Ok(McpEvalReport::from_tasks(res, self.live_endpoint_used))
    }
    /// Evaluates a single [`McpEvalTask`] with up to `config.max_attempts_per_task` attempts.
    pub fn run_task(
        &self,
        task: &McpEvalTask,
        driver: &mut dyn McpAgentDriver,
    ) -> Result<McpEvalTaskResult, VerifyError> {
        let start = Instant::now();
        let (mut turns, mut pt, mut ct) = (Vec::new(), 0u64, 0u64);
        let (mut p1, mut passed, mut attempts, mut error) = (false, false, 0usize, None);
        for att in 1..=self.config.max_attempts_per_task.max(1) {
            attempts = att;
            let (mut sess, tools) = McpStdioSession::connect(&self.config.aetheria_bin)?;
            let base = turns.len();
            let mut att_err = Some(format!("Exceeded max_turns ({})", task.max_turns.max(1)));
            for _ in 0..task.max_turns.max(1) {
                match driver.next_action(task, &tools, &turns[base..])? {
                    McpAgentDecision::Finish {
                        passed: ok,
                        summary,
                        prompt_tokens: a,
                        completion_tokens: b,
                    } => {
                        (pt, ct) = (pt + a, ct + b);
                        let mt = miss_tool(task, &turns[base..]);
                        att_err = if ok { mt } else { Some(summary) };
                        break;
                    }
                    McpAgentDecision::CallTool {
                        tool_name,
                        arguments,
                        prompt_tokens: a,
                        completion_tokens: b,
                    } => {
                        (pt, ct) = (pt + a, ct + b);
                        let (is_error, response_summary) = sess.call(&tool_name, &arguments)?;
                        turns.push(McpTurnRecord {
                            turn: turns.len(),
                            tool_name,
                            arguments,
                            is_error,
                            response_summary,
                            prompt_tokens: a,
                            completion_tokens: b,
                        });
                    }
                }
            }
            if att_err.is_none() {
                (p1, passed, error) = (att == 1, true, None);
                break;
            }
            error = att_err;
        }
        Ok(McpEvalTaskResult {
            task_id: task.task_id.clone(),
            prompt: task.prompt.clone(),
            passed_first_try: p1,
            passed,
            attempts,
            retries: attempts.saturating_sub(1),
            tool_calls: turns.len(),
            prompt_tokens: pt,
            completion_tokens: ct,
            total_tokens: pt + ct,
            wall_ms: aetheria_math::canonicalize_f64(start.elapsed().as_secs_f64() * 1000.0),
            error,
            turns,
        })
    }
}

/// Runs `tasks` using [`McpAgentEvalHarness`] and `driver`.
pub fn run_mcp_agent_eval(
    config: &McpEvalConfig,
    tasks: &[McpEvalTask],
    driver: &mut dyn McpAgentDriver,
) -> Result<McpEvalReport, VerifyError> {
    McpAgentEvalHarness::new(config.clone()).run(tasks, driver)
}

/// Runs the default 4-task MCP agent eval suite against `aetheria_bin`.
pub fn run_default_mcp_eval(
    aetheria_bin: &Path,
    project_dir: &Path,
) -> Result<McpEvalReport, VerifyError> {
    let cfg = McpEvalConfig::new(aetheria_bin, project_dir);
    let tasks = default_mcp_eval_tasks(project_dir);
    let mut h = McpAgentEvalHarness::new(cfg);
    if let Some(mut live) = HttpLlmDriver::from_env() {
        h.live_endpoint_used = true;
        return h.run(&tasks, &mut live);
    }
    h.run(&tasks, &mut ScriptedDeterministicDriver::new(project_dir))
}

struct McpStdioSession {
    child: Child,
    stdin: Option<ChildStdin>,
    reader: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpStdioSession {
    fn connect(bin: &Path) -> Result<(Self, Vec<Value>), VerifyError> {
        let (mut cmd, pip) = (Command::new(bin), Stdio::piped);
        cmd.args(["mcp", "--stdio"])
            .stdin(pip())
            .stdout(pip())
            .stderr(pip());
        let mut child = cmd.spawn().map_err(pf)?;
        let stdin = child.stdin.take().ok_or_else(|| pf("No stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| pf("No stdout"))?;
        let mut s = Self {
            child,
            stdin: Some(stdin),
            reader: BufReader::new(stdout),
            next_id: 1,
        };
        let init_p = json!({"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"aetheria-mcp-eval","version":"0.1.0"}});
        let init = s.req("initialize", init_p)?;
        s.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        let list = s.req("tools/list", json!({}))?;
        if let Some(e) = init.get("error").or_else(|| list.get("error")) {
            return Err(pf(e));
        }
        let arr = list["result"]["tools"].as_array();
        Ok((s, arr.cloned().unwrap_or_default()))
    }
    fn send(&mut self, msg: &Value) -> Result<(), VerifyError> {
        let stdin = self.stdin.as_mut().ok_or_else(|| pf("Stdin closed"))?;
        writeln!(stdin, "{msg}")
            .and_then(|()| stdin.flush())
            .map_err(pf)
    }
    fn req(&mut self, method: &str, params: Value) -> Result<Value, VerifyError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        for line in self.reader.by_ref().lines() {
            let l = line.map_err(pf)?;
            if !l.trim().is_empty() {
                return serde_json::from_str(l.trim()).map_err(jf);
            }
        }
        Err(pf("MCP EOF"))
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<(bool, String), VerifyError> {
        let resp = self.req("tools/call", json!({"name": name, "arguments": args}))?;
        if let Some(err) = resp.get("error") {
            return Ok((true, err.to_string()));
        }
        let res = &resp["result"];
        let sc = res.get("structuredContent").map(ToString::to_string);
        let tx = res["content"][0]["text"].as_str().map(ToOwned::to_owned);
        let mut text = sc.or(tx).unwrap_or_else(|| res.to_string());
        if text.len() > 8192 {
            text.truncate(text.floor_char_boundary(8192));
            text.push_str("...");
        }
        Ok((res["isError"].as_bool().unwrap_or(false), text))
    }
}

impl Drop for McpStdioSession {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = (self.child.kill(), self.child.wait());
    }
}

fn load_args(dir: &Path) -> Value {
    if dir.join("game.toml").is_file()
        && let Ok(f) = crate::feel::load_project_toml_files(dir)
    {
        return json!({"project_path": dir.display().to_string(), "files": f});
    }
    json!({"project_path": "embedded://blueprint"})
}

fn miss_tool(task: &McpEvalTask, turns: &[McpTurnRecord]) -> Option<String> {
    let sub = task.expected_tool_substring.as_deref()?;
    let norm = sub.replace('.', "_");
    let m = |t: &McpTurnRecord| {
        !t.is_error && (t.tool_name.contains(sub) || t.tool_name.replace('.', "_").contains(&norm))
    };
    (!turns.iter().any(m)).then(|| format!("No tool matched `{sub}`"))
}

fn hist_ptr(hist: &[McpTurnRecord], ptr: &str) -> Option<Value> {
    let mut it = hist.iter().rev().filter(|r| !r.is_error);
    it.find_map(|r| {
        serde_json::from_str::<Value>(&r.response_summary)
            .ok()?
            .pointer(ptr)
            .cloned()
    })
}
fn est(n: usize) -> u64 {
    (n as u64).div_ceil(4).max(1)
}
fn pf(e: impl std::fmt::Display) -> VerifyError {
    VerifyError::PlaytestFailed(e.to_string())
}
fn jf(e: impl std::fmt::Display) -> VerifyError {
    VerifyError::Json(e.to_string())
}
