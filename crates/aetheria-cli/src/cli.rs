//! `clap`-based CLI frontend driving [`aetheria_protocol::SessionManager`],
//! the `aetheriad` Unix domain socket daemon, and the clean-`stdio` MCP server.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use aetheria_protocol::{
    CapabilitySet, EMBEDDED_BLUEPRINT_URI, JsonRpcRequest, ProtocolError, SessionManager,
};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::daemon::{DaemonConfig, run_daemon};
use crate::mcp::McpServer;
use crate::slice::{SliceExportArgs, export_slice_bundle};
use crate::transport::{StdoutFrameWriter, init_tracing};

/// Default Unix domain socket path for `aetheriad`.
pub const DEFAULT_SOCKET_PATH: &str = ".aetheria/daemon.sock";

/// Default daemon idle TTL in seconds (`30` minutes).
pub const DEFAULT_IDLE_TTL_SECS: u64 = 1_800;

/// Root CLI arguments (`docs/specs/protocol-and-cli.md` §3).
#[derive(Parser, Debug)]
#[command(
    name = "aetheria",
    version,
    about = "AI-native deterministic game engine CLI, daemon, and MCP server"
)]
pub struct Cli {
    /// Project directory or `"embedded://blueprint"`.
    #[arg(long, global = true, default_value = EMBEDDED_BLUEPRINT_URI)]
    pub project: String,

    /// Emit strictly canonical JSON on stdout (zero logs/ANSI on stdout).
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress non-error tracing logs on stderr.
    #[arg(long, global = true)]
    pub quiet: bool,

    /// Capability scopes (`all`, `read_only`, or comma-separated `read,mutate,verify,export,admin`).
    #[arg(long, global = true, default_value = "all")]
    pub capabilities: String,

    /// Top-level command or namespace.
    #[command(subcommand)]
    pub command: TopCommand,
}

/// Optional JSON params argument shared by direct namespace commands.
#[derive(Args, Debug, Clone)]
pub struct ParamsArg {
    /// JSON object passed as RPC `params` (defaults to `{}`).
    #[arg(long, default_value = "{}")]
    pub params: String,
}

