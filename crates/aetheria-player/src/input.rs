//! Platform-agnostic raw input events and deterministic [`InputMapper`] translating
//! Keyboard / Mouse / Gamepad inputs + `input.toml` + `bindings_override` into
//! [`aetheria_sim::InputFrameV2`] (ADR-0009 §6.1, Execution Spec §2.4).

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{canonicalize_f32, hypot_f32};
use aetheria_sim::InputFrameV2;
use aetheria_spec::input_map::{InputActionMapSpec, MAX_ACTION_BITS};
use aetheria_ui::UiNavAction;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default analog stick deadzone radius in `[0.0, 1.0)`.
pub const DEFAULT_STICK_DEADZONE: f32 = 0.2;

/// Threshold above which an analog trigger counts as a pressed digital button.
pub const DEFAULT_TRIGGER_THRESHOLD: f32 = 0.5;

/// Platform-agnostic mouse button identifiers.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum MouseButton {
    /// Primary / left mouse button (`"MouseLeft"`).
    Left,
    /// Secondary / right mouse button (`"MouseRight"`).
    Right,
    /// Middle mouse button (`"MouseMiddle"`).
    Middle,
    /// Side back button (`"MouseBack"`).
    Back,
    /// Side forward button (`"MouseForward"`).
    Forward,
}

impl MouseButton {
    /// Returns the canonical `input.toml` binding token for this button.
    #[must_use]
    pub const fn binding_name(self) -> &'static str {
        match self {
            Self::Left => "MouseLeft",
            Self::Right => "MouseRight",
            Self::Middle => "MouseMiddle",
            Self::Back => "MouseBack",
            Self::Forward => "MouseForward",
        }
    }
}

/// Platform-agnostic standard gamepad button identifiers matching `input.toml`.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum GamepadButton {
    /// Bottom face button (`A` / `Cross`).
    South,
    /// Right face button (`B` / `Circle`).
    East,
    /// Left face button (`X` / `Square`).
    West,
    /// Top face button (`Y` / `Triangle`).
    North,
    /// Left bumper (`L1` / `LB`).
    LeftShoulder,
    /// Right bumper (`R1` / `RB`).
    RightShoulder,
    /// Left digital trigger (`L2` / `LT`).
    LeftTrigger,
    /// Right digital trigger (`R2` / `RT`).
    RightTrigger,
    /// Menu / Start button.
    Start,
    /// Back / Select button.
    Select,
    /// D-pad Up.
    DPadUp,
    /// D-pad Down.
    DPadDown,
    /// D-pad Left.
    DPadLeft,
    /// D-pad Right.
    DPadRight,
    /// Left stick click (`L3`).
    LeftThumb,
    /// Right stick click (`R3`).
    RightThumb,
}

impl GamepadButton {
    /// Returns the canonical `input.toml` binding token for this gamepad button.
    #[must_use]
    pub const fn binding_name(self) -> &'static str {
        match self {
            Self::South => "South",
            Self::East => "East",
            Self::West => "West",
            Self::North => "North",
            Self::LeftShoulder => "LeftShoulder",
            Self::RightShoulder => "RightShoulder",
            Self::LeftTrigger => "LeftTrigger",
            Self::RightTrigger => "RightTrigger",
            Self::Start => "Start",
            Self::Select => "Select",
            Self::DPadUp => "DPadUp",
            Self::DPadDown => "DPadDown",
            Self::DPadLeft => "DPadLeft",
            Self::DPadRight => "DPadRight",
            Self::LeftThumb => "LeftThumb",
            Self::RightThumb => "RightThumb",
        }
    }
}

/// Platform-agnostic standard gamepad analog axes (`-1.0..=1.0`, triggers `0.0..=1.0`).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum GamepadAxis {
    /// Left analog stick X (`-1.0` = West, `+1.0` = East).
    LeftStickX,
    /// Left analog stick Y (`-1.0` = North, `+1.0` = South in Y-down world space).
    LeftStickY,
    /// Right analog stick X.
    RightStickX,
    /// Right analog stick Y.
    RightStickY,
    /// Left analog trigger (`0.0..=1.0`).
    LeftTrigger,
    /// Right analog trigger (`0.0..=1.0`).
    RightTrigger,
}

