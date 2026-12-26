//! Native cross-platform desktop window & live `wgpu` swapchain host (`native-window` feature).
//!
//! Uses `winit` (`ApplicationHandler`) + `aetheria_render::WgpuSurfacePresenter` with zero
//! `unsafe` code, fixed 60 Hz simulation stepping, optional `cpal` stereo audio output
//! (`native-audio`), optional `gilrs` gamepad polling (`gamepad`), and atomic `*.save.json`
//! persistence on window close.

use std::sync::Arc;
use std::time::Instant;

use aetheria_render::{DEFAULT_TICK_HZ, RenderTargetConfig, SurfacePresenter, WgpuSurfacePresenter};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton as WinitMouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::host::{AudioOutputSink, InteractivePlayerSession};
use crate::input::{MouseButton, RawInputEvent};
use crate::runtime::PlayerError;

#[cfg(feature = "native-audio")]
use crate::audio_cpal::{CpalAudioSink, NoopAudioSink};
#[cfg(feature = "gamepad")]
use crate::gamepad_gilrs::GilrsGamepadPoller;

/// Configuration for launching the native desktop player window.
#[derive(Clone, Debug)]
pub struct NativeWindowConfig {
    /// Initial window title.
    pub title: String,
    /// Initial window width in logical pixels.
    pub width: u32,
    /// Initial window height in logical pixels.
    pub height: u32,
    /// Start in borderless fullscreen mode (`F11` toggles at runtime).
    pub fullscreen: bool,
    /// Enable vertical sync on the swapchain.
    pub vsync: bool,
    /// Attempt to open the OS default audio output device (`cpal`).
    pub enable_audio: bool,
    /// Attempt to initialize OS gamepad polling (`gilrs`).
    pub enable_gamepad: bool,
}

impl Default for NativeWindowConfig {
    fn default() -> Self {
        Self {
            title: "Aetheria Player".to_string(),
            width: 960,
            height: 640,
            fullscreen: false,
            vsync: true,
            enable_audio: true,
            enable_gamepad: true,
        }
    }
}

/// Summary returned cleanly after the desktop window exits.
#[derive(Clone, Debug)]
pub struct NativeWindowSummary {
    /// Total frames presented to the swapchain.
    pub presented_frames: u64,
    /// Final authoritative simulation tick.
    pub final_tick: u64,
    /// Final authoritative simulation `BLAKE3` state hash (hex).
    pub final_sim_hash: String,
    /// Active GPU presenter backend label.
    pub backend_label: String,
    /// Active audio device name (when `native-audio` opened a live device).
    pub audio_device: Option<String>,
    /// Whether gamepad polling initialized successfully.
    pub gamepad_active: bool,
}

/// Maps a physical `winit::keyboard::KeyCode` into Aetheria's canonical `input.toml` token.
#[must_use]
pub const fn map_winit_keycode(code: KeyCode) -> Option<&'static str> {
    match code {
        KeyCode::KeyW => Some("W"),
        KeyCode::KeyA => Some("A"),
        KeyCode::KeyS => Some("S"),
        KeyCode::KeyD => Some("D"),
        KeyCode::ArrowUp => Some("ArrowUp"),
        KeyCode::ArrowDown => Some("ArrowDown"),
        KeyCode::ArrowLeft => Some("ArrowLeft"),
        KeyCode::ArrowRight => Some("ArrowRight"),
        KeyCode::Space => Some("Space"),
        KeyCode::ShiftLeft | KeyCode::ShiftRight => Some("Shift"),
        KeyCode::KeyJ => Some("J"),
        KeyCode::KeyK => Some("K"),
        KeyCode::KeyE => Some("E"),
        KeyCode::KeyQ => Some("Q"),
        KeyCode::KeyP => Some("P"),
        KeyCode::Escape => Some("Escape"),
        KeyCode::Enter => Some("Enter"),
        _ => None,
    }
}

/// Converts a window cursor position into a normalized Y-down aim vector relative to center.
#[must_use]
pub fn normalize_aim_vector(cursor_x: f64, cursor_y: f64, width: u32, height: u32) -> (f32, f32) {
    let cx = f64::from(width.max(1)) * 0.5;
    let cy = f64::from(height.max(1)) * 0.5;
    let dx = cursor_x - cx;
    let dy = cursor_y - cy;
    let len = aetheria_math::hypot_f64(dx, dy);
    if !len.is_finite() || len < 1e-4 {
        return (1.0, 0.0);
    }
    ((dx / len) as f32, (dy / len) as f32)
}