/// Top-level CLI commands.
#[derive(Subcommand, Debug)]
pub enum TopCommand {
    /// Session & Time-as-an-API commands (`world.*`).
    World {
        /// Subcommand name (`load`, `unload`, `status`, `step`, `run`, `rewind`, `diff`, `snapshot`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// ECS inspection & live patching (`entity.*`).
    Entity {
        /// Subcommand name (`spawn`, `despawn`, `query`, `inspect`, `patch_component`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Spec authoring & schema export (`spec.*`).
    Spec {
        /// Subcommand name (`validate`, `reload`, `schema`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Tier-2 script management (`script.*`).
    Script {
        /// Subcommand name (`list`, `reload`, `inspect`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Deterministic replay logs (`replay.*`).
    Replay {
        /// Subcommand name (`record`, `verify`, `inspect`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Invariants, reachability, synthetic QA, and minimization (`verify.*`).
    Verify {
        /// Subcommand name (`invariants`, `reachability`, `playtest`, `minimize`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Three-tier perception (`perceive.*`).
    Perceive {
        /// Subcommand name (`digest`, `frame`, `diff`).
        action: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Director deliverables & A/B comparison (`slice.*`).
    Slice {
        /// Slice subcommand (`export`, `compare`).
        #[command(subcommand)]
        command: SliceCommand,
    },
    /// Multi-agent studio worktree governance (`studio.*`).
    Studio {
        /// Studio subcommand (`audit-worktree`).
        #[command(subcommand)]
        command: StudioCommand,
    },
    /// Dispatch any dotted JSON-RPC method directly (`<namespace>.<command>`).
    Call {
        /// Dotted method name (e.g., `world.load`).
        method: String,
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Run persistent `aetheriad` JSON-RPC 2.0 daemon over a Unix socket and/or loopback HTTP.
    Daemon {
        /// Optional Unix domain socket path (defaults to `.aetheria/daemon.sock` when `--http` is omitted).
        #[arg(long)]
        socket: Option<PathBuf>,
        /// Optional loopback HTTP JSON-RPC 2.0 address (e.g., `127.0.0.1:7420`).
        #[arg(long)]
        http: Option<String>,
        /// Explicitly allow binding `--http` to a non-loopback address (ADR-0004 §5).
        #[arg(long)]
        allow_remote: bool,
        /// Idle shutdown TTL in seconds (`0` disables auto-shutdown).
        #[arg(long, default_value_t = DEFAULT_IDLE_TTL_SECS)]
        idle_ttl: u64,
    },
    /// Run clean-`stdio` MCP JSON-RPC 2.0 server.
    Mcp {
        /// Serve MCP over `stdin`/`stdout` (default transport).
        #[arg(long, default_value_t = true)]
        stdio: bool,
    },
}

/// Subcommands under `aetheria slice`.
#[derive(Subcommand, Debug)]
pub enum SliceCommand {
    /// Export a self-contained browser-runnable playable slice bundle.
    Export {
        /// Output directory for `index.html`, `manifest.json`, `replay.json`, and optional `.wasm`.
        #[arg(long)]
        output: PathBuf,
        /// Optional level identifier override.
        #[arg(long)]
        level: Option<String>,
        /// Optional deterministic seed override.
        #[arg(long)]
        seed: Option<u64>,
        /// Optional explicit path to `aetheria_wasm.wasm`.
        #[arg(long)]
        wasm: Option<PathBuf>,
    },
    /// Compare two loaded world sessions (`slice.compare`).
    Compare {
        /// JSON parameters object.
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria studio`.
#[derive(Subcommand, Debug)]
pub enum StudioCommand {
    /// Audit changed files against multi-agent Git worktree role contracts.
    AuditWorktree {
        /// Agent role (`systems`, `level_design`, `balance`, or `qa`).
        #[arg(long)]
        role: String,
        /// Comma-separated list of changed relative file paths.
        #[arg(long)]
        files: String,
    },
}

/// Parses `--capabilities` supporting `"all"`, `"read_only"`, or CSV scopes.
pub fn parse_capabilities(spec: &str) -> Result<CapabilitySet, ProtocolError> {
    match spec.trim() {
        "all" | "*" => Ok(CapabilitySet::all()),
        "read_only" | "readonly" => Ok(CapabilitySet::read_only()),
        other => CapabilitySet::parse_csv(other),
    }
}

fn exit_code_from_protocol(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// Executes the parsed CLI and returns the canonical process exit code (`0..=5`).
pub fn run_cli(cli: Cli) -> ExitCode {
    init_tracing(cli.quiet);

    let caps = match parse_capabilities(&cli.capabilities) {
        Ok(c) => c,
        Err(err) => {
            emit_error(cli.json, &err);
            return exit_code_from_protocol(err.cli_exit_code);
        }
    };

    let mut sessions = SessionManager::new();
    match cli.command {
        TopCommand::World { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("world.{action}"),
            &args.params,
        ),
        TopCommand::Entity { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("entity.{action}"),
            &args.params,
        ),
        TopCommand::Spec { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("spec.{action}"),
            &args.params,
        ),
        TopCommand::Script { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("script.{action}"),
            &args.params,
        ),
        TopCommand::Replay { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("replay.{action}"),
            &args.params,
        ),
        TopCommand::Verify { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("verify.{action}"),
            &args.params,
        ),
        TopCommand::Perceive { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("perceive.{action}"),
            &args.params,
        ),
        TopCommand::Slice { command } => match command {
            SliceCommand::Export {
                output,
                level,
                seed,
                wasm,
            } => {
                let args = SliceExportArgs {
                    output_dir: output,
                    project: cli.project,
                    level_id: level,
                    seed,
                    wasm_path: wasm,
                };
                match export_slice_bundle(&mut sessions, &caps, &args) {
                    Ok(report) => {
                        let mut writer = StdoutFrameWriter::stdout();
                        let res = json!({
                            "output_dir": report.output_dir.display().to_string(),
                            "manifest": report.manifest,
                        });
                        let write_res = if cli.json {
                            writer.write_json_line(&res)
                        } else {
                            writer.write_json_pretty(&res)
                        };
                        match write_res {
                            Ok(()) => ExitCode::SUCCESS,
                            Err(err) => {
                                tracing::error!(error = %err, "failed writing slice export output");
                                ExitCode::from(1)
                            }
                        }
                    }
                    Err(err) => {
                        emit_error(cli.json, &err);
                        exit_code_from_protocol(err.cli_exit_code)
                    }
                }
            }
            SliceCommand::Compare { args } => run_direct(
                &mut sessions,
                &caps,
                &cli.project,
                cli.json,
                "slice.compare",
                &args.params,
            ),
        },
        TopCommand::Studio { command } => match command {
            StudioCommand::AuditWorktree { role, files } => {
                let changed_files: Vec<String> = files
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
                let params = json!({
                    "role": role,
                    "changed_files": changed_files,
                });
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "studio.audit_worktree",
                    &raw,
                )
            }
        },
        TopCommand::Call { method, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &method,
            &args.params,
        ),
        TopCommand::Daemon {
            socket,
            http,
            allow_remote,
            idle_ttl,
        } => {
            let http_addr = match http {
                Some(raw) => match raw.parse::<SocketAddr>() {
                    Ok(addr) => Some(addr),
                    Err(err) => {
                        let proto = ProtocolError::invalid_params(format!(
                            "Invalid --http socket address `{raw}`: {err}"
                        ));
                        emit_error(cli.json, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                },
                None => None,
            };
            let socket_path = if socket.is_none() && http_addr.is_none() {
                Some(PathBuf::from(DEFAULT_SOCKET_PATH))
            } else {
                socket
            };
            run_daemon_blocking(
                socket_path,
                http_addr,
                allow_remote,
                idle_ttl,
                caps,
                sessions,
            )
        }
        TopCommand::Mcp { stdio: _ } => {
            let mut server = McpServer::new(sessions, caps, cli.project);
            let stdin = io::stdin();
            let stdout = io::stdout();
            match server.serve_stdio(stdin.lock(), stdout.lock()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    tracing::error!(error = %err, "MCP stdio loop failed");
                    ExitCode::from(1)
                }
            }
        }
    }
}

/// Binary entrypoint invoked from `src/main.rs`.
pub fn run_main() -> ExitCode {
    let cli = Cli::parse();
    run_cli(cli)
}

fn run_direct(
    sessions: &mut SessionManager,
    caps: &CapabilitySet,
    default_project: &str,
    json_mode: bool,
    method: &str,
    raw_params: &str,
) -> ExitCode {
    let mut params: Value = match serde_json::from_str(raw_params) {
        Ok(v) => v,
        Err(err) => {
            let proto = ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
            emit_error(json_mode, &proto);
            return exit_code_from_protocol(proto.cli_exit_code);
        }
    };

    if (method == "world.load" || method == "spec.validate")
        && let Some(obj) = params.as_object_mut()
        && !obj.contains_key("project_path")
        && !obj.contains_key("files")
    {
        obj.insert(
            "project_path".to_string(),
            Value::String(default_project.to_string()),
        );
    }

    let req = JsonRpcRequest::new(json!(1), method, params);
    let resp = sessions.dispatch(&req, caps);
    let mut writer = StdoutFrameWriter::stdout();

    if let Some(err) = resp.error {
        emit_error(json_mode, &err.data);
        return exit_code_from_protocol(err.data.cli_exit_code);
    }

    let result = resp.result.unwrap_or(Value::Null);
    let write_res = if json_mode {
        writer.write_json_line(&result)
    } else {
        writer.write_json_pretty(&result)
    };
    match write_res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "failed writing command output to stdout");
            ExitCode::from(1)
        }
    }
}

fn emit_error(json_mode: bool, err: &ProtocolError) {
    if json_mode {
        let mut writer = StdoutFrameWriter::stdout();
        let payload = serde_json::to_value(err).unwrap_or_else(|_| {
            json!({
                "code": err.code,
                "message": err.message,
                "cli_exit_code": err.cli_exit_code,
            })
        });
        let _ = writer.write_json_line(&payload);
    } else {
        tracing::error!(
            code = ?err.code,
            exit_code = err.cli_exit_code,
            "{}",
            err.message
        );
    }
}

fn run_daemon_blocking(
    socket_path: Option<PathBuf>,
    http_addr: Option<SocketAddr>,
    allow_remote: bool,
    idle_ttl_secs: u64,
    caps: CapabilitySet,
    sessions: SessionManager,
) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            tracing::error!(error = %err, "failed to initialize tokio runtime");
            return ExitCode::from(1);
        }
    };

    let res = runtime.block_on(async move {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = shutdown_tx.send(true);
        });
        run_daemon(
            DaemonConfig {
                socket_path,
                http_addr,
                allow_remote,
                idle_ttl_secs,
                caps,
            },
            sessions,
            shutdown_rx,
            None,
        )
        .await
    });

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "daemon terminated with error");
            ExitCode::from(1)
        }
    }
}
