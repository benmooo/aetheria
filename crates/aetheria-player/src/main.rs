//! `aetheria-player` headless/presentation CLI binary (zero Director Console chrome).

#[cfg(not(target_arch = "wasm32"))]
mod cli {
    use std::path::PathBuf;

    use aetheria_blueprint::BENCHMARK_SEED;
    use aetheria_player::{
        LoadedGameProject, MetaSave, PlayerConfig, PlayerRuntime, RenderBackendChoice, SaveStore,
    };
    use aetheria_render::PostFxConfig;
    use clap::{Parser, ValueEnum};

    #[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
    enum BackendArg {
        Cpu,
        Wgpu,
    }

    #[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
    enum PostFxArg {
        #[value(name = "crisp_debug")]
        CrispDebug,
        #[value(name = "studio_default")]
        StudioDefault,
        #[value(name = "cinematic_dungeon")]
        CinematicDungeon,
    }

    #[derive(Debug, Parser)]
    #[command(
        name = "aetheria-player",
        about = "Thin Aetheria player runtime shell (zero Director Console chrome)"
    )]
    struct Args {
        /// Optional external game project directory (e.g., `games/crypt_roguelike` or `games/skybound_platformer`).
        #[arg(long)]
        project: Option<PathBuf>,

        /// Starting level identifier inside the project (defaults to project's primary level).
        #[arg(long)]
        level: Option<String>,

        /// Deterministic simulation RNG seed.
        #[arg(long, default_value_t = BENCHMARK_SEED)]
        seed: u64,

        /// Number of fixed 60 Hz simulation ticks to execute before dumping the frame.
        #[arg(long, default_value_t = 120)]
        ticks: u64,

        /// Optional `*.save.json` meta-save file to load (created logically if missing).
        #[arg(long)]
        save: Option<PathBuf>,

        /// Rendering backend selection (`cpu` or `wgpu`).
        #[arg(long, value_enum, default_value_t = BackendArg::Cpu)]
        backend: BackendArg,

        /// Lighting/bloom/tonemap preset.
        #[arg(long, value_enum, default_value_t = PostFxArg::StudioDefault)]
        postfx: PostFxArg,

        /// Optional PNG output path for the rendered player frame.
        #[arg(long)]
        dump_png: Option<PathBuf>,

        /// Optional output path to atomically persist the active `*.save.json`.
        #[arg(long)]
        dump_save: Option<PathBuf>,

        /// Render target width in pixels.
        #[arg(long, default_value_t = 320)]
        width: u32,

        /// Render target height in pixels.
        #[arg(long, default_value_t = 240)]
        height: u32,

        /// Launch the interactive native desktop window (requires `--features native-window` or `native-desktop`).
        #[arg(long)]
        windowed: bool,

        /// Start windowed mode in borderless fullscreen (`F11` toggles at runtime).
        #[arg(long)]
        fullscreen: bool,

        /// Disable OS audio device output in windowed mode.
        #[arg(long)]
        no_audio: bool,

        /// Disable vertical sync on the swapchain in windowed mode.
        #[arg(long)]
        no_vsync: bool,
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let args = Args::parse();
        let loaded_project = if let Some(project_dir) = &args.project {
            Some(LoadedGameProject::from_dir(project_dir)?)
        } else {
            None
        };
        let game_id = loaded_project
            .as_ref()
            .map_or("crypt_roguelike", |p| p.game_id.as_str())
            .to_string();
        let level_id = args.level.clone().unwrap_or_else(|| {
            loaded_project.as_ref().map_or_else(
                || "floor_01_hub".to_string(),
                |p| p.default_level_id.clone(),
            )
        });

        let save_store = if let Some(save_path) = &args.save {
            Some(SaveStore::new(save_path)?)
        } else {
            None
        };
        let meta_save = if let Some(store) = &save_store {
            store.load_or_default(&game_id)?
        } else {
            MetaSave::new(&game_id)
        };

        let backend = match args.backend {
            BackendArg::Cpu => RenderBackendChoice::Cpu,
            BackendArg::Wgpu => RenderBackendChoice::Wgpu,
        };
        let postfx = match args.postfx {
            PostFxArg::CrispDebug => PostFxConfig::crisp_debug(),
            PostFxArg::StudioDefault => PostFxConfig::studio_default(),
            PostFxArg::CinematicDungeon => PostFxConfig::cinematic_dungeon(),
        };

        let cfg = PlayerConfig {
            level_id,
            seed: args.seed,
            width: args.width,
            height: args.height,
            backend: if args.windowed {
                RenderBackendChoice::Wgpu
            } else {
                backend
            },
            postfx,
            encode_png: !args.windowed && args.dump_png.is_some(),
            ..PlayerConfig::default()
        };

        let mut runtime = match loaded_project {
            Some(loaded) => PlayerRuntime::from_loaded_project(cfg, loaded, meta_save)?,
            None => PlayerRuntime::new(cfg, meta_save)?,
        };

        if args.windowed {
            #[cfg(feature = "native-window")]
            {
                use aetheria_audio::{DEFAULT_SAMPLE_RATE, SoftwareMixerBackend};
                use aetheria_player::{
                    InteractivePlayerSession, NativeWindowConfig, run_native_window,
                };

                let mut mixer = SoftwareMixerBackend::new(DEFAULT_SAMPLE_RATE);
                if let Some(proj_dir) = &args.project {
                    load_project_audio_assets(&mut mixer, proj_dir);
                }
                runtime = runtime.with_software_mixer(mixer);
                let mut session = InteractivePlayerSession::new(runtime, DEFAULT_SAMPLE_RATE);
                if let Some(store) = save_store {
                    session = session.with_save_store(store);
                }
                let win_w = if args.width == 320 { 960 } else { args.width };
                let win_h = if args.height == 240 { 640 } else { args.height };
                let summary = run_native_window(
                    session,
                    NativeWindowConfig {
                        title: format!("Aetheria — {game_id}"),
                        width: win_w,
                        height: win_h,
                        fullscreen: args.fullscreen,
                        vsync: !args.no_vsync,
                        enable_audio: !args.no_audio,
                        enable_gamepad: true,
                    },
                )?;
                let out = serde_json::json!({
                    "mode": "windowed",
                    "presented_frames": summary.presented_frames,
                    "final_tick": summary.final_tick,
                    "final_sim_hash": summary.final_sim_hash,
                    "backend_label": summary.backend_label,
                    "audio_device": summary.audio_device,
                    "gamepad_active": summary.gamepad_active,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
                return Ok(());
            }
            #[cfg(not(feature = "native-window"))]
            {
                return Err(
                    "Rebuild with `--features native-desktop` (or `native-window`) to launch the windowed player.".into(),
                );
            }
        }

        let frame = runtime.run_ticks(args.ticks)?;

        if let Some(png_path) = &args.dump_png {
            if let Some(parent) = png_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            let bytes = frame
                .png_bytes
                .as_deref()
                .ok_or("backend did not produce PNG bytes")?;
            std::fs::write(png_path, bytes)?;
        }

        if let Some(dump_save_path) = &args.dump_save {
            let store = SaveStore::new(dump_save_path)?;
            store.save_atomic(runtime.meta_save())?;
        }

        let summary = serde_json::to_string_pretty(&frame.telemetry)?;
        println!("{summary}");
        Ok(())
    }

    #[cfg(feature = "native-window")]
    fn load_project_audio_assets(
        mixer: &mut aetheria_audio::SoftwareMixerBackend,
        project_dir: &std::path::Path,
    ) {
        let manifest_path = project_dir.join("assets/manifest.toml");
        let Ok(src) = std::fs::read_to_string(&manifest_path) else {
            return;
        };
        let Ok(manifest) = toml::from_str::<aetheria_spec::AssetManifest>(&src) else {
            return;
        };
        for entry in manifest.asset {
            if !entry.kind.eq_ignore_ascii_case("audio") {
                continue;
            }
            let full = project_dir.join(&entry.path);
            let Ok(bytes) = std::fs::read(&full) else {
                continue;
            };
            #[cfg(feature = "native-audio")]
            {
                let ext = full.extension().and_then(|e| e.to_str());
                if mixer.register_audio_bytes(&entry.id, &bytes, ext).is_ok() {
                    continue;
                }
            }
            let _ = aetheria_audio::AudioBackend::load_asset(mixer, &entry.id, &bytes);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
