use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use aetheria_protocol::{
    CapabilitySet, EMBEDDED_BLUEPRINT_URI, JsonRpcRequest, ProtocolError, SessionManager,
};
use clap::Parser;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::daemon::{DaemonConfig, run_daemon_with_watcher};
use crate::mcp::McpServer;
use crate::transport::{StdoutFrameWriter, init_tracing};
use crate::watcher::SpecWatcherConfig;

use super::args::{Cli, DEFAULT_SOCKET_PATH, TopCommand};
use super::dispatch_ext::dispatch_ext_command;

/// Parses `--capabilities` supporting `"all"`, `"read_only"`, or CSV scopes.
pub fn parse_capabilities(spec: &str) -> Result<CapabilitySet, ProtocolError> {
    match spec.trim() {
        "all" | "*" => Ok(CapabilitySet::all()),
        "read_only" | "readonly" => Ok(CapabilitySet::read_only()),
        other => CapabilitySet::parse_csv(other),
    }
}

pub(super) fn exit_code_from_protocol(code: i32) -> ExitCode {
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
            &format!("world.{}", action.replace('-', "_")),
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
        TopCommand::Verify {
            action,
            level,
            seed,
            seeds,
            max_ticks,
            ticks,
            players,
            profile,
            repro_dir,
            inject_desync_tick,
            args,
        } => {
            let mut params: Value = match serde_json::from_str(&args.params) {
                Ok(v) => v,
                Err(err) => {
                    let proto =
                        ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                    emit_error(cli.json, &proto);
                    return exit_code_from_protocol(proto.cli_exit_code);
                }
            };
            if let Some(obj) = params.as_object_mut() {
                if let Some(v) = level {
                    obj.insert("level_id".to_string(), Value::String(v));
                }
                if let Some(v) = seed {
                    let key = if action == "feel" {
                        "base_seed"
                    } else {
                        "seed"
                    };
                    obj.insert(key.to_string(), Value::from(v));
                }
                if let Some(v) = seeds {
                    obj.insert("seed_count".to_string(), Value::from(v));
                }
                if let Some(v) = max_ticks {
                    obj.insert("max_ticks".to_string(), Value::from(v));
                }
                if let Some(v) = ticks {
                    obj.insert("ticks".to_string(), Value::from(v));
                }
                if let Some(v) = players {
                    obj.insert("num_players".to_string(), Value::from(v));
                }
                if let Some(v) = profile {
                    obj.insert("profile".to_string(), Value::String(v));
                }
                if let Some(v) = repro_dir {
                    obj.insert("repro_dir".to_string(), Value::String(v));
                }
                if let Some(v) = inject_desync_tick {
                    obj.insert("inject_desync_tick".to_string(), Value::from(v));
                }
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(
                &mut sessions,
                &caps,
                &cli.project,
                cli.json,
                &format!("verify.{}", action.replace('-', "_")),
                &raw,
            )
        }
        TopCommand::Perceive { action, args } => run_direct(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            &format!("perceive.{action}"),
            &args.params,
        ),
        TopCommand::Pcg { command } => super::pcg_dispatch::dispatch_pcg_command(
            &mut sessions,
            &caps,
            &cli.project,
            cli.json,
            command,
        ),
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
            watch,
            watch_interval_ms,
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
            let watcher_cfg = watch.map(|watch_dir| SpecWatcherConfig {
                watch_dir,
                poll_interval_ms: watch_interval_ms,
            });
            run_daemon_blocking(
                socket_path,
                http_addr,
                allow_remote,
                idle_ttl,
                caps,
                sessions,
                watcher_cfg,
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
        other => dispatch_ext_command(&mut sessions, &caps, &cli.project, cli.json, other),
    }
}

/// Binary entrypoint invoked from `src/main.rs`.
pub fn run_main() -> ExitCode {
    let cli = Cli::parse();
    run_cli(cli)
}

pub(super) fn run_direct(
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

    if let Some(obj) = params.as_object_mut() {
        let needs_project = ((method == "world.load" || method == "spec.validate")
            && !obj.contains_key("files"))
            || (method == "audio.inspect"
                && default_project != EMBEDDED_BLUEPRINT_URI
                && !obj.contains_key("table_toml"))
            || ((method == "ui.validate" || method == "ui.inspect")
                && default_project != EMBEDDED_BLUEPRINT_URI
                && !obj.contains_key("screen_toml"))
            || (method == "asset.ingest"
                && default_project != EMBEDDED_BLUEPRINT_URI
                && !obj.contains_key("inline_files"))
            || method == "verify.feel"
            || method == "verify.net_fuzz"
            || method == "build.package"
            || method == "profile.capture";
        if needs_project && !obj.contains_key("project_path") {
            obj.insert(
                "project_path".to_string(),
                Value::String(default_project.to_string()),
            );
        }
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

pub(super) fn emit_error(json_mode: bool, err: &ProtocolError) {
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
    watcher: Option<SpecWatcherConfig>,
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
        run_daemon_with_watcher(
            DaemonConfig {
                socket_path,
                http_addr,
                allow_remote,
                idle_ttl_secs,
                caps,
            },
            watcher,
            sessions,
            shutdown_rx,
            None,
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
