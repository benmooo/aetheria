use std::path::PathBuf;
use std::process::ExitCode;

use aetheria_protocol::{CapabilitySet, EMBEDDED_BLUEPRINT_URI, ProtocolError, SessionManager};
use aetheria_verify::{
    HttpLlmDriver, McpAgentEvalHarness, McpEvalConfig, ScriptedDeterministicDriver,
    default_mcp_eval_tasks, run_default_mcp_eval, run_mcp_agent_eval,
};
use serde_json::{Value, json};

use crate::slice::{SliceExportArgs, export_slice_bundle};
use crate::transport::StdoutFrameWriter;

use super::args::{
    AssetCommand, AudioCommand, BenchCommand, NetCommand, QaCommand, SliceCommand, StudioCommand,
    TopCommand, UiCommand,
};
use super::dispatch_core::{emit_error, exit_code_from_protocol, run_direct};

pub(super) fn dispatch_ext_command(
    sessions: &mut SessionManager,
    caps: &CapabilitySet,
    project: &str,
    json_mode: bool,
    command: TopCommand,
) -> ExitCode {
    match command {
        TopCommand::Slice { command } => match command {
            SliceCommand::Export {
                output,
                level,
                seed,
                wasm,
            } => {
                let args = SliceExportArgs {
                    output_dir: output,
                    project: project.to_string(),
                    level_id: level,
                    seed,
                    wasm_path: wasm,
                };
                match export_slice_bundle(sessions, caps, &args) {
                    Ok(report) => {
                        let mut writer = StdoutFrameWriter::stdout();
                        let res = json!({
                            "output_dir": report.output_dir.display().to_string(),
                            "manifest": report.manifest,
                        });
                        let write_res = if json_mode {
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
                        emit_error(json_mode, &err);
                        exit_code_from_protocol(err.cli_exit_code)
                    }
                }
            }
            SliceCommand::Compare { args } => run_direct(
                sessions,
                caps,
                project,
                json_mode,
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
                    sessions,
                    caps,
                    project,
                    json_mode,
                    "studio.audit_worktree",
                    &raw,
                )
            }
        },
        TopCommand::Audio { command } => match command {
            AudioCommand::Inspect {
                table,
                table_toml,
                manifest_toml,
                dry_run,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    if let Some(v) = table {
                        obj.insert("table_path".to_string(), Value::String(v));
                    }
                    if let Some(v) = table_toml {
                        obj.insert("table_toml".to_string(), Value::String(v));
                    }
                    if let Some(v) = manifest_toml {
                        obj.insert("manifest_toml".to_string(), Value::String(v));
                    }
                    if dry_run {
                        obj.insert("dry_run".to_string(), Value::Bool(true));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "audio.inspect", &raw)
            }
        },
        TopCommand::Ui { command } => match command {
            UiCommand::Validate {
                screen,
                ui_dir,
                screen_toml,
                locale_toml,
                locale,
                viewport_w,
                viewport_h,
                context_json,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    if let Some(v) = screen {
                        obj.insert("screen_path".to_string(), Value::String(v));
                    }
                    if let Some(v) = ui_dir {
                        obj.insert("ui_dir".to_string(), Value::String(v));
                    }
                    if let Some(v) = screen_toml {
                        obj.insert("screen_toml".to_string(), Value::String(v));
                    }
                    if let Some(v) = locale_toml {
                        obj.insert("locale_toml".to_string(), Value::String(v));
                    }
                    if let Some(v) = locale {
                        obj.insert("locale_path".to_string(), Value::String(v));
                    }
                    if let Some(v) = viewport_w {
                        obj.insert("viewport_w".to_string(), Value::from(v));
                    }
                    if let Some(v) = viewport_h {
                        obj.insert("viewport_h".to_string(), Value::from(v));
                    }
                    if let Some(v) = context_json {
                        obj.insert("context_json".to_string(), Value::String(v));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "ui.validate", &raw)
            }
        },
        TopCommand::Asset { command } => match command {
            AssetCommand::Ingest {
                input,
                file,
                mode,
                dither,
                normal_mode,
                no_normals,
                cell_w,
                cell_h,
                audio_norm,
                dry_run,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    if let Some(v) = input {
                        obj.insert("input_dir".to_string(), Value::String(v));
                    }
                    if !file.is_empty() {
                        obj.insert("input_paths".to_string(), json!(file));
                    }
                    if let Some(v) = mode {
                        obj.insert("mode".to_string(), Value::String(v));
                    }
                    if let Some(v) = dither {
                        obj.insert("dither".to_string(), Value::String(v));
                    }
                    if let Some(v) = normal_mode {
                        obj.insert("normal_mode".to_string(), Value::String(v));
                    }
                    if no_normals {
                        obj.insert("generate_normals".to_string(), Value::Bool(false));
                    }
                    if let Some(v) = cell_w {
                        obj.insert("cell_w".to_string(), Value::from(v));
                    }
                    if let Some(v) = cell_h {
                        obj.insert("cell_h".to_string(), Value::from(v));
                    }
                    if let Some(v) = audio_norm {
                        obj.insert("audio_norm_mode".to_string(), Value::String(v));
                    }
                    if dry_run {
                        obj.insert("dry_run".to_string(), Value::Bool(true));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "asset.ingest", &raw)
            }
        },
        TopCommand::Bench { command } => match command {
            BenchCommand::Agent {
                list,
                task,
                suite,
                suite_dir,
                fixture,
                overlay,
                baseline,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    if list {
                        obj.insert("list".to_string(), Value::Bool(true));
                    }
                    if let Some(v) = task {
                        obj.insert("task_id".to_string(), Value::String(v));
                    }
                    if suite {
                        obj.insert("suite".to_string(), Value::Bool(true));
                    }
                    if let Some(v) = suite_dir {
                        obj.insert("suite_dir".to_string(), Value::String(v));
                    }
                    if fixture {
                        obj.insert("use_reference".to_string(), Value::Bool(false));
                    }
                    if let Some(v) = overlay {
                        obj.insert("overlay_dir".to_string(), Value::String(v));
                    }
                    if baseline {
                        obj.insert("include_baseline".to_string(), Value::Bool(true));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "bench.agent", &raw)
            }
            BenchCommand::McpEval {
                bin,
                max_attempts,
                args,
            } => run_bench_mcp_eval(project, json_mode, bin, max_attempts, &args.params),
        },
        TopCommand::Net { command } => match command {
            NetCommand::Session {
                action,
                session_id,
                players,
                seed,
                level,
                profile,
                ticks,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    obj.insert("action".to_string(), Value::String(action));
                    if let Some(v) = session_id {
                        obj.insert("session_id".to_string(), Value::String(v));
                    }
                    if let Some(v) = players {
                        obj.insert("num_players".to_string(), Value::from(v));
                    }
                    if let Some(v) = seed {
                        obj.insert("seed".to_string(), Value::from(v));
                    }
                    if let Some(v) = level {
                        obj.insert("level_id".to_string(), Value::String(v));
                    }
                    if let Some(v) = profile {
                        obj.insert("profile".to_string(), Value::String(v));
                    }
                    if let Some(v) = ticks {
                        obj.insert("ticks".to_string(), Value::from(v));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "net.session", &raw)
            }
        },
        TopCommand::Build {
            target,
            profile,
            out,
            wasm,
            max_gzip_bytes,
            args,
        } => {
            let mut params: Value = match serde_json::from_str(&args.params) {
                Ok(v) => v,
                Err(err) => {
                    let proto =
                        ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                    emit_error(json_mode, &proto);
                    return exit_code_from_protocol(proto.cli_exit_code);
                }
            };
            if let Some(obj) = params.as_object_mut() {
                obj.insert("target".to_string(), Value::String(target));
                obj.insert("profile".to_string(), Value::String(profile));
                obj.insert("out_dir".to_string(), Value::String(out));
                if let Some(v) = wasm {
                    obj.insert("wasm_path".to_string(), Value::String(v));
                }
                if let Some(v) = max_gzip_bytes {
                    obj.insert("max_runtime_gzip_bytes".to_string(), Value::from(v));
                }
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(sessions, caps, project, json_mode, "build.package", &raw)
        }
        TopCommand::Profile {
            level,
            seed,
            ticks,
            render_frames,
            out,
            summary_out,
            args,
        } => {
            let mut params: Value = match serde_json::from_str(&args.params) {
                Ok(v) => v,
                Err(err) => {
                    let proto =
                        ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                    emit_error(json_mode, &proto);
                    return exit_code_from_protocol(proto.cli_exit_code);
                }
            };
            if let Some(obj) = params.as_object_mut() {
                if let Some(v) = level {
                    obj.insert("level_id".to_string(), Value::String(v));
                }
                if let Some(v) = seed {
                    obj.insert("seed".to_string(), Value::from(v));
                }
                if let Some(v) = ticks {
                    obj.insert("ticks".to_string(), Value::from(v));
                }
                if let Some(v) = render_frames {
                    obj.insert("render_frames".to_string(), Value::from(v));
                }
                if let Some(v) = out {
                    obj.insert("out_trace".to_string(), Value::String(v));
                }
                if let Some(v) = summary_out {
                    obj.insert("out_summary".to_string(), Value::String(v));
                }
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(sessions, caps, project, json_mode, "profile.capture", &raw)
        }
        TopCommand::Qa { command } => match command {
            QaCommand::Audit {
                root,
                max_loc,
                args,
            } => {
                let mut params: Value = match serde_json::from_str(&args.params) {
                    Ok(v) => v,
                    Err(err) => {
                        let proto =
                            ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                        emit_error(json_mode, &proto);
                        return exit_code_from_protocol(proto.cli_exit_code);
                    }
                };
                if let Some(obj) = params.as_object_mut() {
                    if let Some(v) = root {
                        obj.insert("root_path".to_string(), Value::String(v));
                    }
                    if let Some(v) = max_loc {
                        obj.insert("max_loc".to_string(), Value::from(v));
                    }
                }
                let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
                run_direct(sessions, caps, project, json_mode, "qa.audit", &raw)
            }
        },
        _ => unreachable!("core commands handled in dispatch_core"),
    }
}

fn run_bench_mcp_eval(
    project: &str,
    json_mode: bool,
    bin: Option<PathBuf>,
    max_attempts: Option<usize>,
    raw_params: &str,
) -> ExitCode {
    let params: Value = match serde_json::from_str(raw_params) {
        Ok(v) => v,
        Err(err) => {
            let proto = ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
            emit_error(json_mode, &proto);
            return exit_code_from_protocol(proto.cli_exit_code);
        }
    };

    let aetheria_bin = match bin
        .or_else(|| params.get("bin").and_then(Value::as_str).map(PathBuf::from))
        .map(Ok)
        .unwrap_or_else(std::env::current_exe)
    {
        Ok(path) => path,
        Err(err) => {
            tracing::error!(error = %err, "failed to resolve current aetheria executable");
            return ExitCode::from(1);
        }
    };

    let project_dir = if project != EMBEDDED_BLUEPRINT_URI {
        PathBuf::from(project)
    } else if let Some(p) = params
        .get("project_path")
        .and_then(Value::as_str)
        .filter(|s| *s != EMBEDDED_BLUEPRINT_URI)
    {
        PathBuf::from(p)
    } else {
        PathBuf::from(".")
    };

    let resolved_attempts = max_attempts.or_else(|| {
        params
            .get("max_attempts")
            .and_then(Value::as_u64)
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
    });

    let report_res = match resolved_attempts {
        None => run_default_mcp_eval(&aetheria_bin, &project_dir),
        Some(attempts) => {
            let mut cfg = McpEvalConfig::new(&aetheria_bin, &project_dir);
            cfg.max_attempts_per_task = attempts.max(1);
            let tasks = default_mcp_eval_tasks(&project_dir);
            if let Some(mut live) = HttpLlmDriver::from_env() {
                McpAgentEvalHarness::new(cfg)
                    .with_live_endpoint_used(true)
                    .run(&tasks, &mut live)
            } else {
                run_mcp_agent_eval(
                    &cfg,
                    &tasks,
                    &mut ScriptedDeterministicDriver::new(&project_dir),
                )
            }
        }
    };

    let report = match report_res {
        Ok(r) => r,
        Err(err) => {
            tracing::error!(error = %err, "bench mcp-eval failed");
            return ExitCode::from(1);
        }
    };

    let payload = match serde_json::to_value(&report) {
        Ok(v) => v,
        Err(err) => {
            tracing::error!(error = %err, "failed serializing McpEvalReport");
            return ExitCode::from(1);
        }
    };

    let mut writer = StdoutFrameWriter::stdout();
    let write_res = if json_mode {
        writer.write_json_line(&payload)
    } else {
        writer.write_json_pretty(&payload)
    };
    match write_res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "failed writing mcp-eval report to stdout");
            ExitCode::from(1)
        }
    }
}
