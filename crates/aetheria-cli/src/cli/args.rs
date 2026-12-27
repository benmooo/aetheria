use std::path::PathBuf;

use aetheria_protocol::EMBEDDED_BLUEPRINT_URI;
use clap::{Args, Parser, Subcommand};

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
        /// Subcommand name (`load`, `unload`, `status`, `step`, `run`, `rewind`, `diff`, `snapshot`, `trace`, `batch`, `query-filtered`).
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
        /// Subcommand name (`validate`, `reload`, `schema`, `guardrails`, `diff`).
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
        /// Subcommand name (`invariants`, `reachability`, `playtest`, `minimize`, `feel`, `net_fuzz`, `auto_repair`).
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
        /// Subcommand name (`digest`, `frame`, `diff`, `graph`).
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
    /// Declarative UI layout, i18n, and stateful interactive widget inspection (`ui.*`).
    Ui {
        /// UI subcommand (`validate`, `inspect`).
        #[command(subcommand)]
        command: UiCommand,
    },
    /// Procedural content generation (`pcg.*`).
    Pcg {
        /// PCG subcommand (`generate`).
        #[command(subcommand)]
        command: PcgCommand,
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
    /// Repository QA audit checks (`qa.*`).
    Qa {
        /// QA subcommand (`audit`).
        #[command(subcommand)]
        command: QaCommand,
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
        /// Optional project directory to watch for `.toml` spec hot-reload.
        #[arg(long)]
        watch: Option<PathBuf>,
        /// Spec watcher polling interval in milliseconds.
        #[arg(long, default_value_t = crate::watcher::DEFAULT_WATCH_POLL_MS)]
        watch_interval_ms: u64,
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
    /// Solve UI layout and apply stateful ScrollView/TextInput/Slider interactions.
    Inspect {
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

/// Subcommands under `aetheria pcg`.
#[derive(Subcommand, Debug)]
pub enum PcgCommand {
    /// Generate a deterministic WFC or BSP dungeon layout (`pcg.generate`).
    Generate {
        /// Generator algorithm (`wfc_2d`/`wfc` or `bsp_dungeon`/`bsp`).
        #[arg(long)]
        algorithm: Option<String>,
        /// Deterministic seed.
        #[arg(long)]
        seed: Option<u64>,
        /// Grid width in cells/tiles.
        #[arg(long)]
        width: Option<u32>,
        /// Grid height in cells/tiles.
        #[arg(long)]
        height: Option<u32>,
        /// Optional WFC boundary tile name.
        #[arg(long)]
        boundary: Option<String>,
        /// Optional WFC maximum backtrack budget.
        #[arg(long)]
        max_backtracks: Option<u32>,
        /// Optional BSP minimum leaf size.
        #[arg(long)]
        min_leaf_size: Option<u32>,
        /// Optional BSP maximum recursion depth.
        #[arg(long)]
        max_depth: Option<u32>,
        /// Optional BSP room margin.
        #[arg(long)]
        room_margin: Option<u32>,
        /// Optional BSP minimum room size.
        #[arg(long)]
        min_room_size: Option<u32>,
        /// Disable BFS reachability verification.
        #[arg(long)]
        no_verify_reachability: bool,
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
    /// Run live MCP agent evaluation harness (`bench mcp-eval`) over `aetheria mcp --stdio`.
    McpEval {
        /// Optional path to `aetheria` binary (defaults to current executable).
        #[arg(long)]
        bin: Option<PathBuf>,
        /// Optional max attempts per task (defaults to `2`).
        #[arg(long)]
        max_attempts: Option<usize>,
        /// Optional JSON parameters object (flags override matching keys).
        #[command(flatten)]
        args: ParamsArg,
    },
}

/// Subcommands under `aetheria qa`.
#[derive(Subcommand, Debug)]
pub enum QaCommand {
    /// Audit production file LOC limits, sim crate dependency boundaries, and unused workspace deps.
    Audit {
        /// Repository root directory to audit (defaults to `"."`).
        #[arg(long)]
        root: Option<String>,
        /// Maximum allowed lines of code per production source file (defaults to `600`).
        #[arg(long)]
        max_loc: Option<usize>,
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