enum DesktopAudioOut {
    #[cfg(feature = "native-audio")]
    Cpal(CpalAudioSink),
    #[cfg(feature = "native-audio")]
    Noop(NoopAudioSink),
    #[cfg(not(feature = "native-audio"))]
    Disabled,
}

impl DesktopAudioOut {
    fn sample_rate(&self) -> u32 {
        match self {
            #[cfg(feature = "native-audio")]
            Self::Cpal(sink) => sink.sample_rate(),
            #[cfg(feature = "native-audio")]
            Self::Noop(sink) => sink.sample_rate(),
            #[cfg(not(feature = "native-audio"))]
            Self::Disabled => aetheria_audio::DEFAULT_SAMPLE_RATE,
        }
    }

    fn frames_per_tick(&self, tick_hz: u32) -> usize {
        (self.sample_rate() / tick_hz.max(1)).max(1) as usize
    }

    fn write_stereo(&mut self, pcm: &[f32]) {
        match self {
            #[cfg(feature = "native-audio")]
            Self::Cpal(sink) => {
                let _ = sink.write_stereo_f32(pcm);
            }
            #[cfg(feature = "native-audio")]
            Self::Noop(sink) => {
                let _ = sink.write_stereo_f32(pcm);
            }
            #[cfg(not(feature = "native-audio"))]
            Self::Disabled => {
                let _ = pcm;
            }
        }
    }

    fn device_name(&self) -> Option<String> {
        match self {
            #[cfg(feature = "native-audio")]
            Self::Cpal(sink) => Some(sink.device_name().to_string()),
            #[cfg(feature = "native-audio")]
            Self::Noop(_) => None,
            #[cfg(not(feature = "native-audio"))]
            Self::Disabled => None,
        }
    }
}

struct DesktopApp {
    session: InteractivePlayerSession,
    config: NativeWindowConfig,
    window: Option<Arc<Window>>,
    presenter: Option<WgpuSurfacePresenter<'static>>,
    audio_out: DesktopAudioOut,
    #[cfg(feature = "gamepad")]
    gamepad: Option<GilrsGamepadPoller>,
    fullscreen: bool,
    last_frame_at: Instant,
    fps_window_start: Instant,
    fps_frame_count: u32,
    presented_frames: u64,
    backend_label: String,
    audio_device: Option<String>,
    gamepad_active: bool,
    fatal_error: Option<PlayerError>,
}

impl DesktopApp {
    fn new(session: InteractivePlayerSession, config: NativeWindowConfig) -> Self {
        let now = Instant::now();
        let fullscreen = config.fullscreen;
        Self {
            session,
            config,
            window: None,
            presenter: None,
            #[cfg(feature = "native-audio")]
            audio_out: DesktopAudioOut::Noop(NoopAudioSink::default()),
            #[cfg(not(feature = "native-audio"))]
            audio_out: DesktopAudioOut::Disabled,
            #[cfg(feature = "gamepad")]
            gamepad: None,
            fullscreen,
            last_frame_at: now,
            fps_window_start: now,
            fps_frame_count: 0,
            presented_frames: 0,
            backend_label: "uninitialized".to_string(),
            audio_device: None,
            gamepad_active: false,
            fatal_error: None,
        }
    }

