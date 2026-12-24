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
    /// Invariants, reachability, synthetic QA, minimization, feel, and net fuzz (`verify.*`).
    Verify {
        /// Subcommand name (`invariants`, `reachability`, `playtest`, `minimize`, `feel`, `net_fuzz`).
        action: String,
        /// Optional level ID override (used by `verify feel` / `verify net_fuzz`).
        #[arg(long)]
        level: Option<String>,
        /// Optional deterministic seed override.
        #[arg(long)]
        seed: Option<u64>,
        /// Optional seed count (used by `verify feel`).
        #[arg(long)]
        seeds: Option<u32>,
        /// Optional max ticks per seed (used by `verify feel`).
        #[arg(long)]
        max_ticks: Option<u64>,
        /// Optional ticks per peer (used by `verify net_fuzz`).
        #[arg(long)]
        ticks: Option<u64>,
        /// Optional player count `2..=4` (used by `verify net_fuzz`).
        #[arg(long)]
        players: Option<u8>,
        /// Optional fault profile preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`).
        #[arg(long)]
        profile: Option<String>,
        /// Optional output directory for `.netrepro.json` bundles (used by `verify net_fuzz`).
        #[arg(long)]
        repro_dir: Option<String>,
        /// Optional synthetic 1-bit desync injection tick for self-testing `verify net_fuzz`.
        #[arg(long)]
        inject_desync_tick: Option<u64>,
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
    /// Audio table validation and dry-run inspection (`audio.*`).
    Audio {
        /// Audio subcommand (`inspect`).
        #[command(subcommand)]
        command: AudioCommand,
    },
    /// Declarative UI layout, i18n, and occlusion validation (`ui.*`).
    Ui {
        /// UI subcommand (`validate`).
        #[command(subcommand)]
        command: UiCommand,
    },
    /// Deterministic PNG/WAV asset ingestion (`asset.*`).
    Asset {
        /// Asset subcommand (`ingest`).
        #[command(subcommand)]
        command: AssetCommand,
    },
    /// E2E agent iteration benchmark (`bench.*`).
    Bench {
        /// Bench subcommand (`agent`).
        #[command(subcommand)]
        command: BenchCommand,
    },
    /// Local multi-peer rollback networking (`net.*`).
    Net {
        /// Net subcommand (`session`).
        #[command(subcommand)]
        command: NetCommand,
    },
    /// Clean release packaging and WASM size budget verification (`build.package`).
    Build {
        /// Target platform (`web`, `macos`, `linux`, `windows`).
        #[arg(long, default_value = "web")]
        target: String,
        /// Build profile (`release` or `dev`).
        #[arg(long, default_value = "release")]
        profile: String,
        /// Output directory for packaged bundle and `release_manifest.json`.
        #[arg(long)]
        out: String,
        /// Optional explicit path to runtime `.wasm` binary.
        #[arg(long)]
        wasm: Option<String>,
        /// Optional override for gzipped runtime WASM byte budget (default `2621440` = 2.5 MiB).
        #[arg(long)]
        max_gzip_bytes: Option<u64>,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
    /// Opt-in sim/render flamegraph profiler exporting `*.trace.json` (`profile.capture`).
    Profile {
        /// Optional level ID override.
        #[arg(long)]
        level: Option<String>,
        /// Optional deterministic seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Simulation ticks to profile.
        #[arg(long)]
        ticks: Option<u64>,
        /// Render frames to profile.
        #[arg(long)]
        render_frames: Option<u32>,
        /// Optional output path for Chrome Trace Event Format `*.trace.json`.
        #[arg(long)]
        out: Option<String>,
        /// Optional output path for JSON percentile summary.
        #[arg(long)]
        summary_out: Option<String>,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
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

/// Subcommands under `aetheria audio`.
#[derive(Subcommand, Debug)]
pub enum AudioCommand {
    /// Validate `tables/audio.toml`, asset refs, buses, voice caps, and optional dry-run log.
    Inspect {
        /// Optional relative audio table path inside `--project` (defaults to `tables/audio.toml`).
        #[arg(long)]
        table: Option<String>,
        /// Optional inline `tables/audio.toml` content.
        #[arg(long)]
        table_toml: Option<String>,
        /// Optional inline `assets/manifest.toml` content.
        #[arg(long)]
        manifest_toml: Option<String>,
        /// Run deterministic dry-run cue dispatch through `NullAudioBackend`.
        #[arg(long)]
        dry_run: bool,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria ui`.
#[derive(Subcommand, Debug)]
pub enum UiCommand {
    /// Validate `ui/*.toml` layout bounds, i18n keys, focus graph, and safe-zone occlusion.
    Validate {
        /// Optional relative path to a single UI screen TOML inside `--project`.
        #[arg(long)]
        screen: Option<String>,
        /// Optional relative directory inside `--project` containing `*.toml` UI screens.
        #[arg(long)]
        ui_dir: Option<String>,
        /// Optional inline `ui/*.toml` screen content.
        #[arg(long)]
        screen_toml: Option<String>,
        /// Optional inline primary locale TOML content.
        #[arg(long)]
        locale_toml: Option<String>,
        /// Optional relative path to primary locale TOML inside `--project`.
        #[arg(long)]
        locale: Option<String>,
        /// Optional viewport width in pixels.
        #[arg(long)]
        viewport_w: Option<u32>,
        /// Optional viewport height in pixels.
        #[arg(long)]
        viewport_h: Option<u32>,
        /// Optional serialized JSON data context string for dynamic bindings.
        #[arg(long)]
        context_json: Option<String>,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria asset`.
#[derive(Subcommand, Debug)]
pub enum AssetCommand {
    /// Run deterministic PNG/WAV ingestion pipeline and update `assets/manifest.toml`.
    Ingest {
        /// Optional project-relative input directory to scan for PNG/WAV files.
        #[arg(long)]
        input: Option<String>,
        /// Explicit project-relative PNG/WAV file paths to ingest.
        #[arg(long)]
        file: Vec<String>,
        /// Palette mode (`report` or `quantize`).
        #[arg(long)]
        mode: Option<String>,
        /// Dithering kernel for `quantize` mode (`none` or `bayer4x4`).
        #[arg(long)]
        dither: Option<String>,
        /// Normal-map heightfield mode (`luminance`, `alpha-bevel`, or `hybrid`).
        #[arg(long)]
        normal_mode: Option<String>,
        /// Disable Sobel 2D normal-map synthesis.
        #[arg(long)]
        no_normals: bool,
        /// Optional sprite cell width in pixels.
        #[arg(long)]
        cell_w: Option<u32>,
        /// Optional sprite cell height in pixels.
        #[arg(long)]
        cell_h: Option<u32>,
        /// WAV loudness normalization mode (`none`, `peak`, or `rms`).
        #[arg(long)]
        audio_norm: Option<String>,
        /// Compute outputs without writing to disk.
        #[arg(long)]
        dry_run: bool,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria bench`.
#[derive(Subcommand, Debug)]
pub enum BenchCommand {
    /// List or run the 12-task E2E agent iteration benchmark suite.
    Agent {
        /// List and validate all task manifests without running oracles.
        #[arg(long)]
        list: bool,
        /// Evaluate a single benchmark task by ID.
        #[arg(long)]
        task: Option<String>,
        /// Evaluate the entire benchmark suite.
        #[arg(long)]
        suite: bool,
        /// Override benchmark suite directory (default `benchmarks/agent_tasks`).
        #[arg(long)]
        suite_dir: Option<String>,
        /// Run against starting `fixture/` instead of `reference/` overlay.
        #[arg(long)]
        fixture: bool,
        /// Optional overlay directory for single-task grading.
        #[arg(long)]
        overlay: Option<String>,
        /// Include committed `baseline.json` report when present.
        #[arg(long)]
        baseline: bool,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria net`.
#[derive(Subcommand, Debug)]
pub enum NetCommand {
    /// Start, step, inspect, or tear down a local multi-peer `RollbackSession`.
    Session {
        /// Session action (`start`, `step`, `inspect`, `teardown`).
        action: String,
        /// Session identifier (for `step`, `inspect`, `teardown`).
        #[arg(long)]
        session_id: Option<String>,
        /// Number of players (`2..=4`).
        #[arg(long)]
        players: Option<u8>,
        /// Deterministic seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Level ID.
        #[arg(long)]
        level: Option<String>,
        /// Fault profile preset (`perfect`, `lan_clean`, `broadband_jitter`, `mobile_poor`).
        #[arg(long)]
        profile: Option<String>,
        /// Number of ticks to advance on `step`.
        #[arg(long)]
        ticks: Option<u32>,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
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
                &format!("verify.{action}"),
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
                        emit_error(cli.json, &proto);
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
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "audio.inspect",
                    &raw,
                )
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
                        emit_error(cli.json, &proto);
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
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "ui.validate",
                    &raw,
                )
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
                        emit_error(cli.json, &proto);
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
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "asset.ingest",
                    &raw,
                )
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
                        emit_error(cli.json, &proto);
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
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "bench.agent",
                    &raw,
                )
            }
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
                        emit_error(cli.json, &proto);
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
                run_direct(
                    &mut sessions,
                    &caps,
                    &cli.project,
                    cli.json,
                    "net.session",
                    &raw,
                )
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
                    emit_error(cli.json, &proto);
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
            run_direct(
                &mut sessions,
                &caps,
                &cli.project,
                cli.json,
                "build.package",
                &raw,
            )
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
                    emit_error(cli.json, &proto);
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
            run_direct(
                &mut sessions,
                &caps,
                &cli.project,
                cli.json,
                "profile.capture",
                &raw,
            )
        }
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

    if let Some(obj) = params.as_object_mut() {
        let needs_project = ((method == "world.load" || method == "spec.validate")
            && !obj.contains_key("files"))
            || (method == "audio.inspect"
                && default_project != EMBEDDED_BLUEPRINT_URI
                && !obj.contains_key("table_toml"))
            || (method == "ui.validate"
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