/// Platform-agnostic raw input event fed from any native windowing or browser host shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum RawInputEvent {
    /// Keyboard press or release with key identifier (e.g., `"W"`, `"Space"`, `"Escape"`).
    Key {
        /// Key token.
        code: String,
        /// `true` when pressed, `false` when released.
        pressed: bool,
    },
    /// Mouse button press or release.
    MouseButton {
        /// Mouse button.
        button: MouseButton,
        /// `true` when pressed, `false` when released.
        pressed: bool,
    },
    /// Mouse aim vector relative to player or screen center (Y-down).
    MouseAim {
        /// Horizontal aim component.
        x: f32,
        /// Vertical aim component (Y-down).
        y: f32,
    },
    /// Gamepad button press or release.
    GamepadButton {
        /// Standard gamepad button.
        button: GamepadButton,
        /// `true` when pressed, `false` when released.
        pressed: bool,
    },
    /// Gamepad analog axis sample.
    GamepadAxis {
        /// Standard axis identifier.
        axis: GamepadAxis,
        /// Raw normalized axis sample.
        value: f32,
    },
    /// Clears all held buttons, keys, and analog samples (e.g., on focus loss).
    ClearAll,
}

/// Translates platform-agnostic [`RawInputEvent`]s using an [`InputActionMapSpec`] and
/// user `bindings_override` into deterministic [`InputFrameV2`] frames.
#[derive(Clone, Debug)]
pub struct InputMapper {
    player_id: u8,
    action_map: InputActionMapSpec,
    bindings_override: BTreeMap<String, Vec<String>>,
    deadzone: f32,
    trigger_threshold: f32,
    pressed_keys: BTreeSet<String>,
    pressed_mouse: BTreeSet<MouseButton>,
    pressed_gamepad: BTreeSet<GamepadButton>,
    left_stick: [f32; 2],
    right_stick: [f32; 2],
    left_trigger: f32,
    right_trigger: f32,
    mouse_aim: [f32; 2],
    aim_from_mouse: bool,
}

impl InputMapper {
    /// Creates a new mapper for `player_id` backed by `action_map`.
    #[must_use]
    pub fn new(player_id: u8, action_map: InputActionMapSpec) -> Self {
        Self {
            player_id,
            action_map,
            bindings_override: BTreeMap::new(),
            deadzone: DEFAULT_STICK_DEADZONE,
            trigger_threshold: DEFAULT_TRIGGER_THRESHOLD,
            pressed_keys: BTreeSet::new(),
            pressed_mouse: BTreeSet::new(),
            pressed_gamepad: BTreeSet::new(),
            left_stick: [0.0, 0.0],
            right_stick: [0.0, 0.0],
            left_trigger: 0.0,
            right_trigger: 0.0,
            mouse_aim: [0.0, 0.0],
            aim_from_mouse: false,
        }
    }

    /// Creates a mapper seeded with [`InputActionMapSpec::default_roguelike`].
    #[must_use]
    pub fn default_roguelike(player_id: u8) -> Self {
        Self::new(player_id, InputActionMapSpec::default_roguelike())
    }

    /// Replaces user binding overrides (loaded from `MetaSave.settings.bindings_override`).
    #[must_use]
    pub fn with_bindings_override(mut self, overrides: BTreeMap<String, Vec<String>>) -> Self {
        self.set_bindings_override(overrides);
        self
    }

    /// Updates user binding overrides at runtime without altering simulation state.
    pub fn set_bindings_override(&mut self, overrides: BTreeMap<String, Vec<String>>) {
        self.bindings_override = overrides;
    }

    /// Configures analog stick deadzone (`0.0..=0.95`).
    #[must_use]
    pub fn with_deadzone(mut self, deadzone: f32) -> Self {
        if deadzone.is_finite() {
            self.deadzone = canonicalize_f32(deadzone.clamp(0.0, 0.95));
        }
        self
    }

    /// Returns the backing [`InputActionMapSpec`].
    #[must_use]
    pub const fn action_map(&self) -> &InputActionMapSpec {
        &self.action_map
    }

    /// Returns active binding overrides.
    #[must_use]
    pub const fn bindings_override(&self) -> &BTreeMap<String, Vec<String>> {
        &self.bindings_override
    }

    /// Clears all held keys, mouse buttons, gamepad buttons, and analog axes.
    pub fn reset(&mut self) {
        self.pressed_keys.clear();
        self.pressed_mouse.clear();
        self.pressed_gamepad.clear();
        self.left_stick = [0.0, 0.0];
        self.right_stick = [0.0, 0.0];
        self.left_trigger = 0.0;
        self.right_trigger = 0.0;
        self.mouse_aim = [0.0, 0.0];
        self.aim_from_mouse = false;
    }