    fn init_window_and_devices(&mut self, event_loop: &ActiveEventLoop) -> Result<(), PlayerError> {
        let width = self.config.width.max(64);
        let height = self.config.height.max(64);
        let mut attrs = Window::default_attributes()
            .with_title(self.config.title.clone())
            .with_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
        if self.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|err| PlayerError::InvalidConfig(format!("create_window failed: {err}")))?,
        );
        let phys = window.inner_size();
        let surf_w = phys.width.max(1);
        let surf_h = phys.height.max(1);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(Arc::clone(&window)).map_err(|err| {
            PlayerError::InvalidConfig(format!("create_surface failed: {err}"))
        })?;
        let target = RenderTargetConfig {
            width: surf_w,
            height: surf_h,
            vsync: self.config.vsync,
            software_fallback: false,
        };
        let postfx = self.session.runtime().postfx();
        let presenter = WgpuSurfacePresenter::new(&instance, surface, target, postfx)?;
        self.backend_label = presenter.backend_label().to_string();
        self.session.runtime_mut().set_viewport_size(surf_w, surf_h);

        #[cfg(feature = "native-audio")]
        {
            if self.config.enable_audio {
                match CpalAudioSink::try_open() {
                    Ok(sink) => {
                        self.audio_device = Some(sink.device_name().to_string());
                        self.audio_out = DesktopAudioOut::Cpal(sink);
                    }
                    Err(err) => {
                        eprintln!(
                            "[aetheria-player] audio device unavailable ({err}); continuing muted"
                        );
                        self.audio_out = DesktopAudioOut::Noop(NoopAudioSink::default());
                    }
                }
            }
        }

        #[cfg(feature = "gamepad")]
        {
            if self.config.enable_gamepad {
                let poller = GilrsGamepadPoller::try_new();
                self.gamepad_active = poller.is_available();
                self.gamepad = Some(poller);
            }
        }

        let now = Instant::now();
        self.last_frame_at = now;
        self.fps_window_start = now;
        self.fps_frame_count = 0;

        window.request_redraw();
        self.presenter = Some(presenter);
        self.window = Some(window);
        Ok(())
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(window) = &self.window {
            let mode = if self.fullscreen {
                Some(Fullscreen::Borderless(None))
            } else {
                None
            };
            window.set_fullscreen(mode);
        }
    }

    fn render_tick(&mut self) {
        let now = Instant::now();
        let raw_dt_ns = now
            .duration_since(self.last_frame_at)
            .as_nanos()
            .min(250_000_000) as u64;
        self.last_frame_at = now;

        #[cfg(feature = "gamepad")]
        if let Some(poller) = &mut self.gamepad {
            for ev in poller.poll_events() {
                self.session.inject_input(&ev);
            }
        }

        let alpha = if self.session.is_paused() {
            0.0
        } else {
            match self.session.runtime_mut().step_simulation_frame(raw_dt_ns) {
                Ok((_, a)) => {
                    let _ = self.session.route_music_intensity();
                    a
                }
                Err(err) => {
                    self.fatal_error = Some(err);
                    return;
                }
            }
        };

        let dt_secs = (raw_dt_ns as f64 / 1_000_000_000.0).clamp(0.0, 0.25);
        let audio_frames = ((dt_secs * f64::from(self.audio_out.sample_rate())).round() as usize)
            .max(self.audio_out.frames_per_tick(DEFAULT_TICK_HZ));
        if let Some(pcm) = self.session.runtime_mut().render_audio_frames(audio_frames) {
            self.audio_out.write_stereo(&pcm);
        }

        let scene = self.session.runtime().build_live_render_scene(alpha);
        if let Some(presenter) = &mut self.presenter {
            match presenter.present_scene(&scene) {
                Ok(_) => {
                    self.presented_frames = self.presented_frames.saturating_add(1);
                    self.fps_frame_count = self.fps_frame_count.saturating_add(1);
                }
                Err(_) => {
                    // Attempt clean swapchain reconfiguration on Lost/Outdated surface.
                    let (w, h) = self.session.runtime().viewport_size();
                    let _ = presenter.resize(w, h);
                }
            }
        }

        let elapsed = now.duration_since(self.fps_window_start);
        if elapsed.as_secs_f32() >= 0.5
            && let Some(window) = &self.window
        {
            let fps = (self.fps_frame_count as f32) / elapsed.as_secs_f32().max(1e-4);
            let pause_tag = if self.session.is_paused() {
                " [PAUSED]"
            } else {
                ""
            };
            let audio_tag = self
                .audio_device
                .as_deref()
                .map(|_| " · audio")
                .unwrap_or("");
            window.set_title(&format!(
                "{}{} · {:.0} FPS · {} · tick {}{}",
                self.config.title,
                pause_tag,
                fps,
                self.backend_label,
                self.session.runtime().tick().as_u64(),
                audio_tag
            ));
            self.fps_window_start = now;
            self.fps_frame_count = 0;
        }

        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

impl ApplicationHandler for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        if let Err(err) = self.init_window_and_devices(event_loop) {
            self.fatal_error = Some(err);
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                if let Err(err) = self.session.persist_save() {
                    eprintln!("[aetheria-player] failed to persist save on exit: {err}");
                }
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    self.session
                        .runtime_mut()
                        .set_viewport_size(size.width, size.height);
                    if let Some(presenter) = &mut self.presenter {
                        let _ = presenter.resize(size.width, size.height);
                    }
                }
            }
            WindowEvent::Focused(false) => {
                self.session.inject_input(&RawInputEvent::ClearAll);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(code) = event.physical_key {
                    if pressed && code == KeyCode::F11 && !event.repeat {
                        self.toggle_fullscreen();
                        return;
                    }
                    if let Some(token) = map_winit_keycode(code) {
                        self.session.inject_input(&RawInputEvent::Key {
                            code: token.to_string(),
                            pressed,
                        });
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = state == ElementState::Pressed;
                let mapped = match button {
                    WinitMouseButton::Left => Some(MouseButton::Left),
                    WinitMouseButton::Right => Some(MouseButton::Right),
                    WinitMouseButton::Middle => Some(MouseButton::Middle),
                    WinitMouseButton::Back => Some(MouseButton::Back),
                    WinitMouseButton::Forward => Some(MouseButton::Forward),
                    _ => None,
                };
                if let Some(mb) = mapped {
                    self.session.inject_input(&RawInputEvent::MouseButton {
                        button: mb,
                        pressed,
                    });
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (w, h) = self.session.runtime().viewport_size();
                let (ax, ay) = normalize_aim_vector(position.x, position.y, w, h);
                self.session
                    .inject_input(&RawInputEvent::MouseAim { x: ax, y: ay });
            }
            WindowEvent::RedrawRequested => {
                self.render_tick();
                if self.fatal_error.is_some() {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }
}

/// Runs the interactive native desktop player window until the user closes it.
pub fn run_native_window(
    session: InteractivePlayerSession,
    config: NativeWindowConfig,
) -> Result<NativeWindowSummary, PlayerError> {
    let event_loop = EventLoop::new()
        .map_err(|err| PlayerError::InvalidConfig(format!("EventLoop::new failed: {err}")))?;
    event_loop.set_control_flow(ControlFlow::Poll);

    let mut app = DesktopApp::new(session, config);
    event_loop
        .run_app(&mut app)
        .map_err(|err| PlayerError::InvalidConfig(format!("event loop error: {err}")))?;

    if let Some(err) = app.fatal_error {
        return Err(err);
    }

    Ok(NativeWindowSummary {
        presented_frames: app.presented_frames,
        final_tick: app.session.runtime().tick().as_u64(),
        final_sim_hash: app.session.runtime().sim_hash().to_hex(),
        backend_label: app.backend_label,
        audio_device: app.audio_out.device_name().or(app.audio_device),
        gamepad_active: app.gamepad_active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_physical_keycodes_to_canonical_input_tokens() {
        assert_eq!(map_winit_keycode(KeyCode::KeyW), Some("W"));
        assert_eq!(map_winit_keycode(KeyCode::KeyA), Some("A"));
        assert_eq!(map_winit_keycode(KeyCode::KeyS), Some("S"));
        assert_eq!(map_winit_keycode(KeyCode::KeyD), Some("D"));
        assert_eq!(map_winit_keycode(KeyCode::ArrowUp), Some("ArrowUp"));
        assert_eq!(map_winit_keycode(KeyCode::Space), Some("Space"));
        assert_eq!(map_winit_keycode(KeyCode::ShiftLeft), Some("Shift"));
        assert_eq!(map_winit_keycode(KeyCode::Escape), Some("Escape"));
        assert_eq!(map_winit_keycode(KeyCode::Enter), Some("Enter"));
        assert_eq!(map_winit_keycode(KeyCode::F12), None);
    }

    #[test]
    fn normalizes_aim_vectors_deterministically_relative_to_center() {
        let (rx, ry) = normalize_aim_vector(640.0, 240.0, 640, 480);
        assert!((rx - 1.0).abs() < 1e-5);
        assert!(ry.abs() < 1e-5);

        let (ux, uy) = normalize_aim_vector(320.0, 0.0, 640, 480);
        assert!(ux.abs() < 1e-5);
        assert!((uy + 1.0).abs() < 1e-5);

        // Center degenerate case returns canonical +X forward vector.
        assert_eq!(normalize_aim_vector(320.0, 240.0, 640, 480), (1.0, 0.0));
        assert_eq!(normalize_aim_vector(f64::NAN, 0.0, 640, 480), (1.0, 0.0));
    }
}