    /// Updates held state from a single [`RawInputEvent`].
    pub fn apply_event(&mut self, event: &RawInputEvent) {
        match event {
            RawInputEvent::Key { code, pressed } => {
                let norm = normalize_key_token(code);
                if *pressed {
                    self.pressed_keys.insert(norm);
                } else {
                    self.pressed_keys.remove(&norm);
                }
            }
            RawInputEvent::MouseButton { button, pressed } => {
                if *pressed {
                    self.pressed_mouse.insert(*button);
                } else {
                    self.pressed_mouse.remove(button);
                }
            }
            RawInputEvent::MouseAim { x, y } => {
                if x.is_finite() && y.is_finite() {
                    self.mouse_aim = [canonicalize_f32(*x), canonicalize_f32(*y)];
                    self.aim_from_mouse = hypot_f32(self.mouse_aim[0], self.mouse_aim[1]) > 1e-4;
                }
            }
            RawInputEvent::GamepadButton { button, pressed } => {
                if *pressed {
                    self.pressed_gamepad.insert(*button);
                } else {
                    self.pressed_gamepad.remove(button);
                }
            }
            RawInputEvent::GamepadAxis { axis, value } => {
                let v = if value.is_finite() {
                    canonicalize_f32(*value)
                } else {
                    0.0
                };
                match axis {
                    GamepadAxis::LeftStickX => self.left_stick[0] = v.clamp(-1.0, 1.0),
                    GamepadAxis::LeftStickY => self.left_stick[1] = v.clamp(-1.0, 1.0),
                    GamepadAxis::RightStickX => self.right_stick[0] = v.clamp(-1.0, 1.0),
                    GamepadAxis::RightStickY => self.right_stick[1] = v.clamp(-1.0, 1.0),
                    GamepadAxis::LeftTrigger => self.left_trigger = v.clamp(0.0, 1.0),
                    GamepadAxis::RightTrigger => self.right_trigger = v.clamp(0.0, 1.0),
                }
            }
            RawInputEvent::ClearAll => self.reset(),
        }
    }

    /// Maps a discrete press event directly to a declarative UI navigation action, if applicable.
    #[must_use]
    pub fn ui_nav_from_event(event: &RawInputEvent) -> Option<UiNavAction> {
        match event {
            RawInputEvent::Key {
                code,
                pressed: true,
            } => match normalize_key_token(code).as_str() {
                "W" | "ArrowUp" | "Up" => Some(UiNavAction::NavUp),
                "S" | "ArrowDown" | "Down" => Some(UiNavAction::NavDown),
                "A" | "ArrowLeft" | "Left" => Some(UiNavAction::NavLeft),
                "D" | "ArrowRight" | "Right" => Some(UiNavAction::NavRight),
                "Enter" | "Space" => Some(UiNavAction::Confirm),
                "Escape" | "Backspace" => Some(UiNavAction::Cancel),
                _ => None,
            },
            RawInputEvent::GamepadButton {
                button,
                pressed: true,
            } => match button {
                GamepadButton::DPadUp => Some(UiNavAction::NavUp),
                GamepadButton::DPadDown => Some(UiNavAction::NavDown),
                GamepadButton::DPadLeft => Some(UiNavAction::NavLeft),
                GamepadButton::DPadRight => Some(UiNavAction::NavRight),
                GamepadButton::South => Some(UiNavAction::Confirm),
                GamepadButton::East | GamepadButton::Select => Some(UiNavAction::Cancel),
                _ => None,
            },
            _ => None,
        }
    }

    /// Quantizes current held KBM + Gamepad state into a deterministic [`InputFrameV2`].
    #[must_use]
    pub fn to_input_frame_v2(&self) -> InputFrameV2 {
        let (move_x, move_y) = self.resolve_move_axes();
        let (aim_x, aim_y) = self.resolve_aim_axes(move_x, move_y);
        let action_bits = self.resolve_action_bits();

        InputFrameV2::new(self.player_id, move_x, move_y, aim_x, aim_y, action_bits)
    }

    fn resolve_move_axes(&self) -> (i8, i8) {
        let mut mx: i8 = 0;
        let mut my: i8 = 0;

        if self.pressed_keys.contains("A")
            || self.pressed_keys.contains("ArrowLeft")
            || self.pressed_keys.contains("Left")
            || self.pressed_gamepad.contains(&GamepadButton::DPadLeft)
        {
            mx = mx.saturating_sub(1);
        }
        if self.pressed_keys.contains("D")
            || self.pressed_keys.contains("ArrowRight")
            || self.pressed_keys.contains("Right")
            || self.pressed_gamepad.contains(&GamepadButton::DPadRight)
        {
            mx = mx.saturating_add(1);
        }
        if self.pressed_keys.contains("W")
            || self.pressed_keys.contains("ArrowUp")
            || self.pressed_keys.contains("Up")
            || self.pressed_gamepad.contains(&GamepadButton::DPadUp)
        {
            my = my.saturating_sub(1);
        }
        if self.pressed_keys.contains("S")
            || self.pressed_keys.contains("ArrowDown")
            || self.pressed_keys.contains("Down")
            || self.pressed_gamepad.contains(&GamepadButton::DPadDown)
        {
            my = my.saturating_add(1);
        }

        // Left analog stick supplements digital movement when beyond deadzone.
        if mx == 0 && self.left_stick[0].abs() > self.deadzone {
            mx = if self.left_stick[0] > 0.0 { 1 } else { -1 };
        }
        if my == 0 && self.left_stick[1].abs() > self.deadzone {
            my = if self.left_stick[1] > 0.0 { 1 } else { -1 };
        }

        (mx.clamp(-1, 1), my.clamp(-1, 1))
    }

    fn resolve_aim_axes(&self, move_x: i8, move_y: i8) -> (i16, i16) {
        let r_mag = hypot_f32(self.right_stick[0], self.right_stick[1]);
        if r_mag > self.deadzone {
            return quantize_aim_vector(self.right_stick[0], self.right_stick[1]);
        }
        if self.aim_from_mouse {
            return quantize_aim_vector(self.mouse_aim[0], self.mouse_aim[1]);
        }
        if move_x != 0 || move_y != 0 {
            return quantize_aim_vector(f32::from(move_x), f32::from(move_y));
        }
        (0, 0)
    }

    fn resolve_action_bits(&self) -> u32 {
        let mut key_tokens: Vec<&str> = self.pressed_keys.iter().map(String::as_str).collect();
        for btn in &self.pressed_mouse {
            key_tokens.push(btn.binding_name());
        }

        let mut pad_tokens: Vec<&str> = self
            .pressed_gamepad
            .iter()
            .map(|b| b.binding_name())
            .collect();
        if self.left_trigger >= self.trigger_threshold
            && !pad_tokens.contains(&GamepadButton::LeftTrigger.binding_name())
        {
            pad_tokens.push(GamepadButton::LeftTrigger.binding_name());
        }
        if self.right_trigger >= self.trigger_threshold
            && !pad_tokens.contains(&GamepadButton::RightTrigger.binding_name())
        {
            pad_tokens.push(GamepadButton::RightTrigger.binding_name());
        }

        let mut bits = 0u32;
        for (action_name, def) in &self.action_map.actions {
            if def.bit >= MAX_ACTION_BITS {
                continue;
            }
            let hit = if let Some(overrides) = self.bindings_override.get(action_name) {
                overrides.iter().any(|tok| {
                    let norm = normalize_key_token(tok);
                    key_tokens.iter().any(|k| *k == norm) || pad_tokens.contains(&tok.as_str())
                })
            } else {
                let key_hit = def
                    .keys
                    .iter()
                    .any(|binding| key_tokens.contains(&binding.as_str()));
                let pad_hit = def
                    .gamepad
                    .iter()
                    .any(|binding| pad_tokens.contains(&binding.as_str()));
                key_hit || pad_hit
            };
            if hit {
                bits |= 1u32 << def.bit;
            }
        }
        bits
    }
}

/// Normalizes common platform key aliases into canonical `input.toml` tokens.
#[must_use]
pub fn normalize_key_token(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed {
        "ShiftLeft" | "ShiftRight" | "LShift" | "RShift" => "Shift".to_string(),
        "Spacebar" | " " => "Space".to_string(),
        "Esc" => "Escape".to_string(),
        "Return" => "Enter".to_string(),
        s if s.len() == 4 && s.starts_with("Key") => s[3..].to_ascii_uppercase(),
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => s.to_ascii_uppercase(),
        other => other.to_string(),
    }
}

fn quantize_aim_vector(x: f32, y: f32) -> (i16, i16) {
    let mag = hypot_f32(x, y);
    if !mag.is_finite() || mag <= 1e-5 {
        return (0, 0);
    }
    let nx = canonicalize_f32((x / mag).clamp(-1.0, 1.0));
    let ny = canonicalize_f32((y / mag).clamp(-1.0, 1.0));
    let qx = (nx * 32_767.0).round().clamp(-32_767.0, 32_767.0) as i16;
    let qy = (ny * 32_767.0).round().clamp(-32_767.0, 32_767.0) as i16;
    (qx, qy)
}
